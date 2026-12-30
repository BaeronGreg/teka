use super::*;

/// A PDF with these page contents, 200 × 300 pt, with a correct table of objects.
pub fn tiny(pages: &[&str], extra: &str) -> Vec<u8> {
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut at = Vec::new();
    let kids: String = (0..pages.len()).map(|i| format!("{} 0 R ", 3 + i * 2)).collect();
    let mut objs = vec!["<< /Type /Catalog /Pages 2 0 R >>".to_string(), format!("<< /Type /Pages /Count {} /Kids [{kids}] >>", pages.len())];
    for (i, c) in pages.iter().enumerate() {
        objs.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 300] {extra} /Contents {} 0 R >>", 4 + i * 2));
        objs.push(format!("<< /Length {} >>\nstream\n{c}\nendstream", c.len()));
    }
    for (i, o) in objs.iter().enumerate() {
        at.push(out.len());
        out.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).bytes());
    }
    let table = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).bytes());
    at.iter().for_each(|a| out.extend(format!("{a:010} 00000 n \n").bytes()));
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n", objs.len() + 1).bytes());
    out
}

const RED: &str = "1 0 0 rg 0 150 100 150 re f";
const BLUE: &str = "0 0 1 rg 0 0 200 300 re f";

fn frame(ctx: &egui::Context, pdf: &mut Pdf, dark: bool, events: Vec<egui::Event>, t: &Instant) -> Duration {
    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0))), time: Some(t.elapsed().as_secs_f64()), events, ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| pdf.ui(ui, dark));
    out.textures_delta.clear();
    out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
}

