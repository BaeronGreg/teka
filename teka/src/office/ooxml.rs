//! What Word and Excel files have in common: the ZIP package with its limits, a small tolerant XML reader and the
//! relations between the parts. The files come from strangers: nothing outside the package is ever opened, entities
//! are not expanded (only the five usual ones and numbers), and every size has a limit.

use std::borrow::Cow;
use std::collections::HashMap;
use std::io::{Cursor, Read};

/// Why a file is not shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The binary formats before 2007 (.doc, .xls, .ppt).
    OldFormat,
    /// The whole file is encrypted.
    Password,
    /// A package, but of another kind (a presentation, .xlsb, any other ZIP).
    NotThis,
    /// Not a package at all or a broken one.
    Damaged,
    /// The part that everything depends on is bigger than the limit.
    TooBig,
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Fault::OldFormat => "old binary format",
            Fault::Password => "protected with a password",
            Fault::NotThis => "another kind of document",
            Fault::Damaged => "damaged file",
            Fault::TooBig => "too big",
        })
    }
}

impl std::error::Error for Fault {}

/// One unpacked part.
pub const MAX_PART: usize = 200 << 20;
/// A part of XML that is kept as a tree of blocks (Word), or as a table of texts.
pub const MAX_XML: usize = 64 << 20;
/// Everything unpacked from one file.
pub const MAX_TOTAL: usize = 600 << 20;
/// Elements inside elements.
const MAX_DEPTH: u32 = 400;

/// The OLE container: old formats, and also the shell around an encrypted new one.
fn ole_kind(b: &[u8]) -> Fault {
    // the directory of the container is made of records of 128 bytes: a name in UTF-16, its length, the type
    let name: Vec<u8> = "EncryptedPackage".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let hit = b.chunks_exact(128).any(|r| r.starts_with(&name) && r[64] == 34 && r[65] == 0 && r[66] == 2);
    if hit {
        Fault::Password
    } else {
        Fault::OldFormat
    }
}

pub struct Package<'a> {
    zip: zip::ZipArchive<Cursor<&'a [u8]>>,
    names: HashMap<String, usize>,
    /// What may still be unpacked.
    left: usize,
}

impl<'a> Package<'a> {
    pub fn open(bytes: &'a [u8]) -> Result<Self, Fault> {
        if bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]) {
            return Err(ole_kind(bytes));
        }
        let zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| Fault::Damaged)?;
        // names in a package are compared without case; some programs write “\”
        let names = zip.file_names().map(clean).collect::<Vec<_>>();
        let mut map = HashMap::with_capacity(names.len());
        for (i, n) in names.into_iter().enumerate() {
            map.entry(n).or_insert(i);
        }
        Ok(Package { zip, names: map, left: MAX_TOTAL })
    }

    pub fn has(&self, name: &str) -> bool {
        self.names.contains_key(&clean(name))
    }

    /// A part; true — it was longer than `limit` and is cut there.
    pub fn read(&mut self, name: &str, limit: usize) -> Option<(Vec<u8>, bool)> {
        let i = *self.names.get(&clean(name))?;
        let limit = limit.min(self.left);
        // by the number in the list and not by the name: the list has the names as they are cleaned
        let name = self.zip.name_for_index(i)?.to_owned();
        let f = self.zip.by_name(&name).ok()?;
        // the size in the header may be a lie: it is only a hint for the first allocation
        let mut out = Vec::with_capacity((f.size().min(limit as u64) as usize).min(16 << 20));
        // a wrong checksum or a torn end: show what could be read
        let _ = f.take(limit as u64 + 1).read_to_end(&mut out);
        let cut = out.len() > limit;
        out.truncate(limit);
        self.left -= out.len();
        (!out.is_empty()).then_some((out, cut))
    }

    /// A part of XML as UTF-8.
    pub fn xml(&mut self, name: &str, limit: usize) -> Option<(Vec<u8>, bool)> {
        self.read(name, limit).map(|(b, cut)| (utf8(b), cut))
    }

    /// The relations of a part: id → where to.
    pub fn rels(&mut self, part: &str) -> HashMap<String, Rel> {
        let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
        let name = if dir.is_empty() { format!("_rels/{file}.rels") } else { format!("{dir}/_rels/{file}.rels") };
        let mut out = HashMap::new();
        let Some((b, _)) = self.xml(&name, 16 << 20) else { return out };
        let mut x = Xml::new(&b);
        while let Some(ev) = x.next() {
            let Ev::Open(t) = ev else { continue };
            if t.name != "Relationship" {
                continue;
            }
            let (Some(id), Some(target)) = (t.get("Id"), t.get("Target")) else { continue };
            let external = t.get("TargetMode").is_some_and(|m| m.eq_ignore_ascii_case("external"));
            let kind = t.get("Type").map(|k| k.rsplit('/').next().unwrap_or("").to_owned()).unwrap_or_default();
            let target = if external { target.into_owned() } else { resolve(dir, &target) };
            out.insert(id.into_owned(), Rel { kind, target, external });
        }
        out
    }

    /// The main part by the relations of the package, or where it usually lies.
    pub fn main_part(&mut self, usual: &str) -> String {
        let found = self.rels("").into_values().find(|r| !r.external && r.kind == "officeDocument");
        found.map(|r| r.target).filter(|t| self.has(t)).unwrap_or_else(|| usual.to_owned())
    }
}

