//! Pictures and links of Teka's own Markdown view. A document may come from a stranger, so only pictures lying beside
//! it are read: nothing is asked from the internet, and an address like `\\server\picture` (Windows would sign in
//! there with the user's account) is refused.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{channel, sync_channel, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use eframe::egui::{self, ColorImage, TextureHandle, Ui};

/// Marks of `<sub>` in the text: smaller letters from here, usual ones again.
pub const SMALL: char = '\u{E000}';
pub const USUAL: char = '\u{E001}';

/// Wider pictures are read smaller: the page is not wider than 980 points.
const MAX_SIDE: u32 = 2000;
/// A bigger file is not read.
const MAX_FILE: u64 = 64 << 20;

enum Pic {
    /// Not read yet, or let go to spare memory: then its size is known.
    Waiting(Option<(u32, u32)>),
    Loading(Receiver<Option<(ColorImage, (u32, u32))>>, Option<(u32, u32)>),
    /// The texture, the size in the file, when it was last in view, and whether it moves.
    Ready(TextureHandle, (u32, u32), Instant, Motion),
    Missing,
}

/// A GIF. Its frames come from a thread one by one, two of them wait at most: a long film would not fit into the memory.
enum Motion {
    Still,
    /// It may move: nobody has looked yet, or it was out of view and has been stopped.
    Rests,
    /// The frames to come and when the next one is due.
    Plays(Receiver<(ColorImage, u32)>, Instant),
}

/// Films moving at the same time. One frame of a bigger one takes too long to be put on the screen.
const FILMS: usize = 8;
const FILM_PIXELS: u32 = 4_000_000;

/// Pictures read at the same time, and what their textures may take: a page may name hundreds of them.
const AT_ONCE: usize = 3;
const BUDGET: usize = 256 << 20;

/// What the Markdown view keeps between frames.
#[derive(Default)]
pub struct Pics {
    /// The folder of the document; None — it is in an archive.
    dir: Option<PathBuf>,
    map: HashMap<String, Pic>,
    /// Blocks of a long text by their first line: the height and the line after them. They are for one width.
    pub blocks: HashMap<usize, (f32, usize)>,
    pub width: f32,
    /// Lines inside `<div align="center">` and the like, from-to; found once.
    center: Option<Vec<(usize, usize)>>,
    /// The heading to scroll to (a link inside the document).
    go: Option<String>,
    /// The document to open instead of this one (a link to a file beside it).
    pub open: Option<PathBuf>,
}

impl Pics {
    pub fn beside(file: &Path) -> Self {
        Pics { dir: file.parent().map(Path::to_path_buf), ..Default::default() }
    }

    /// A line of text with links. A click opens an address of the internet in the browser (the address is in the hint),
    /// scrolls to a heading or opens a document beside this one.
    pub fn linked(&mut self, ui: &mut Ui, job: egui::text::LayoutJob, links: &[(usize, usize, String)]) {
        if links.is_empty() {
            ui.add(egui::Label::new(job).wrap());
            return;
        }
        let color = ui.visuals().text_color();
        let (pos, galley, r) = egui::Label::new(job).wrap().layout_in_ui(ui);
        let over = r.hover_pos().and_then(|p| {
            links.iter().find(|(a, b, _)| {
                // letter by letter: a link may go over to the next row
                (*a..*b).any(|i| {
                    let (x, y) = (galley.pos_from_cursor(egui::text::CCursor::new(i)), galley.pos_from_cursor(egui::text::CCursor::new(i + 1)));
                    egui::Rect::from_min_max(x.min, egui::pos2(if y.top() > x.top() { x.right() + 8.0 } else { y.right() }, x.bottom())).translate(pos.to_vec2()).contains(p)
                })
            })
        });
        let size = galley.job.sections.first().map_or(16.0, |s| s.format.font_id.size);
        let shape = galley.clone();
        let galley_pos = |i: usize| shape.pos_from_cursor(egui::text::CCursor::new(i));
        egui::text_selection::LabelSelectionState::label_text_selection(ui, &r, pos, galley, color, egui::Stroke::NONE);
        // the lines under the links: right below the letters, not at the bottom of the tall row
        let accent = crate::theme::pal().accent;
        for (a, b, _) in links {
            let mut k = *a;
            while k < *b {
                let x = galley_pos(k);
                let mut e = k + 1;
                while e < *b && (galley_pos(e).top() - x.top()).abs() < 1.0 {
                    e += 1;
                }
                let end = galley_pos(e);
                let right = if (end.top() - x.top()).abs() < 1.0 { end.right() } else { galley_pos(e - 1).right() + size * 0.5 };
                let y = (x.center().y + size * 0.52).round();
                ui.painter().hline(pos.x + x.left()..=pos.x + right, pos.y + y, egui::Stroke::new(1.0_f32, accent));
                k = e;
            }
        }
        if let Some((_, _, url)) = over {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            if r.clicked() {
                if is_web(url) {
                    crate::win::open_url(url);
                } else if let Some(a) = url.strip_prefix('#') {
                    self.go = decode(a);
                } else if let (Some(d), Some(p)) = (&self.dir, relative(url).filter(|p| crate::docview::is_md(p))) {
                    self.open = Some(d.join(p));
                }
                ui.ctx().request_repaint();
            }
            r.on_hover_text(url);
        }
    }

