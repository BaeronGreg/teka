//! A part of the package as a tree. Slides point back and forth between shapes, layouts and styles, so a tree is
//! simpler than a stream here; the parts are small (the limit is `MAX_NODES`).

use crate::office::ooxml::{local, Ev, Xml};

const MAX_NODES: usize = 1_500_000;

#[derive(Debug, Default)]
pub struct Node {
    pub name: Box<str>,
    /// Attributes with a prefix (`r:embed`, whatever the prefix is called) are kept as “r:embed”.
    attrs: Vec<(Box<str>, Box<str>)>,
    pub kids: Vec<Node>,
    pub text: String,
}

impl Node {
    pub fn parse(src: &[u8]) -> Option<Node> {
        let mut x = Xml::new(src);
        let mut stack: Vec<Node> = Vec::new();
        let mut count = 0;
        while let Some(ev) = x.next() {
            match ev {
                Ev::Open(t) => {
                    count += 1;
                    if count > MAX_NODES {
                        break;
                    }
                    let mut attrs = Vec::new();
                    for (n, v) in t.attrs() {
                        if n.starts_with(b"xmlns") {
                            continue;
                        }
                        let l = local(n);
                        let l_str = String::from_utf8_lossy(l);
                        let key = if l.len() < n.len() { format!("r:{l_str}") } else { l_str.into_owned() };
                        attrs.push((key.into_boxed_str(), crate::office::ooxml::text_of(v).into_owned().into_boxed_str()));
                    }
                    stack.push(Node { name: t.name.into(), attrs, kids: Vec::new(), text: String::new() });
                }
                Ev::Text(t) => {
                    // text matters only in a few leaves; the spaces between the elements do not
                    if let Some(n) = stack.last_mut() {
                        if n.kids.is_empty() {
                            n.text.push_str(&t);
                        }
                    }
                }
                Ev::Close => {
                    let Some(n) = stack.pop() else { continue };
                    match stack.last_mut() {
                        Some(p) => p.put(n),
                        None => return Some(n),
                    }
                }
            }
        }
        // a torn file: what was read so far
        while stack.len() > 1 {
            let n = stack.pop()?;
            stack.last_mut()?.put(n);
        }
        stack.pop()
    }

    /// The element that has just been opened, with everything in it.
    pub fn after(t: &crate::office::ooxml::Tag, x: &mut Xml) -> Node {
        let new = |t: &crate::office::ooxml::Tag| {
            let mut attrs = Vec::new();
            for (n, v) in t.attrs().filter(|a| !a.0.starts_with(b"xmlns")) {
                let l = String::from_utf8_lossy(local(n)).into_owned();
                let key = if l.len() < n.len() { format!("r:{l}") } else { l };
                attrs.push((key.into_boxed_str(), crate::office::ooxml::text_of(v).into_owned().into_boxed_str()));
            }
            Node { name: t.name.into(), attrs, kids: Vec::new(), text: String::new() }
        };
        let mut stack = vec![new(t)];
        let mut count = 0;
        let d = x.depth();
        while let Some(ev) = x.inside(d) {
            match ev {
                Ev::Open(t) if count < 200_000 => {
                    count += 1;
                    stack.push(new(&t));
                }
                Ev::Open(_) => x.skip(),
                Ev::Text(t) => {
                    if let Some(n) = stack.last_mut() {
                        n.text.push_str(&t);
                    }
                }
                Ev::Close => {
                    if stack.len() > 1 {
                        if let (Some(n), Some(p)) = (stack.pop(), stack.last_mut()) {
                            p.put(n);
                        }
                    }
                }
            }
        }
        while stack.len() > 1 {
            if let (Some(n), Some(p)) = (stack.pop(), stack.last_mut()) {
                p.put(n);
            }
        }
        stack.pop().unwrap_or_default()
    }

    /// A new element with one child.
    pub fn around(name: &str, kid: Node) -> Node {
        Node { name: name.into(), kids: vec![kid], ..Node::default() }
    }