fn clean(name: &str) -> String {
    name.replace('\\', "/").trim_start_matches('/').to_lowercase()
}

#[derive(Clone, Debug)]
pub struct Rel {
    /// The last word of the type: “image”, “hyperlink”, “worksheet”…
    pub kind: String,
    /// A path in the package, or an address when `external`.
    pub target: String,
    pub external: bool,
}

/// A target relative to the folder of its part.
fn resolve(dir: &str, target: &str) -> String {
    let target = target.replace('\\', "/");
    let mut parts: Vec<&str> = if target.starts_with('/') { Vec::new() } else { dir.split('/').filter(|p| !p.is_empty()).collect() };
    for p in target.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

/// XML may be written in UTF-16; everything after this works with UTF-8 only.
fn utf8(b: Vec<u8>) -> Vec<u8> {
    let wide = |be: bool| {
        let units = b[2..].chunks_exact(2).map(|c| if be { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) });
        char::decode_utf16(units).map(|c| c.unwrap_or('\u{FFFD}')).collect::<String>().into_bytes()
    };
    match b.get(..2) {
        Some([0xFF, 0xFE]) => wide(false),
        Some([0xFE, 0xFF]) => wide(true),
        _ => b,
    }
}

/// The vocabularies the readers tell apart. A prefix is only a habit: some programs write `ns0:p` for `w:p`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ns {
    /// Text of Word.
    W,
    /// Drawings: the common part, the place in the text, a picture.
    A,
    Wp,
    Pic,
    /// Old drawings.
    V,
    /// “AlternateContent”.
    Mc,
    /// Formulas.
    M,
    Other,
}

fn ns_of(uri: &str) -> Ns {
    if uri.contains("/wordprocessingml/") && uri.ends_with("/main") {
        Ns::W
    } else if uri.contains("/wordprocessingDrawing") && !uri.contains("microsoft") {
        Ns::Wp
    } else if uri.ends_with("/drawingml/2006/main") || uri.ends_with("/drawingml/main") {
        Ns::A
    } else if uri.contains("/drawingml/") && uri.ends_with("/picture") {
        Ns::Pic
    } else if uri == "urn:schemas-microsoft-com:vml" {
        Ns::V
    } else if uri.contains("/markup-compatibility/") {
        Ns::Mc
    } else if uri.contains("/officeDocument/") && uri.ends_with("/math") {
        Ns::M
    } else {
        Ns::Other
    }
}

/// For parts whose root lost its declarations (or lies in the cut-off part).
fn ns_usual(prefix: &[u8]) -> Ns {
    match prefix {
        b"w" => Ns::W,
        b"a" => Ns::A,
        b"wp" => Ns::Wp,
        b"pic" => Ns::Pic,
        b"v" => Ns::V,
        b"mc" => Ns::Mc,
        b"m" => Ns::M,
        _ => Ns::Other,
    }
}

pub enum Ev<'a> {
    Open(Tag<'a>),
    /// Also comes after an empty element, so there is one way to read both.
    Close,
    Text(Cow<'a, str>),
}

pub struct Tag<'a> {
    pub ns: Ns,
    /// Without the prefix.
    pub name: &'a str,
    attrs: &'a [u8],
}

impl<'a> Tag<'a> {
    /// An attribute by its name without the prefix.
    pub fn get(&self, name: &str) -> Option<Cow<'a, str>> {
        self.raw(name).map(text_of)
    }

    /// The same without entities and copies: for numbers and references.
    pub fn raw(&self, name: &str) -> Option<&'a [u8]> {
        let mut at = Attrs { b: self.attrs };
        at.find(|(n, _)| local(n) == name.as_bytes()).map(|(_, v)| v)
    }

    pub fn num(&self, name: &str) -> Option<f64> {
        std::str::from_utf8(self.raw(name)?).ok()?.trim().parse::<f64>().ok().filter(|v| v.is_finite())
    }

    /// Several attributes in one pass (cells of a sheet: a million of them).
    pub fn attrs(&self) -> Attrs<'a> {
        Attrs { b: self.attrs }
    }

    /// On/off attributes: present means “on” unless it says otherwise.
    pub fn flag(&self, name: &str) -> Option<bool> {
        self.raw(name).map(|v| !matches!(v, b"0" | b"false" | b"off" | b"none"))
    }
}

