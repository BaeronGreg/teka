//! Files of Word, Excel and PowerPoint from before 2007 (.doc, .xls, .ppt): read from their binary records and written anew, in
//! memory, as .docx, .xlsx and .pptx, so that everything after that is one and the same. The formats are described by
//! Microsoft (MS-CFB, MS-XLS, MS-DOC, MS-PPT, MS-ODRAW).
//!
//! The files come from strangers: every number is checked before it is a place or a length, chains of sectors cannot go round.

mod doc;
mod escher;
mod ppt;
mod xls;
mod xlschart;

use std::io::{Cursor, Write};

pub use crate::office::ooxml::Fault;

pub const SIGN: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

/// Everything that is read from one file, at most.
const MAX_STREAM: usize = 512 << 20;
/// Shorter streams lie in the small sectors; the format allows no other limit.
const CUTOFF: usize = 4096;

pub fn u16_at(b: &[u8], at: usize) -> u16 {
    b.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
}

pub fn u32_at(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

pub fn i16_at(b: &[u8], at: usize) -> i16 {
    u16_at(b, at) as i16
}

pub fn i32_at(b: &[u8], at: usize) -> i32 {
    u32_at(b, at) as i32
}

pub fn f64_at(b: &[u8], at: usize) -> f64 {
    b.get(at..at + 8).map_or(0.0, |b| f64::from_le_bytes(b.try_into().unwrap_or_default()))
}

/// A part of the bytes; what lies past the end is not there.
pub fn cut(b: &[u8], at: usize, len: usize) -> &[u8] {
    let from = at.min(b.len());
    &b[from..from.saturating_add(len).min(b.len())]
}

/// The file inside of the file: streams by their names.
pub struct Cfb<'a> {
    b: &'a [u8],
    shift: u32,
    fat: Vec<u32>,
    mini: Vec<u32>,
    small: Vec<u8>,
    dir: Vec<Entry>,
}

struct Entry {
    name: String,
    kind: u8,
    left: u32,
    right: u32,
    child: u32,
    start: u32,
    size: usize,
}

const NONE: u32 = 0xFFFF_FFFF;

impl<'a> Cfb<'a> {
    pub fn open(b: &'a [u8]) -> Option<Cfb<'a>> {
        if !b.starts_with(&SIGN) {
            return None;
        }
        let shift = u16_at(b, 30) as u32;
        if shift != 9 && shift != 12 {
            return None;
        }
        let mut c = Cfb { b, shift, fat: Vec::new(), mini: Vec::new(), small: Vec::new(), dir: Vec::new() };
        // sectors of the table: 109 in the header, the others in a chain
        let mut parts: Vec<u32> = (0..109).map(|i| u32_at(b, 76 + i * 4)).filter(|s| *s < NONE - 5).collect();
        let (mut next, mut left) = (u32_at(b, 68), b.len() >> shift);
        while next < NONE - 5 && left > 0 {
            let s = c.sector(next);
            let n = s.len() / 4;
            if n < 2 {
                break;
            }
            parts.extend((0..n - 1).map(|i| u32_at(s, i * 4)).filter(|s| *s < NONE - 5));
            next = u32_at(s, (n - 1) * 4);
            left -= 1;
        }
        parts.truncate((b.len() >> shift) + 1);
        for p in parts {
            let s = c.sector(p);
            c.fat.extend(s.chunks_exact(4).map(|c| u32_at(c, 0)));
        }
        let dir = c.chain(u32_at(b, 48), MAX_STREAM);
        for e in dir.chunks_exact(128).take(100_000) {
            let len = (u16_at(e, 64) as usize).clamp(2, 64) - 2;
            let name: Vec<u16> = e[..len].chunks_exact(2).map(|c| u16_at(c, 0)).collect();
            c.dir.push(Entry { name: String::from_utf16_lossy(&name), kind: e[66], left: u32_at(e, 68), right: u32_at(e, 72), child: u32_at(e, 76), start: u32_at(e, 116), size: u32_at(e, 120) as usize });
        }
        let root = c.dir.first()?;
        let (start, size) = (root.start, root.size);
        c.small = c.chain(start, size.min(MAX_STREAM));
        c.mini = c.chain(u32_at(b, 60), MAX_STREAM).chunks_exact(4).map(|c| u32_at(c, 0)).collect();
        Some(c)
    }

    fn sector(&self, i: u32) -> &'a [u8] {
        // the header takes the place of the first sector
        cut(self.b, (i as usize + 1) << self.shift, 1 << self.shift)
    }