    pub fn centered(&mut self, lines: &[&str], i: usize) -> bool {
        self.center.get_or_insert_with(|| centered(lines)).iter().any(|r| (r.0..=r.1).contains(&i))
    }

    /// A heading is about to be drawn: scroll here if a link led to it.
    pub fn heading(&mut self, ui: &mut Ui, text: &str) {
        if self.go.as_ref().is_some_and(|g| *g == anchor(text)) {
            self.go = None;
            ui.scroll_to_cursor(Some(egui::Align::TOP));
        }
    }

    /// A link to a heading has been clicked: all blocks are to be gone through.
    /// Pictures are still being read.
    pub fn waits(&self) -> bool {
        self.map.values().any(|p| matches!(p, Pic::Loading(..)))
    }

    pub fn going(&self) -> bool {
        self.go.is_some()
    }

    /// The end of a frame: a heading that has not been found is not there.
    pub fn arrived(&mut self) {
        self.go = None;
    }

    pub fn draw(&mut self, ui: &mut Ui, p: &Picture) {
        let path = self.dir.as_deref().and_then(|d| local(d, &p.src));
        // one picture under several spellings (“a.png?1”, “a.png?2”) is read once
        let key = path.as_ref().map_or_else(|| p.src.clone(), |p| p.to_string_lossy().to_lowercase());
        if !self.map.contains_key(&key) {
            self.map.insert(key.clone(), if path.is_some() { Pic::Waiting(None) } else { Pic::Missing });
        }
        let busy = self.map.values().filter(|p| matches!(p, Pic::Loading(..))).count();
        let films = self.map.values().filter(|p| matches!(p, Pic::Ready(_, _, _, Motion::Plays(..)))).count();
        let film = path.clone().filter(|p| crate::imaging::is_gif(p));
        let room = ui.available_width();
        let fit = |(w, h): (u32, u32)| {
            let w1 = p.width.unwrap_or(w as f32).min(w as f32).min(room).max(1.0);
            egui::vec2(w1, w1 * h as f32 / w.max(1) as f32)
        };
        let Some(pic) = self.map.get_mut(&key) else { return };
        let size = match pic {
            Pic::Waiting(s) | Pic::Loading(_, s) => s.map_or(egui::vec2(1.0, 120.0), fit),
            Pic::Ready(_, s, ..) => fit(*s),
            Pic::Missing => egui::vec2(1.0, 20.0),
        };
        let view = ui.clip_rect();
        let top = ui.cursor().top();
        let near = |by: f32| top < view.bottom() + by && top + size.y > view.top() - by;
        if let (Pic::Waiting(s), true, Some(path)) = (&*pic, near(800.0) && busy < AT_ONCE, path) {
            *pic = load(path, ui.ctx().clone()).map_or(Pic::Missing, |rx| Pic::Loading(rx, *s));
        }
        if let Pic::Loading(rx, known) = pic {
            match rx.try_recv() {
                Ok(Some((img, orig))) => {
                    let new = *known != Some(orig);
                    *pic = Pic::Ready(ui.ctx().load_texture("md-picture", img, egui::TextureOptions::LINEAR), orig, Instant::now(), if film.is_some() { Motion::Rests } else { Motion::Still });
                    if new {
                        // the heights below were measured without the picture
                        self.blocks.clear();
                    }
                }
                Ok(None) | Err(TryRecvError::Disconnected) => *pic = Pic::Missing,
                Err(TryRecvError::Empty) => {}
            }
        }
        match pic {
            Pic::Ready(tex, orig, seen, motion) => {
                if near(0.0) {
                    *seen = Instant::now();
                    if let (Motion::Rests, true, Some(f)) = (&*motion, films < FILMS, film) {
                        *motion = play(f).map_or(Motion::Still, |rx| Motion::Plays(rx, Instant::now()));
                    }
                    move_on(ui.ctx(), tex, motion);
                }
                let size = fit(*orig);
                let r = ui.add(egui::Image::new((tex.id(), size)).fit_to_exact_size(size).alt_text(&p.alt));
                if !p.alt.is_empty() {
                    r.on_hover_text(&p.alt);
                }
            }
            Pic::Waiting(_) | Pic::Loading(..) => {
                ui.allocate_space(size);
            }
            Pic::Missing => {
                let name = if p.alt.is_empty() { &p.src } else { &p.alt };
                let tip = if is_web(&p.src) {
                    crate::i18n::t("Картинки з інтернету «Тека» не завантажує: сайт дізнався б, що ви відкрили цей файл.")
                } else {
                    crate::i18n::t("Картинки немає поруч із файлом.")
                };
                ui.label(egui::RichText::new(format!("[{name}]")).color(crate::theme::pal().dim)).on_hover_text(format!("{tip}\n{}", p.src));
            }
        }
        self.spare();
    }