/// Attributes as they are written: the name with its prefix and the raw value.
pub struct Attrs<'a> {
    b: &'a [u8],
}

impl<'a> Iterator for Attrs<'a> {
    type Item = (&'a [u8], &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        let start = self.b.iter().position(|c| !c.is_ascii_whitespace() && *c != b'/')?;
        let b = &self.b[start..];
        let eq = b.iter().position(|c| *c == b'=')?;
        let name = b[..eq].trim_ascii();
        let rest = b[eq + 1..].trim_ascii_start();
        let quote = *rest.first()?;
        if quote != b'"' && quote != b'\'' {
            return None;
        }
        let rest = &rest[1..];
        let end = rest.iter().position(|c| *c == quote)?;
        self.b = &rest[end + 1..];
        Some((name, &rest[..end]))
    }
}

pub fn local(name: &[u8]) -> &[u8] {
    match name.iter().position(|c| *c == b':') {
        Some(i) => &name[i + 1..],
        None => name,
    }
}

/// A pull reader. It never fails: what is not XML is skipped, a torn end simply ends.
pub struct Xml<'a> {
    src: &'a [u8],
    at: usize,
    depth: u32,
    /// An empty element was opened: its end comes next.
    shut: bool,
    prefixes: Vec<(&'a [u8], Ns)>,
    /// Nested deeper than anybody writes: reading stopped.
    pub too_deep: bool,
}

impl<'a> Xml<'a> {
    pub fn new(src: &'a [u8]) -> Self {
        Xml { src, at: 0, depth: 0, shut: false, prefixes: Vec::new(), too_deep: false }
    }

    pub fn depth(&self) -> u32 {
        self.depth
    }

    pub fn next(&mut self) -> Option<Ev<'a>> {
        if self.shut {
            self.shut = false;
            self.depth -= 1;
            return Some(Ev::Close);
        }
        loop {
            let rest = self.src.get(self.at..).filter(|r| !r.is_empty())?;
            if rest[0] != b'<' {
                let end = find(rest, b'<').unwrap_or(rest.len());
                self.at += end;
                return Some(Ev::Text(text_of(&rest[..end])));
            }
            match rest.get(1) {
                Some(b'/') => {
                    let end = find(rest, b'>')?;
                    self.at += end + 1;
                    if self.depth > 0 {
                        self.depth -= 1;
                        return Some(Ev::Close);
                    }
                }
                Some(b'?') => self.at += seek(rest, b"?>")? + 2,
                Some(b'!') if rest.starts_with(b"<!--") => self.at += 4 + seek(&rest[4..], b"-->")? + 3,
                Some(b'!') if rest.starts_with(b"<![CDATA[") => {
                    let body = &rest[9..];
                    let end = seek(body, b"]]>").unwrap_or(body.len());
                    self.at += (9 + end + 3).min(rest.len());
                    return Some(Ev::Text(String::from_utf8_lossy(&body[..end])));
                }
                // a DOCTYPE: skipped with everything it declares
                Some(b'!') => self.at += doctype(rest)?,
                _ => {
                    let end = tag_end(rest)?;
                    self.at += end + 1;
                    let mut inner = &rest[1..end];
                    if let Some(i) = inner.strip_suffix(b"/") {
                        inner = i;
                        self.shut = true;
                    }
                    if self.depth >= MAX_DEPTH {
                        self.too_deep = true;
                        self.at = self.src.len();
                        self.shut = false;
                        return None;
                    }
                    self.depth += 1;
                    let n = inner.iter().position(u8::is_ascii_whitespace).unwrap_or(inner.len());
                    let (full, attrs) = inner.split_at(n);
                    if attrs.len() > 10 && seek(attrs, b"xmlns").is_some() {
                        self.declare(attrs);
                    }
                    let (prefix, name) = match full.iter().position(|c| *c == b':') {
                        Some(i) => (&full[..i], &full[i + 1..]),
                        None => (&b""[..], full),
                    };
                    let ns = self.prefixes.iter().rev().find(|p| p.0 == prefix).map_or_else(|| ns_usual(prefix), |p| p.1);
                    return Some(Ev::Open(Tag { ns, name: std::str::from_utf8(name).unwrap_or(""), attrs }));
                }
            }
        }
    }

    /// The next event inside the element whose `depth()` was `d`; None — it has ended.
    pub fn inside(&mut self, d: u32) -> Option<Ev<'a>> {
        if self.depth < d {
            return None;
        }
        let ev = self.next()?;
        (self.depth >= d).then_some(ev)
    }

    /// Past the end of the element just opened.
    pub fn skip(&mut self) {
        let d = self.depth;
        while self.inside(d).is_some() {}
    }

    /// All the text of the element just opened.
    pub fn text(&mut self) -> String {
        let d = self.depth;
        let mut s = String::new();
        while let Some(ev) = self.inside(d) {
            if let Ev::Text(t) = ev {
                s.push_str(&t);
            }
        }
        s
    }

    /// Where the reader stands and a jump past the next `mark` (the end of an element nobody wants to read).
    pub fn jump_past(&mut self, mark: &[u8]) -> bool {
        match self.src.get(self.at..).and_then(|r| seek(r, mark)) {
            Some(i) => {
                self.at += i + mark.len();
                self.depth = self.depth.saturating_sub(1);
                self.shut = false;
                true
            }
            None => {
                self.at = self.src.len();
                false
            }
        }
    }

    fn declare(&mut self, attrs: &'a [u8]) {
        for (n, v) in (Attrs { b: attrs }) {
            let prefix = match n.strip_prefix(b"xmlns") {
                Some(b"") => &b""[..],
                Some(p) if p[0] == b':' => &p[1..],
                _ => continue,
            };
            let ns = std::str::from_utf8(v).map_or(Ns::Other, ns_of);
            // the prefixes of a document do not change their meaning: scopes are not kept
            if let Some(p) = self.prefixes.iter_mut().find(|p| p.0 == prefix) {
                p.1 = ns;
            } else if self.prefixes.len() < 200 {
                self.prefixes.push((prefix, ns));
            }
        }
    }
}