    /// The child of this name; made if there is none.
    pub fn kid_mut(&mut self, name: &str) -> &mut Node {
        let i = self.kids.iter().position(|k| &*k.name == name).unwrap_or_else(|| {
            self.kids.insert(0, Node { name: name.into(), ..Node::default() });
            0
        });
        &mut self.kids[i]
    }

    /// Change an attribute (without a prefix).
    pub fn set(&mut self, name: &str, value: String) {
        match self.attrs.iter_mut().find(|a| &*a.0 == name) {
            Some(a) => a.1 = value.into_boxed_str(),
            None => self.attrs.push((name.into(), value.into_boxed_str())),
        }
    }

    fn put(&mut self, n: Node) {
        if &*n.name != "AlternateContent" {
            self.kids.push(n);
            return;
        }
        // “Fallback” is what programs without the extension show (a picture of a formula, of a 3D model, of ink)
        let mut choice: Option<Node> = None;
        for mut k in n.kids {
            if &*k.name == "Fallback" && !k.kids.is_empty() {
                // instead of a map or a waterfall there is only a sentence in the language of the Office that saved the file
                let new_chart = choice.as_ref().and_then(|c| c.find("graphicData")).and_then(|g| g.get("uri")).is_some_and(|u| u.ends_with("chartex"));
                if new_chart {
                    k.kids.iter_mut().for_each(|k| k.set("newchart", "1".into()));
                }
                self.kids.extend(k.kids);
                return;
            }
            if &*k.name == "Choice" && choice.is_none() {
                choice = Some(k);
            }
        }
        if let Some(c) = choice {
            self.kids.extend(c.kids);
        }
    }

    pub fn is(&self, name: &str) -> bool {
        &*self.name == name
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|a| &*a.0 == name).map(|a| &*a.1)
    }

    pub fn num(&self, name: &str) -> Option<f64> {
        parse_num(self.get(name)?)
    }

    /// Percent values: 50000 or, in the strict variant of the format, “50%”.
    pub fn pct(&self, name: &str) -> Option<f64> {
        pct(self.get(name)?)
    }

    pub fn flag(&self, name: &str) -> Option<bool> {
        self.get(name).map(|v| !matches!(v, "0" | "false" | "off" | "none"))
    }

    pub fn kid(&self, name: &str) -> Option<&Node> {
        self.kids.iter().find(|k| &*k.name == name)
    }

    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
        self.kids.iter().filter(move |k| &*k.name == name)
    }

    pub fn path(&self, names: &[&str]) -> Option<&Node> {
        names.iter().try_fold(self, |n, name| n.kid(name))
    }

    /// `val` of a child: the usual way of charts.
    pub fn val(&self, name: &str) -> Option<&str> {
        self.kid(name)?.get("val")
    }

    /// The first element of this name at any depth.
    pub fn find(&self, name: &str) -> Option<&Node> {
        self.kids.iter().find_map(|k| if &*k.name == name { Some(k) } else { k.find(name) })
    }
}

pub fn parse_num(s: &str) -> Option<f64> {
    let s = s.trim();
    // lengths of the strict variant: “12pt”, “2.5in”
    let v = match s.parse::<f64>() {
        Ok(v) => v,
        Err(_) => {
            let cut = s.len().checked_sub(2)?;
            let v = s.get(..cut)?.parse::<f64>().ok()?;
            match s.get(cut..)? {
                "pt" => v * 12700.0,
                "in" => v * 914400.0,
                "cm" => v * 360000.0,
                "mm" => v * 36000.0,
                "pc" | "pi" => v * 152400.0,
                _ => return None,
            }
        }
    };
    v.is_finite().then(|| v.clamp(-1e12, 1e12))
}

/// 1.0 = 100 %.
pub fn pct(s: &str) -> Option<f64> {
    let v = match s.trim().strip_suffix('%') {
        Some(p) => p.parse::<f64>().ok()? / 100.0,
        None => s.trim().parse::<f64>().ok()? / 100_000.0,
    };
    v.is_finite().then(|| v.clamp(-1e6, 1e6))
}