    /// Lets go of the pictures seen longest ago when all together take too much.
    fn spare(&mut self) {
        // a film out of view is stopped: its thread ends when nobody takes the frames
        for p in self.map.values_mut() {
            if let Pic::Ready(_, _, seen, m @ Motion::Plays(..)) = p {
                if seen.elapsed() > Duration::from_secs(2) {
                    *m = Motion::Rests;
                }
            }
        }
        let mut all: Vec<(Instant, String, usize)> = self.map.iter().filter_map(|(k, p)| match p {
            Pic::Ready(t, _, seen, _) => Some((*seen, k.clone(), t.byte_size())),
            _ => None,
        }).collect();
        let mut sum: usize = all.iter().map(|a| a.2).sum();
        if sum <= BUDGET {
            return;
        }
        all.sort();
        for (seen, k, bytes) in all {
            if sum <= BUDGET || seen.elapsed() < Duration::from_secs(1) {
                break;
            }
            if let Some(p) = self.map.get_mut(&k) {
                if let Pic::Ready(_, size, ..) = p {
                    *p = Pic::Waiting(Some(*size));
                    sum -= bytes;
                }
            }
        }
    }
}

/// The next frame when its time has come.
fn move_on(ctx: &egui::Context, tex: &mut TextureHandle, motion: &mut Motion) {
    let Motion::Plays(rx, due) = motion else { return };
    let now = Instant::now();
    if now >= *due {
        match rx.try_recv() {
            Ok((img, delay)) => {
                tex.set(img, egui::TextureOptions::LINEAR);
                // counted from the time it was due, or a film would go slower than it should; after a pause — from now
                let from = if now - *due > Duration::from_millis(200) { now } else { *due };
                *due = from + Duration::from_millis(delay as u64);
            }
            Err(TryRecvError::Empty) => *due = now + Duration::from_millis(10),
            Err(TryRecvError::Disconnected) => {
                *motion = Motion::Still;
                return;
            }
        }
    }
    ctx.request_repaint_after(due.saturating_duration_since(now));
}

/// The frames of a GIF, again and again, until the receiver is dropped. A still one ends at once.
fn play(path: PathBuf) -> Option<Receiver<(ColorImage, u32)>> {
    let (tx, rx) = sync_channel(2);
    let run = std::thread::Builder::new().name("md-film".into()).spawn(move || {
        crate::win::com_init();
        if !std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= MAX_FILE) {
            return;
        }
        let Ok(data) = std::fs::read(&path) else { return };
        crate::imaging::gif_frames(&data, true, |px, (w, h), delay| {
            w * h <= FILM_PIXELS && tx.send((ColorImage::from_rgba_unmultiplied([w as usize, h as usize], px), delay)).is_ok()
        });
    });
    run.ok().map(|_| rx)
}

/// None — Windows gives no more threads.
fn load(path: PathBuf, ctx: egui::Context) -> Option<Receiver<Option<(ColorImage, (u32, u32))>>> {
    let (tx, rx) = channel();
    let run = std::thread::Builder::new().name("md-picture".into()).spawn(move || {
        crate::win::com_init();
        let small = std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= MAX_FILE);
        let img = small.then(|| crate::imaging::decode_file(&path, Some(MAX_SIDE)).ok()).flatten();
        let _ = tx.send(img.map(|i| (ColorImage::from_rgba_unmultiplied([i.width as usize, i.height as usize], &i.rgba), i.orig)));
        ctx.request_repaint();
    });
    run.ok().map(|_| rx)
}