fn find(b: &[u8], c: u8) -> Option<usize> {
    b.iter().position(|x| *x == c)
}

fn seek(b: &[u8], what: &[u8]) -> Option<usize> {
    let first = *what.first()?;
    let mut at = 0;
    while let Some(i) = b.get(at..).and_then(|r| find(r, first)) {
        at += i;
        if b[at..].starts_with(what) {
            return Some(at);
        }
        at += 1;
    }
    None
}

/// The “>” of a tag: inside quotes it is a usual letter.
fn tag_end(b: &[u8]) -> Option<usize> {
    let mut quote = 0u8;
    for (i, c) in b.iter().enumerate() {
        match *c {
            c if quote != 0 => {
                if c == quote {
                    quote = 0;
                }
            }
            b'"' | b'\'' => quote = *c,
            b'>' => return Some(i),
            _ => {}
        }
    }
    None
}

fn doctype(b: &[u8]) -> Option<usize> {
    let mut deep = 0;
    for (i, c) in b.iter().enumerate() {
        match c {
            b'[' => deep += 1,
            b']' => deep -= 1,
            b'>' if deep <= 0 => return Some(i + 1),
            _ => {}
        }
    }
    None
}

/// Text with its entities. Unknown ones stay as written.
pub fn text_of(b: &[u8]) -> Cow<'_, str> {
    if !b.contains(&b'&') {
        return String::from_utf8_lossy(b);
    }
    let s = String::from_utf8_lossy(b);
    let mut out = String::with_capacity(s.len());
    let mut rest = &s[..];
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        // only the next few letters: a long text full of “&” must not be searched to its end every time
        let known = rest.bytes().take(11).position(|c| c == b';').and_then(|e| entity(&rest[1..e]).map(|c| (e, c)));
        match known {
            Some((e, c)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

fn entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        _ => {
            let n = name.strip_prefix('#')?;
            let code = match n.strip_prefix(['x', 'X']) {
                Some(h) => u32::from_str_radix(h, 16).ok()?,
                None => n.parse().ok()?,
            };
            char::from_u32(code).filter(|c| *c != '\0')?
        }
    })
}