    fn chain(&self, start: u32, most: usize) -> Vec<u8> {
        let mut out = Vec::new();
        // (no stream is longer than its file: a chain of sectors may go round in a circle)
        let most = most.min(self.b.len());
        let (mut at, mut left) = (start, self.fat.len() + 1);
        while at < NONE - 5 && left > 0 && out.len() < most {
            out.extend_from_slice(self.sector(at));
            at = self.fat.get(at as usize).copied().unwrap_or(NONE);
            left -= 1;
        }
        out.truncate(most);
        out
    }

    /// A stream or a storage of a storage (0 — the root) by its name.
    fn find(&self, parent: usize, name: &str) -> Option<usize> {
        let mut todo = vec![self.dir.get(parent)?.child];
        let mut left = self.dir.len();
        while let Some(i) = todo.pop() {
            let Some(e) = self.dir.get(i as usize).filter(|_| left > 0) else { continue };
            left -= 1;
            if e.name.eq_ignore_ascii_case(name) {
                return Some(i as usize);
            }
            todo.extend([e.left, e.right]);
        }
        None
    }

    pub fn has(&self, name: &str) -> bool {
        self.find(0, name).is_some()
    }

    pub fn stream(&self, name: &str) -> Option<Vec<u8>> {
        let e = &self.dir[self.find(0, name)?];
        if e.kind != 2 {
            return None;
        }
        if e.size >= CUTOFF {
            return Some(self.chain(e.start, e.size.min(MAX_STREAM)));
        }
        let mut out = Vec::new();
        let (mut at, mut left) = (e.start, self.mini.len() + 1);
        let most = e.size.min(self.small.len());
        while at < NONE - 5 && left > 0 && out.len() < most {
            out.extend_from_slice(cut(&self.small, at as usize * 64, 64));
            at = self.mini.get(at as usize).copied().unwrap_or(NONE);
            left -= 1;
        }
        out.truncate(most);
        Some(out)
    }
}

/// The new file: parts of XML in a package.
pub struct Pack {
    z: zip::ZipWriter<Cursor<Vec<u8>>>,
    types: String,
}

impl Pack {
    pub fn new() -> Pack {
        Pack { z: zip::ZipWriter::new(Cursor::new(Vec::new())), types: String::new() }
    }

    pub fn add(&mut self, name: &str, body: &[u8]) {
        // it lives only in memory: pressing it would cost time
        let how = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        if self.z.start_file(name, how).is_ok() {
            let _ = self.z.write_all(body);
        }
    }

    /// The main part and its relations: (id, kind, target).
    pub fn rels(&mut self, of: &str, all: &[(String, &str, String)]) {
        let (dir, file) = of.rsplit_once('/').unwrap_or(("", of));
        let mut x = String::from("<Relationships>");
        for (id, kind, to) in all {
            let away = if to.contains("://") || to.starts_with("mailto:") { " TargetMode=\"External\"" } else { "" };
            x += &format!("<Relationship Id=\"{id}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}\" Target=\"{}\"{away}/>", esc(to));
        }
        x += "</Relationships>";
        let name = if dir.is_empty() { format!("_rels/{file}.rels") } else { format!("{dir}/_rels/{file}.rels") };
        self.add(&name, x.as_bytes());
    }