pub fn is_web(src: &str) -> bool {
    let s = src.to_ascii_lowercase();
    s.starts_with("https://") || s.starts_with("http://")
}

/// The picture `src` of a document in `dir`: only a relative path to an image.
fn local(dir: &Path, src: &str) -> Option<PathBuf> {
    relative(src).filter(|p| crate::imaging::is_image(p)).map(|p| dir.join(p))
}

fn decode(src: &str) -> Option<String> {
    let mut bytes = Vec::new();
    let b = src.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match (b[i], b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(v)) => {
                bytes.push(v);
                i += 3;
            }
            (c, _) => {
                bytes.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(bytes).ok()
}

/// A path that cannot lead to a server or to another drive.
fn relative(src: &str) -> Option<PathBuf> {
    let s = decode(src.split(['?', '#']).next()?)?.replace('/', "\\");
    // checked after decoding: “%5C%5Cserver” is an address of a server too
    let p = Path::new(&s);
    let relative = p.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir | Component::ParentDir));
    if s.is_empty() || s.contains([':', '\0']) || !relative {
        return None;
    }
    Some(p.to_path_buf())
}

#[derive(Debug, PartialEq)]
pub struct Picture {
    pub alt: String,
    pub src: String,
    pub width: Option<f32>,
}

/// Tags that only lay out the text: they are left out, the rest of the line stays.
const TAGS: &[&str] = &[
    "div", "p", "br", "hr", "img", "sub", "sup", "b", "i", "strong", "em", "u", "span", "a", "center", "kbd", "picture", "source", "details", "summary", "h1", "h2",
    "h3", "h4", "h5", "h6", "video",
];

/// A line without the tags and the pictures, and the pictures of it. `code` between ` stays as it is.
pub fn split(line: &str) -> (String, Vec<Picture>) {
    let (mut text, mut pics) = (String::new(), Vec::new());
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        if c == '`' {
            if let Some(e) = near(&rest[1..]).find('`') {
                text.push_str(&rest[..e + 2]);
                rest = &rest[e + 2..];
                continue;
            }
        }
        if rest.starts_with("<!--") {
            rest = rest.find("-->").map_or("", |e| &rest[e + 3..]);
            continue;
        }
        if c == '<' {
            if let Some((name, tag, after)) = tag(rest) {
                if name == "img" {
                    if let Some(src) = attr(tag, "src") {
                        pics.push(Picture { alt: attr(tag, "alt").unwrap_or_default(), src, width: attr(tag, "width").and_then(|w| w.trim_end_matches("px").parse().ok()) });
                    }
                }
                match name.as_str() {
                    "b" | "strong" => text.push_str("**"),
                    "br" => text.push('\n'),
                    "sub" | "sup" => text.push(if rest.starts_with("</") { USUAL } else { SMALL }),
                    _ => {}
                }
                rest = if name == "br" { after.trim_start_matches(' ') } else { after };
                continue;
            }
        }
        // a picture that is a link: only the picture is left
        let linked = rest.starts_with("[![");
        if linked || rest.starts_with("![") {
            if let Some((p, after)) = picture(&rest[linked as usize..]) {
                pics.push(p);
                rest = after;
                if linked {
                    rest = rest.strip_prefix("](").and_then(|r| r.find(')').map(|e| &r[e + 1..])).unwrap_or(rest);
                }
                continue;
            }
        }
        text.push(c);
        rest = &rest[c.len_utf8()..];
    }
    (text, pics)
}

/// How far the end of a tag or of a link is looked for: a file of nothing but beginnings would take minutes.
const FAR: usize = 4096;

/// The beginning of the text, at most `FAR` bytes, cut between letters.
fn near(s: &str) -> &str {
    let mut n = s.len().min(FAR);
    while !s.is_char_boundary(n) {
        n -= 1;
    }
    &s[..n]
}

/// The address of a link without its title: `a.md "Title"`, `<a b.md>`.
pub fn address(s: &str) -> String {
    let s = s.trim();
    match s.strip_prefix('<').and_then(|s| s.split_once('>')) {
        Some((a, _)) => a.into(),
        None => s.split([' ', '\t', '\n']).next().unwrap_or("").into(),
    }
}