/// Frames until everything is drawn; panics after 20 s.
fn settle(ctx: &egui::Context, pdf: &mut Pdf, dark: bool, t: &Instant) {
    let start = Instant::now();
    loop {
        frame(ctx, pdf, dark, vec![], t);
        if pdf.at_rest() {
            return;
        }
        assert!(start.elapsed().as_secs() < 20, "not at rest");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn reason(src: impl Into<Source>) -> Reason {
    let mut p = Pdf::open(src, egui::Context::default());
    for _ in 0..2000 {
        match p.state() {
            State::Failed(r) => return r.clone(),
            State::Ready(_) => panic!("opened"),
            State::Loading => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    panic!("still loading");
}

/// Pictures straight from the renderer, without a window.
fn pictures(file: Vec<u8>, jobs: &[Job]) -> Vec<ColorImage> {
    let jobs = jobs.to_vec();
    std::thread::spawn(move || {
        com();
        let (doc, sizes, _s) = load(file.into(), &|| false).unwrap();
        jobs.iter().map(|j| render(&doc.GetPage(j.id.page).unwrap(), sizes[j.id.page as usize], j.size, cut(j.size, &j.id)).unwrap().unwrap()).collect()
    })
    .join()
    .unwrap()
}

fn job(page: u32, size: [u32; 2]) -> Job {
    Job { id: TileId { page, w: size[0], dark: false, ix: 0, iy: 0 }, size }
}

#[test]
fn two_pages() {
    let (ctx, t) = (egui::Context::default(), Instant::now());
    let mut p = Pdf::open(tiny(&[RED, BLUE], ""), ctx.clone());
    assert_eq!(p.page_text(), "");
    settle(&ctx, &mut p, false, &t);
    let State::Ready(s) = p.state() else { panic!("not open") };
    assert_eq!(s.len(), 2);
    assert!((s[0].x / s[0].y - 200.0 / 300.0).abs() < 0.01, "{s:?}");
    assert_eq!(p.page_text(), "1 / 2");
    assert!(!p.tiles.is_empty() && p.tiles.values().all(|t| t.tex.is_some()));

    // nothing changes — nothing is asked for
    let fade = Instant::now(); // the bars fade in first
    while fade.elapsed().as_millis() < 500 {
        frame(&ctx, &mut p, false, vec![], &t);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(frame(&ctx, &mut p, false, vec![], &t), Duration::MAX, "repaints without a reason: {:?}", ctx.repaint_causes());

    let key = |k| egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    frame(&ctx, &mut p, false, vec![key(Key::End)], &t);
    settle(&ctx, &mut p, false, &t);
    assert_eq!(p.page_text(), "2 / 2");
    assert!((p.offset.y + p.view.y - p.lay.size.y).abs() < 1.0, "not at the end");
    frame(&ctx, &mut p, false, vec![key(Key::PageUp)], &t);
    assert!(p.offset.y + p.view.y < p.lay.size.y - 100.0);
    frame(&ctx, &mut p, false, vec![key(Key::Home)], &t);
    assert_eq!((p.offset.y, p.page_text().as_str()), (0.0, "1 / 2"));

    // the other look replaces every picture
    settle(&ctx, &mut p, true, &t);
    assert!(p.tiles.keys().all(|k| k.dark));
}

#[test]
fn zoom_keeps_the_place_and_the_limits() {
    let (ctx, t) = (egui::Context::default(), Instant::now());
    let mut p = Pdf::open(tiny(&[RED, BLUE, RED], ""), ctx.clone());
    settle(&ctx, &mut p, false, &t);
    let at = pos2(300.0, 200.0);
    let spot = |p: &Pdf| {
        let c = p.offset + at.to_vec2();
        (c - p.lay.pages[0].min.to_vec2()) / p.lay.pages[0].size()
    };
    let before = spot(&p);
    frame(&ctx, &mut p, false, vec![egui::Event::PointerMoved(at), egui::Event::Zoom(2.0)], &t);
    let after = spot(&p);
    assert_eq!(p.zoom(), 2.0);
    assert!((before - after).length() < 0.01, "{before:?} {after:?}");
    frame(&ctx, &mut p, false, vec![egui::Event::Zoom(9.0)], &t);
    assert_eq!(p.zoom(), 4.0);
    settle(&ctx, &mut p, false, &t);
    assert!(p.tiles.len() > 1, "a big page comes in parts");
    assert!(p.texture_bytes() <= BUDGET);
    let w = p.lay.pixels(0, 1.0)[0];
    assert!(p.tiles.keys().filter(|k| k.page == 0).all(|k| k.w == w), "pictures of the old size are dropped");
    // the place found by the zoom is the place that stays
    frame(&ctx, &mut p, false, vec![egui::Event::Key { key: Key::End, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }], &t);
    p.set_zoom(1.0);
    frame(&ctx, &mut p, false, vec![], &t);
    p.set_zoom(3.0);
    frame(&ctx, &mut p, false, vec![], &t);
    let off = p.offset;
    settle(&ctx, &mut p, false, &t);
    assert_eq!(p.offset, off, "it goes on scrolling");
    frame(&ctx, &mut p, false, vec![egui::Event::Zoom(0.01)], &t);
    assert_eq!(p.zoom(), 0.5);
    settle(&ctx, &mut p, false, &t);
    assert!((0.0..=1.0).contains(&p.offset.x), "{:?}", p.offset);
}

#[test]
fn pixels_and_parts() {
    let img = &pictures(tiny(&[RED, BLUE], ""), &[job(0, [400, 600])])[0];
    assert_eq!(img.size, [400, 600]);
    let at = |x: usize, y: usize| img.pixels[y * 400 + x].to_array();
    // the red place is at the top left: neither upside down nor with red and blue mixed up
    assert_eq!((at(50, 50), at(350, 50), at(50, 500)), ([255, 0, 0, 255], [255; 4], [255; 4]));

    // parts of a turned page give the same picture as the page drawn at once
    let turned = tiny(&["0 0.5 0 RG 3 w 10 10 m 190 290 l 100 20 m 100 280 l S 1 0 0 rg 20 200 30 60 re f"], "/Rotate 90");
    let size = [3000, 2000];
    let mut j = [job(0, size), job(0, size), job(0, [1500, 1000])];
    j[1].id.ix = 1;
    let p = pictures(turned, &j);
    assert_eq!((p[0].size, p[1].size, p[2].size), ([1500, 2000], [1500, 2000], [1500, 1000]));
    let mut off = 0;
    for y in 0..1000 {
        for x in 0..1500 {
            let part = &p[x / 750];
            let i = (x % 750) * 2;
            let mean = |c: usize| [(0, 0), (1, 0), (0, 1), (1, 1)].iter().map(|(a, b)| part.pixels[(y * 2 + b) * 1500 + i + a].to_array()[c] as i32).sum::<i32>() / 4;
            let whole = p[2].pixels[y * 1500 + x].to_array();
            off += (0..3).any(|c| (mean(c) - whole[c] as i32).abs() > 40) as usize;
        }
    }
    assert!(off < 100, "{off} points differ");
}

#[test]
fn bad_files() {
    assert_eq!(reason(Vec::new()), Reason::Empty);
    assert!(matches!(reason(b"%PDF-1.4\nnothing to see here".to_vec()), Reason::Damaged(_)));
    assert!(matches!(reason(vec![0xFF; 5000]), Reason::Damaged(_)));
    let good = tiny(&[RED, BLUE], "");
    // cut anywhere: a message or what can be saved, never a crash or a hang
    for n in [10, good.len() / 4, good.len() / 2, good.len() - 30] {
        let mut p = Pdf::open(good[..n].to_vec(), egui::Context::default());
        let start = Instant::now();
        while let State::Loading = p.state() {
            assert!(start.elapsed().as_secs() < 20);
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    assert!(matches!(reason(PathBuf::from(r"C:\no such folder\no.pdf")), Reason::Read(_)));
}

#[test]
fn password() {
    // the lock of a real file: RC4 of 40 bits, "secret" (the text itself is not encrypted: nothing gets that far)
    let lock = "/ID [<000102030405060708090a0b0c0d0e0f> <000102030405060708090a0b0c0d0e0f>] /Encrypt << /Filter /Standard /V 1 /R 2 /P -4 /O <e5a8d2687bd9d0cff946b7ac55f51081dcf0d116554c4bfcb0a5e446f69ea48a> /U <290751e36c1abc5fb40ef2f5c646655466c801fe4bff29c03dfee78639ece1d7> >>";
    let mut f = tiny(&[RED], "");
    let at = f.windows(12).rposition(|w| w == b"/Root 1 0 R ").unwrap();
    f.splice(at..at, format!("{lock} ").bytes());
    assert_eq!(reason(f), Reason::Password);
}

#[test]
fn file_is_free() {
    let f = std::env::temp_dir().join(format!("pdfview-{}.pdf", std::process::id()));
    std::fs::write(&f, tiny(&[RED], "")).unwrap();
    let (ctx, t) = (egui::Context::default(), Instant::now());
    let mut p = Pdf::open(f.clone(), ctx.clone());
    settle(&ctx, &mut p, false, &t);
    std::fs::OpenOptions::new().write(true).open(&f).expect("the file is held");
    std::fs::remove_file(&f).unwrap();
    // and it still draws
    p.set_zoom(2.0);
    settle(&ctx, &mut p, false, &t);
    assert!(p.tiles.values().all(|t| t.tex.is_some()));
}

#[test]
fn dark_look() {
    let mut px = [Color32::WHITE, Color32::BLACK, Color32::from_rgb(0, 0, 255), Color32::from_rgb(200, 0, 0)];
    darken(&mut px);
    let [w, k, b, r] = px.map(|c| c.to_array().map(|v| v as i32));
    assert!((0..3).all(|i| (w[i] - DARK_PAPER.to_array()[i] as i32).abs() <= 1), "{w:?}");
    assert!(k[0] > 215 && k[0] == k[1] && k[1] == k[2], "{k:?}");
    assert!(b[2] > b[0] + 30 && b[2] > b[1] + 30 && b[0] + b[1] + b[2] > 380, "blue stays blue and can be read: {b:?}");
    assert!(r[0] > r[1] + 30 && r[0] > r[2] + 30, "{r:?}");
}

#[test]
fn broken_bmp() {
    assert!(bmp(b"").is_none() && bmp(b"BM").is_none());
    let mut d = vec![0u8; 60];
    d[..2].copy_from_slice(b"BM");
    d[10] = 54;
    d[18..22].copy_from_slice(&9999u32.to_le_bytes());
    d[22..26].copy_from_slice(&i32::MIN.to_le_bytes());
    d[28] = 32;
    assert!(bmp(&d).is_none());
}

#[test]
fn layout_of_mixed_pages() {
    let l = Layout::new(&[vec2(600.0, 800.0), vec2(1200.0, 800.0), vec2(300.0, 300.0), vec2(600.0, 800.0)], 624.0, 600.0, 1.0, 1.0);
    let w: Vec<f32> = l.pages.iter().map(|p| p.width()).collect();
    assert_eq!(w, [600.0, 600.0, 300.0, 600.0]);
    assert_eq!(l.size.x, 624.0, "no bar at the bottom");
    assert_eq!(l.pages[1].top() - l.pages[0].bottom(), GAP);
    assert_eq!(l.between(0.0, 5.0), 0..0);
    assert_eq!(l.between(0.0, l.size.y), 0..4);
}

/// `TEKA_PDF=<file>;<file> cargo test --release pdf_times -- --ignored --nocapture`
#[test]
#[ignore]
fn pdf_times() {
    com();
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
    for f in std::env::var("TEKA_PDF").unwrap_or_default().split(';') {
        for _ in 0..2 {
            let t = Instant::now();
            let (doc, sizes, _s) = match load(PathBuf::from(f).into(), &|| false) {
                Ok(d) => d,
                Err(e) => {
                    println!("{f}: {e:?}, {:.0} ms", ms(t));
                    break;
                }
            };
            let open = ms(t);
            let mut each = Vec::new();
            let mut dark = 0.0;
            for (i, s) in sizes.iter().enumerate().take(40) {
                let t = Instant::now();
                let j = job(i as u32, [1000, (1000.0 * s.y / s.x) as u32]);
                let img = render(&doc.GetPage(i as u32).unwrap(), *s, j.size, cut(j.size, &j.id));
                each.push(ms(t));
                let t = Instant::now();
                if let Ok(Some(mut i)) = img {
                    darken(&mut i.pixels);
                }
                dark = ms(t);
            }
            let first = each[0];
            each.sort_by(f64::total_cmp);
            println!("{f}: {} pages, open {open:.0} ms, first page {first:.0}, median {:.0}, worst {:.0}, dark look {dark:.1}", sizes.len(), each[each.len() / 2], each[each.len() - 1]);
        }
    }
}

#[test]
fn light_letters_stay_readable() {
    // full ink, half of it (an edge), paper, and inks that are turned over as usual
    assert_eq!(light_ink(Color32::from_rgb(255, 255, 0)), Some(Color32::from_rgb(255, 255, 0)));
    let half = light_ink(Color32::from_rgb(255, 255, 128)).unwrap();
    assert!((130..=160).contains(&half.r()) && half.b() < 30, "{half:?}");
    for c in [Color32::WHITE, Color32::BLACK, Color32::from_rgb(255, 0, 0), Color32::from_rgb(0, 0, 255), Color32::from_rgb(180, 200, 255), Color32::from_gray(200)] {
        assert_eq!(light_ink(c), None, "{c:?}");
    }
}