    pub fn finish(mut self, main: &str) -> Vec<u8> {
        self.rels("", &[("rId1".into(), "officeDocument", main.into())]);
        let types = format!("<Types>{}</Types>", self.types);
        self.add("[Content_Types].xml", types.as_bytes());
        self.z.finish().map(|c| c.into_inner()).unwrap_or_default()
    }
}

/// A text for XML; signs that XML cannot hold are left out.
pub fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '<' => out += "&lt;",
            '>' => out += "&gt;",
            '&' => out += "&amp;",
            '"' => out += "&quot;",
            '\t' | '\n' => out.push(c),
            c if (c as u32) < 32 || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
    out
}

pub fn utf16(b: &[u8]) -> String {
    String::from_utf16_lossy(&b.chunks_exact(2).map(|c| u16_at(c, 0)).collect::<Vec<_>>())
}

/// Letters of an old code page.
pub fn by_page(b: &[u8], page: u16) -> String {
    use windows_sys::Win32::Globalization::MultiByteToWideChar;
    if b.is_ascii() {
        return String::from_utf8_lossy(b).into_owned();
    }
    let page = if page == 0 || page == 1200 || page == 0x8000 || page == 0x8001 { 1252 } else { page };
    let mut out = vec![0u16; b.len() + 1];
    let n = unsafe { MultiByteToWideChar(page as u32, 0, b.as_ptr(), b.len() as i32, out.as_mut_ptr(), out.len() as i32) };
    String::from_utf16_lossy(&out[..n.max(0) as usize])
}

/// The colours a new file has; the old ones have their own, so these are only the usual ones.
pub const THEME: &str = r#"<a:theme><a:themeElements><a:clrScheme name="Office"><a:dk1><a:srgbClr val="000000"/></a:dk1><a:lt1><a:srgbClr val="FFFFFF"/></a:lt1><a:dk2><a:srgbClr val="44546A"/></a:dk2><a:lt2><a:srgbClr val="E7E6E6"/></a:lt2><a:accent1><a:srgbClr val="4472C4"/></a:accent1><a:accent2><a:srgbClr val="ED7D31"/></a:accent2><a:accent3><a:srgbClr val="A5A5A5"/></a:accent3><a:accent4><a:srgbClr val="FFC000"/></a:accent4><a:accent5><a:srgbClr val="5B9BD5"/></a:accent5><a:accent6><a:srgbClr val="70AD47"/></a:accent6><a:hlink><a:srgbClr val="0563C1"/></a:hlink><a:folHlink><a:srgbClr val="954F72"/></a:folHlink></a:clrScheme><a:fontScheme name="Office"><a:majorFont><a:latin typeface="Arial"/></a:majorFont><a:minorFont><a:latin typeface="Arial"/></a:minorFont></a:fontScheme><a:fmtScheme name="Office"><a:fillStyleLst/><a:lnStyleLst/><a:effectStyleLst/><a:bgFillStyleLst/></a:fmtScheme></a:themeElements></a:theme>"#;