/// `![alt](src "title")`
fn picture(s: &str) -> Option<(Picture, &str)> {
    let s = s.strip_prefix("![")?;
    let at = near(s).find("](")?;
    let (alt, s) = (&s[..at], &s[at + 2..]);
    let (inside, after) = match s.strip_prefix('<') {
        Some(s) => {
            let at = near(s).find('>')?;
            let r = &s[at + 1..];
            (&s[..at], &r[near(r).find(')')? + 1..])
        }
        None => {
            let at = near(s).find(')')?;
            let (all, r) = (&s[..at], &s[at + 1..]);
            (all.trim().split(" \"").next().unwrap_or("").trim(), r)
        }
    };
    Some((Picture { alt: alt.into(), src: inside.into(), width: None }, after))
}

/// Parts of the document laid out in the middle; found in one pass.
fn centered(lines: &[&str]) -> Vec<(usize, usize)> {
    let count = |low: &str, what: &str| low.match_indices(what).filter(|(i, _)| !low[i + what.len()..].starts_with(|c: char| c.is_alphanumeric())).count() as i32;
    let (mut out, mut code) = (Vec::new(), false);
    // the tag that began it, its line and how many of them are open
    let mut open: Option<(String, usize, i32)> = None;
    for (i, line) in lines.iter().enumerate() {
        let l = line.trim_start();
        code ^= l.starts_with("```");
        if open.is_none() && !code && l.starts_with('<') {
            open = tag(l).filter(|t| t.0 == "center" || attr(t.1, "align").is_some_and(|a| a.eq_ignore_ascii_case("center"))).map(|t| (t.0, i, 0));
        }
        if let Some((name, from, depth)) = &mut open {
            if line.contains('<') {
                let low = line.to_ascii_lowercase();
                *depth += count(&low, &format!("<{name}")) - count(&low, &format!("</{name}"));
                if *depth <= 0 {
                    out.push((*from, i));
                    open = None;
                }
            }
        }
    }
    // (without the end the rest of the document would be in the middle: it is not)
    out
}

/// The tag at the beginning: its name, its text and what comes after it.
fn tag(s: &str) -> Option<(String, &str, &str)> {
    let s = s.strip_prefix('<')?;
    let e = near(s).find('>')?;
    let body = s[..e].trim_start_matches('/');
    let name: String = body.chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    TAGS.contains(&name.as_str()).then(|| (name, body, &s[e + 1..]))
}

fn attr(tag: &str, name: &str) -> Option<String> {
    let i = tag.to_ascii_lowercase().find(&format!(" {name}="))? + name.len() + 2;
    let v = &tag[i..];
    Some(match v.chars().next()? {
        q @ ('"' | '\'') => v[1..].split(q).next()?.into(),
        _ => v.split_whitespace().next()?.trim_end_matches('/').into(),
    })
}