/// “RRGGBB” or “AARRGGBB”; None — automatic.
pub fn rgb(s: &[u8]) -> Option<[u8; 3]> {
    let s = std::str::from_utf8(s).ok()?.trim().trim_start_matches('#');
    if !s.is_ascii() || (s.len() != 6 && s.len() != 8) {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::Write;

    /// A package in memory.
    pub fn pack(parts: &[(&str, &[u8])]) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, body) in parts {
            z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(body).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    fn flat(src: &str) -> String {
        let mut x = Xml::new(src.as_bytes());
        let mut out = String::new();
        while let Some(ev) = x.next() {
            match ev {
                Ev::Open(t) => out += &format!("<{}", t.name),
                Ev::Close => out.push('>'),
                Ev::Text(t) => out += &t,
            }
        }
        out
    }

    #[test]
    fn reads_xml() {
        assert_eq!(flat("<?xml version='1.0'?><!DOCTYPE a [<!ENTITY x \"y>\">]><a><!-- <b> --><b x='>'/>т&amp;&#1108;&#x457;&foo;</a>"), "<a<b>т&єї&foo;>");
        assert_eq!(flat("<a><![CDATA[<b>&amp;]]></a>"), "<a<b>&amp;>");
        // torn and wrong
        for s in ["<a><b", "<", "</a></a>", "<a b=\"", "&", "<a>&#xFFFFFFFF;&#0;", "<![CDATA[", "<!--", "<a b=c d/>", "<>", "</"] {
            flat(s);
        }
    }

    #[test]
    fn attributes_and_prefixes() {
        let src = "<ns0:p xmlns:ns0='http://schemas.openxmlformats.org/wordprocessingml/2006/main' ns0:val = \"a&quot;б\" z='1'><w:x/></ns0:p>";
        let mut x = Xml::new(src.as_bytes());
        let Some(Ev::Open(t)) = x.next() else { panic!() };
        assert_eq!((t.ns, t.name), (Ns::W, "p"));
        assert_eq!(t.get("val").unwrap(), "a\"б");
        assert_eq!(t.num("z"), Some(1.0));
        let Some(Ev::Open(t)) = x.next() else { panic!() };
        assert_eq!(t.ns, Ns::W);
    }

    #[test]
    fn skipping() {
        let mut x = Xml::new(b"<r><a><b/><b>1</b></a><c>2</c></r><z/>");
        x.next();
        let d = x.depth();
        let mut seen = Vec::new();
        while let Some(ev) = x.inside(d) {
            if let Ev::Open(t) = ev {
                seen.push(t.name);
                if t.name == "a" {
                    x.skip();
                }
            }
        }
        assert_eq!(seen, ["a", "c"]);
        assert!(matches!(x.next(), Some(Ev::Open(t)) if t.name == "z"));
    }

    #[test]
    fn deep_nesting_stops() {
        let s = "<a>".repeat(1_000_000);
        let mut x = Xml::new(s.as_bytes());
        while x.next().is_some() {}
        assert!(x.too_deep);
    }

    #[test]
    fn targets() {
        assert_eq!(resolve("word", "media/a.png"), "word/media/a.png");
        assert_eq!(resolve("xl/worksheets", "../media/a.png"), "xl/media/a.png");
        assert_eq!(resolve("word", "/word/x.xml"), "word/x.xml");
        assert_eq!(resolve("", "../../../x"), "x");
    }

    #[test]
    fn containers() {
        assert_eq!(Package::open(b"").err(), Some(Fault::Damaged));
        assert_eq!(Package::open(b"PK\x03\x04junk").err(), Some(Fault::Damaged));
        let mut ole = vec![0u8; 2048];
        ole[..8].copy_from_slice(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]);
        assert_eq!(Package::open(&ole).err(), Some(Fault::OldFormat));
        let name: Vec<u8> = "EncryptedPackage".encode_utf16().flat_map(u16::to_le_bytes).collect();
        ole[1024..1024 + 32].copy_from_slice(&name);
        ole[1024 + 64] = 34;
        ole[1024 + 66] = 2;
        assert_eq!(Package::open(&ole).err(), Some(Fault::Password));
    }

    #[test]
    fn big_parts_are_cut() {
        let z = pack(&[("A\\b.XML", &vec![b' '; 5 << 20])]);
        assert!(z.len() < 100_000);
        let mut p = Package::open(&z).unwrap();
        let (b, cut) = p.read("a/B.xml", 1 << 20).unwrap();
        assert!(cut && b.len() == 1 << 20);
        p.left = 10;
        assert_eq!(p.read("a/b.xml", 1 << 20).unwrap().0.len(), 10);
        assert!(p.read("a/b.xml", 1 << 20).is_none());
    }

    #[test]
    fn wide_letters() {
        let mut b = vec![0xFF, 0xFE];
        b.extend("<a>ї</a>".encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(utf8(b), "<a>ї</a>".as_bytes());
    }
}