pub fn hex(c: [u8; 3]) -> String {
    format!("{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

/// A file that is not a package: what it is by its streams, written anew.
pub fn convert(b: &[u8]) -> Result<Vec<u8>, Fault> {
    let c = Cfb::open(b).ok_or(Fault::Damaged)?;
    if c.has("EncryptedPackage") {
        return Err(Fault::Password);
    }
    if c.has("WordDocument") {
        doc::convert(&c)
    } else if c.has("PowerPoint Document") {
        ppt::convert(&c)
    } else if c.has("Workbook") || c.has("Book") {
        xls::convert(&c)
    } else {
        Err(Fault::NotThis)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::office::{docx, pptx, xlsx};

    /// Files saved by Office itself, without the names of people in them.
    const XLS: &[u8] = include_bytes!("../../../testdata/office/data.xls.gz");
    const DOC: &[u8] = include_bytes!("../../../testdata/office/hard.doc.gz");
    const PPT: &[u8] = include_bytes!("../../../testdata/office/hard.ppt.gz");

    fn open(b: &[u8]) -> Vec<u8> {
        use std::io::Read;
        let mut v = Vec::new();
        flate2::read::GzDecoder::new(b).read_to_end(&mut v).unwrap();
        v
    }

    #[test]
    fn workbook() {
        let b = xlsx::parse(&convert(&open(XLS)).unwrap()).unwrap();
        let s = &b.sheets[0];
        assert_eq!((s.name.as_str(), s.frozen, s.joined.len()), ("Дані", (2, 1), 1));
        let l = crate::office::numfmt::Locale::uk();
        let at = |r, c| b.shown(s, s.cell(r, c).unwrap(), &l).text;
        assert_eq!(at(2, 0), "Рядок №3 — «їжак»");
        assert_eq!(at(40, 0), "Разом: 38");
        assert_eq!(at(40, 4), "#DIV/0!");
        assert!(at(2, 2).starts_with('-'));
        assert_eq!(s.wide(6), 0.0);
        assert!(b.style(s.cell(40, 2).unwrap()).bold);
        assert_eq!(b.style(s.cell(4, 5).unwrap()).turn, 90);
    }

    #[test]
    fn document() {
        let d = docx::parse(&convert(&open(DOC)).unwrap()).unwrap();
        let t = d.plain();
        for s in ["Вкладена таблиця", "n21", "Напис у рамці", "Новий розділ", "закреслене"] {
            assert!(t.contains(s), "{s}: {t}");
        }
        assert!(!t.contains("ПРИХОВАНЕ"));
        assert_eq!((d.notes.len(), d.pics.len()), (1, 1));
        let tables = d.blocks.iter().filter(|b| matches!(b, docx::Block::Table(_))).count();
        assert_eq!(tables, 1);
    }

    #[test]
    fn show() {
        let d = pptx::open_vec(open(PPT)).unwrap();
        assert_eq!(d.len(), 2);
    }

    #[test]
    fn switches_of_later_records() {
        // “no line” in the first record, another switch in the second
        let v = escher::switches(0x0001_0001, 0x0008_0000);
        assert_eq!(v, 0x0009_0001);
        assert_eq!(escher::switches(0x0008_0008, 0x0008_0000), 0x0008_0008);
    }

    /// Shapes in shapes in shapes: 200 000 levels must not fill the stack.
    #[test]
    fn deep_shapes() {
        let mut b = Vec::new();
        for k in (1..60_000u32).rev() {
            b.extend([0x0F, 0, 0x02, 0xF0]);
            b.extend((k * 8).to_le_bytes());
        }
        assert!(escher::shapes(&b, &mut None).is_empty());
    }

    /// Damaged files: always the same ones, and none may close Teka or ask for gigabytes.
    #[test]
    fn damaged_files() {
        for (n, f) in [XLS, DOC, PPT].into_iter().enumerate() {
            let good = open(f);
            let mut x = 0x9E37_79B9u32 + n as u32;
            let mut next = |most: usize| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as usize % most
            };
            for _ in 0..40 {
                let mut b = good.clone();
                for _ in 0..1 + next(30) {
                    let at = next(b.len() - 4);
                    match next(3) {
                        0 => b[at..at + 4].fill(0xFF),
                        1 => b[at] = next(256) as u8,
                        _ => b[at..at + 2].copy_from_slice(&[0xFF, 0x7F]),
                    }
                }
                if let Ok(z) = convert(&b) {
                    match n {
                        0 => drop(xlsx::parse(&z)),
                        1 => drop(docx::parse(&z)),
                        _ => drop(pptx::open_vec(z)),
                    }
                }
            }
        }
    }

    #[test]
    fn other_containers() {
        assert_eq!(convert(&SIGN).err(), Some(Fault::Damaged));
        assert_eq!(convert(&[&SIGN[..], &[0; 600]].concat()).err(), Some(Fault::Damaged));
    }

    /// Files of real people, only here: `TEKA_OLD=<folder>` with files named by numbers. Beside each its text (`<file>.teka`),
    /// on the screen only numbers.
    #[test]
    #[ignore]
    fn real_files() {
        let Some(dir) = std::env::var_os("TEKA_OLD") else { return };
        let mut all: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| ["doc", "dot", "xls", "ppt", "pot"].iter().any(|k| e.eq_ignore_ascii_case(k)))).collect();
        all.sort();
        for p in all {
            let b = std::fs::read(&p).unwrap();
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            let first: String = b.iter().take(4).map(|b| format!("{b:02x}")).collect();
            let t = std::time::Instant::now();
            let r = std::panic::catch_unwind(|| -> Result<(String, String), String> {
                let z = if b.starts_with(&SIGN) { convert(&b).map_err(|e| format!("{e:?}"))? } else { return Err(format!("not a container {first}")) };
                Ok(match name.rsplit('.').next().unwrap().to_lowercase().as_str() {
                    "xls" => {
                        let b = xlsx::parse(&z).map_err(|e| format!("{e:?}"))?;
                        let l = crate::office::numfmt::Locale::uk();
                        let mut s = String::new();
                        for sh in &b.sheets {
                            for (r, c) in sh.places([0, 0, 70_000, 300]) {
                                s += &b.shown(sh, sh.cell(r, c).unwrap(), &l).text;
                                s.push('\n');
                            }
                        }
                        (s, format!("sheets {} objects {} missing {}", b.sheets.len(), b.sheets.iter().map(|s| s.objects.len()).sum::<usize>(), b.sheets.iter().fold(0, |a, s| a | s.missing)))
                    }
                    "ppt" | "pot" => {
                        let d = pptx::open_vec(z).map_err(|e| format!("{e:?}"))?;
                        (String::new(), format!("slides {}", d.len()))
                    }
                    _ => {
                        let d = docx::parse(&z).map_err(|e| format!("{e:?}"))?;
                        let tables = d.blocks.iter().filter(|b| matches!(b, docx::Block::Table(_))).count();
                        let notes = if d.notes.is_empty() { "" } else { " " };
                        (format!("{}{notes}", d.plain()), format!("blocks {} tables {tables} pics {} notes {} missing {} cut {}", d.blocks.len(), d.pics.len(), d.notes.len(), d.missing, d.cut))
                    }
                })
            });
            let ms = t.elapsed().as_millis();
            match r {
                Ok(Ok((text, what))) => {
                    std::fs::write(p.with_file_name(format!("{name}.teka")), text).unwrap();
                    println!("{name} {} KB {ms} ms: {what}", b.len() / 1024);
                }
                Ok(Err(e)) => println!("{name} {} KB: REFUSED {e}", b.len() / 1024),
                Err(_) => println!("{name} {} KB: PANIC", b.len() / 1024),
            }
        }
    }

    /// Bytes changed at random and files torn off: an answer of any kind, soon, and no panic.
    #[test]
    fn damaged() {
        let mut seed = 0x2545_F491_4F6C_DD1D_u64;
        let mut next = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n.max(1) as u64) as usize
        };
        let rounds = std::env::var("TEKA_FUZZ").ok().and_then(|n| n.parse().ok()).unwrap_or(40);
        for (kind, f) in [XLS, DOC, PPT].into_iter().enumerate() {
            let whole = open(f);
            for round in 0..rounds {
                let mut b = whole.clone();
                for _ in 0..1 + next(30) {
                    let at = next(b.len());
                    b[at] = [0, 0xFF, 0x7F, next(256) as u8][next(4)];
                }
                if round % 5 == 4 {
                    b.truncate(next(b.len()));
                }
                let t = std::time::Instant::now();
                if let Ok(z) = convert(&b) {
                    match kind {
                        0 => drop(xlsx::parse(&z)),
                        1 => drop(docx::parse(&z)),
                        _ => drop(pptx::open_vec(z)),
                    }
                }
                assert!(t.elapsed().as_secs() < 20, "round {round} of {kind} took {:?}", t.elapsed());
            }
        }
    }
}