/// The name of a heading in links to it, as on GitHub.
fn anchor(heading: &str) -> String {
    heading.trim().to_lowercase().chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_')).map(|c| if c == ' ' { '-' } else { c }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pictures_beside_the_file() {
        let d = Path::new("C:\\docs");
        assert_eq!(local(d, "img/a%20b.png?raw=true"), Some(PathBuf::from("C:\\docs\\img\\a b.png")));
        assert_eq!(local(d, "../x.jpg"), Some(PathBuf::from("C:\\docs\\..\\x.jpg")));
        for bad in [
            "https://example.com/a.png", "//server/share/a.png", "\\\\server\\share\\a.png", "%5C%5Cserver%5Cshare%5Ca.png", "%2F%2Fserver/a.png", "/a.png", "C:\\a.png", "C:a.png",
            "file:///C:/a.png", "file://server/a.png", "a.exe", "a.png:stream.png", "",
        ] {
            assert_eq!(local(d, bad), None, "{bad}");
        }
    }

    #[test]
    fn center() {
        assert_eq!(centered(&["a", "<div align=\"center\">", "", "<div>x</div>", "b", "</div>", "c"]), [(1, 5)]);
        assert_eq!(centered(&["<p align=center>x</p>", "y"]), [(0, 0)]);
        assert_eq!(centered(&["<div align=\"center\">", "x"]), []);
        assert_eq!(centered(&["<p align=\"center\"><picture>x</picture></p>", "y"]), [(0, 0)]);
        // letters before “>” that are not a tag: these ended the program
        assert_eq!(centered(&["> цитата", ">", "Я > б", "Текст: `<код>.txt`", "<", "<>"]), []);
    }

    #[test]
    fn beginnings_without_an_end() {
        let t = Instant::now();
        for s in ["<", "![", "`", "[", "<p align=center>\n", "![a](", "<!--"] {
            let long = s.repeat(200_000);
            split(&long);
            centered(&long.lines().collect::<Vec<_>>());
        }
        assert!(t.elapsed() < Duration::from_secs(20), "{:?}", t.elapsed());
        assert_eq!(address("a.md \"Title\""), "a.md");
        assert_eq!(address("<a b.md>"), "a b.md");
        assert_eq!(address("https://a.b/c"), "https://a.b/c");
    }

    #[test]
    fn anchors() {
        assert_eq!(anchor("Вікно за хвилину"), "вікно-за-хвилину");
        assert_eq!(anchor("Files: copy, move"), "files-copy-move");
    }

    #[test]
    fn pictures_in_a_line() {
        let p = |alt: &str, src: &str, width| Picture { alt: alt.into(), src: src.into(), width };
        assert_eq!(split("![Вікно](docs/a.png)"), (String::new(), vec![p("Вікно", "docs/a.png", None)]));
        assert_eq!(split("a ![x](<b c.png>) b"), ("a  b".into(), vec![p("x", "b c.png", None)]));
        assert_eq!(split("![x](a.png \"title\")").1, vec![p("x", "a.png", None)]);
        assert_eq!(split("[![CI](https://e.com/b.svg)](https://e.com)"), (String::new(), vec![p("CI", "https://e.com/b.svg", None)]));
        assert_eq!(split("<img src=\"docs/i.png\" width=\"112\" alt=\"Icon\">").1, vec![p("Icon", "docs/i.png", Some(112.0))]);
        assert_eq!(split("<sub><b>Так</b> і ні</sub>").0, "\u{E000}**Так** і ні\u{E001}");
        assert_eq!(split("a<br> b").0, "a\nb");
        // code, comparisons and unfinished things stay as they are
        for s in ["`![a](b.png) <b>`", "a < b і c > d", "Vec<u8>", "![немає кінця", "<b", "[текст](a.md)"] {
            assert_eq!(split(s), (s.to_string(), vec![]), "{s}");
        }
    }

    /// Two frames of 4×2: the second paints only a part, and the film begins anew with an empty canvas.
    #[test]
    fn film_goes_round() {
        crate::win::com_init();
        let mut g: Vec<u8> = b"GIF89a\x04\0\x02\0\x80\0\0\xff\0\0\0\0\xff".to_vec();
        for (left, w, code) in [(0u8, 4u8, 0u8), (2, 2, 1)] {
            g.extend([0x21, 0xF9, 4, 4, 5, 0, 0, 0, 0x2C, left, 0, 0, 0, w, 0, 2, 0, 0, 2]);
            // LZW by hand: clear before every two points, so all codes stay 3 bits wide
            let (mut bits, mut n, mut data) = (0u32, 0, Vec::new());
            let mut put = |v: u32, data: &mut Vec<u8>| {
                bits |= v << n;
                n += 3;
                while n >= 8 {
                    data.push(bits as u8);
                    bits >>= 8;
                    n -= 8;
                }
            };
            for _ in 0..w {
                put(4, &mut data);
                put(code as u32, &mut data);
                put(code as u32, &mut data);
            }
            put(5, &mut data);
            put(0, &mut data);
            put(0, &mut data);
            g.push(data.len() as u8);
            g.extend(data);
            g.push(0);
        }
        g.push(0x3B);
        let mut seen = Vec::new();
        let n = crate::imaging::gif_frames(&g, true, |px, size, delay| {
            assert_eq!((size, delay), ((4, 2), 50));
            seen.push((px[0], px[2], px[12], px[14]));
            seen.len() < 5
        });
        // red, then its right half is blue, then red again
        assert_eq!(n, Some(2));
        assert_eq!(seen, [(255, 0, 255, 0), (255, 0, 0, 255), (255, 0, 255, 0), (255, 0, 0, 255), (255, 0, 255, 0)]);
        // a broken one ends and does not go round for ever
        for cut in 0..g.len() {
            let mut k = 0;
            crate::imaging::gif_frames(&g[..cut], true, |_, _, _| {
                k += 1;
                k < 9
            });
        }
    }
}
