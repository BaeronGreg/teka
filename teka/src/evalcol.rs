//! Custom columns with expressions (0.28): a small language of expressions over the properties of a file — `розмір /
//! 1024`, `regex(назва, "\d+")`, `якщо(тека, "📁", розширення)`. The columns are defined in “Settings → File list →
//! Custom columns” (`NavPrefs::custom_cols`) and get into a tab's format as `SortKey::Custom(id)` — the `id` is
//! stable, not a number in the list.

use std::sync::RwLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::model::{ColVal, Entry};

#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(default)]
pub struct CustomCol {
    /// A stable number (stored in the tab formats).
    pub id: u16,
    pub name: String,
    pub expr: String,
    /// Align right (numbers).
    pub right: bool,
}

/// Value of an expression.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Null,
    Num(f64),
    Str(String),
    Bool(bool),
    /// Time: seconds since 1970-01-01 (UTC).
    Date(f64),
}

impl Val {
    fn num(&self) -> Option<f64> {
        match self {
            Val::Num(n) | Val::Date(n) => Some(*n),
            Val::Bool(b) => Some(*b as u8 as f64),
            Val::Str(s) => s.trim().replace(',', ".").parse().ok(),
            Val::Null => None,
        }
    }
    pub fn truthy(&self) -> bool {
        match self {
            Val::Null => false,
            Val::Num(n) | Val::Date(n) => *n != 0.0,
            Val::Str(s) => !s.is_empty(),
            Val::Bool(b) => *b,
        }
    }
    pub fn text(&self) -> String {
        match self {
            Val::Null => String::new(),
            Val::Num(n) => fmt_num(*n),
            Val::Str(s) => s.clone(),
            Val::Bool(b) => (if *b { k!("так") } else { k!("ні") }).t().into(),
            Val::Date(s) => crate::model::fmt_time(to_time(*s)),
        }
    }
}

fn fmt_num(n: f64) -> String {
    if !n.is_finite() {
        return String::new();
    }
    if n.fract() == 0.0 && n.abs() < 1e15 {
        return format!("{}", n as i64);
    }
    let s = format!("{n:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    s.replace('.', ",")
}

fn to_time(s: f64) -> Option<SystemTime> {
    if s >= 0.0 {
        UNIX_EPOCH.checked_add(Duration::try_from_secs_f64(s).ok()?)
    } else {
        UNIX_EPOCH.checked_sub(Duration::try_from_secs_f64(-s).ok()?)
    }
}

fn from_time(t: Option<SystemTime>) -> Val {
    match t {
        Some(t) => match t.duration_since(UNIX_EPOCH) {
            Ok(d) => Val::Date(d.as_secs_f64()),
            Err(e) => Val::Date(-e.duration().as_secs_f64()),
        },
        None => Val::Null,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Var {
    Name,
    Stem,
    Ext,
    Size,
    Modified,
    Created,
    Accessed,
    IsDir,
    Path,
    Parent,
    Type,
    Label,
    Status,
    Attrs,
    Depth,
    Now,
}

const VARS: &[(&str, &str, Var)] = &[
    ("назва", "name", Var::Name),
    ("основа", "stem", Var::Stem),
    ("розширення", "ext", Var::Ext),
    ("розмір", "size", Var::Size),
    ("змінено", "modified", Var::Modified),
    ("створено", "created", Var::Created),
    ("відкрито", "accessed", Var::Accessed),
    ("тека", "isdir", Var::IsDir),
    ("шлях", "path", Var::Path),
    ("батько", "parent", Var::Parent),
    ("тип", "type", Var::Type),
    ("мітка", "label", Var::Label),
    ("стан", "status", Var::Status),
    ("атрибути", "attrs", Var::Attrs),
    ("глибина", "depth", Var::Depth),
    ("зараз", "now", Var::Now),
];

/// Functions: (Ukrainian name, English name, min. arguments, max.).
const FUNCS: &[(&str, &str, usize, usize)] = &[
    ("якщо", "if", 3, 3),
    ("великі", "upper", 1, 1),
    ("малі", "lower", 1, 1),
    ("довжина", "len", 1, 1),
    ("ліворуч", "left", 2, 2),
    ("праворуч", "right", 2, 2),
    ("частина", "mid", 2, 3),
    ("обрізати", "trim", 1, 1),
    ("містить", "contains", 2, 2),
    ("починається", "starts", 2, 2),
    ("закінчується", "ends", 2, 2),
    ("заміна", "replace", 3, 3),
    ("regex", "regex", 2, 3),
    ("збіг", "matches", 2, 2),
    ("regex_заміна", "regex_replace", 3, 3),
    ("округлити", "round", 1, 2),
    ("вниз", "floor", 1, 1),
    ("вгору", "ceil", 1, 1),
    ("модуль", "abs", 1, 1),
    ("мін", "min", 2, 2),
    ("макс", "max", 2, 2),
    ("розмір_текст", "fmt_size", 1, 1),
    ("рік", "year", 1, 1),
    ("місяць", "month", 1, 1),
    ("день", "day", 1, 1),
    ("година", "hour", 1, 1),
    ("день_тижня", "weekday", 1, 1),
    ("днів", "days", 1, 1),
    ("дата", "date", 1, 1),
    ("текст", "str", 1, 1),
    ("число", "num", 1, 1),
    ("порожнє", "empty", 1, 1),
    ("перше", "coalesce", 2, 2),
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

#[derive(Debug)]
enum Expr {
    Lit(Val),
    Var(Var),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    Bin(Op, Box<Expr>, Box<Expr>),
    /// Number in FUNCS, the arguments, a regex compiled beforehand (if the pattern is a constant string).
    Call(usize, Vec<Expr>, Option<regex::Regex>),
}

// ---------- lexer ----------

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Id(String),
    Op(&'static str),
    LParen,
    RParen,
    Comma,
}

fn lex(s: &str) -> Result<Vec<Tok>, String> {
    let c: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut v = Vec::new();
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
        } else if ch.is_ascii_digit() || (ch == '.' && c.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let st = i;
            while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.') {
                i += 1;
            }
            let t: String = c[st..i].iter().collect();
            v.push(Tok::Num(t.parse().map_err(|_| crate::tr!("Неправильне число «{t}»", t))?));
        } else if ch == '"' || ch == '\'' || ch == '«' {
            let close = if ch == '«' { '»' } else { ch };
            i += 1;
            let mut t = String::new();
            loop {
                match c.get(i) {
                    None => return Err(crate::i18n::t("Рядок не закрито лапками").into()),
                    Some('\\') if c.get(i + 1) == Some(&close) => {
                        t.push(close);
                        i += 2;
                    }
                    Some(x) if *x == close => {
                        i += 1;
                        break;
                    }
                    Some(x) => {
                        t.push(*x);
                        i += 1;
                    }
                }
            }
            v.push(Tok::Str(t));
        } else if ch.is_alphabetic() || ch == '_' {
            let st = i;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            v.push(Tok::Id(c[st..i].iter().collect()));
        } else {
            let two: String = c[i..(i + 2).min(c.len())].iter().collect();
            let op2 = ["==", "!=", "<=", ">=", "&&", "||", "<>"].into_iter().find(|o| *o == two);
            if let Some(o) = op2 {
                v.push(Tok::Op(if o == "<>" { "!=" } else { o }));
                i += 2;
                continue;
            }
            i += 1;
            v.push(match ch {
                '(' => Tok::LParen,
                ')' => Tok::RParen,
                ',' | ';' => Tok::Comma,
                '+' => Tok::Op("+"),
                '-' => Tok::Op("-"),
                '*' => Tok::Op("*"),
                '/' => Tok::Op("/"),
                '%' => Tok::Op("%"),
                '<' => Tok::Op("<"),
                '>' => Tok::Op(">"),
                '=' => Tok::Op("=="),
                '!' => Tok::Op("!"),
                _ => return Err(crate::tr!("Незрозумілий символ «{ch}»", ch)),
            });
        }
    }
    Ok(v)
}

// ---------- parser ----------

/// Signs of an expression, and how deep one may stand in another: it is counted by functions that call themselves.
const MAX_TOKENS: usize = 1500;
const MAX_DEEP: usize = 60;

struct P {
    deep: usize,
    t: Vec<Tok>,
    i: usize,
}

impl P {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }
    fn next(&mut self) -> Option<Tok> {
        let t = self.t.get(self.i).cloned();
        self.i += 1;
        t
    }
    fn bin_op(&self) -> Option<(Op, u8)> {
        let op = match self.peek()? {
            Tok::Op(o) => *o,
            Tok::Id(w) => match w.to_lowercase().as_str() {
                "і" | "та" | "and" => "&&",
                "або" | "or" => "||",
                _ => return None,
            },
            _ => return None,
        };
        Some(match op {
            "||" => (Op::Or, 1),
            "&&" => (Op::And, 2),
            "==" => (Op::Eq, 3),
            "!=" => (Op::Ne, 3),
            "<" => (Op::Lt, 3),
            "<=" => (Op::Le, 3),
            ">" => (Op::Gt, 3),
            ">=" => (Op::Ge, 3),
            "+" => (Op::Add, 4),
            "-" => (Op::Sub, 4),
            "*" => (Op::Mul, 5),
            "/" => (Op::Div, 5),
            "%" => (Op::Mod, 5),
            _ => return None,
        })
    }
    fn expr(&mut self, min: u8) -> Result<Expr, String> {
        let mut l = self.unary()?;
        while let Some((op, p)) = self.bin_op() {
            if p < min {
                break;
            }
            self.i += 1;
            let r = self.expr(p + 1)?;
            l = Expr::Bin(op, Box::new(l), Box::new(r));
        }
        Ok(l)
    }
    fn unary(&mut self) -> Result<Expr, String> {
        self.deep += 1;
        if self.deep > MAX_DEEP {
            return Err(crate::i18n::t("Вираз задовгий або має забагато вкладених частин").into());
        }
        let r = self.unary_in();
        self.deep -= 1;
        r
    }
    fn unary_in(&mut self) -> Result<Expr, String> {
        match self.peek() {
            Some(Tok::Op("-")) => {
                self.i += 1;
                Ok(Expr::Neg(Box::new(self.unary()?)))
            }
            Some(Tok::Op("!")) => {
                self.i += 1;
                Ok(Expr::Not(Box::new(self.unary()?)))
            }
            Some(Tok::Id(w)) if matches!(w.to_lowercase().as_str(), "не" | "not") => {
                self.i += 1;
                Ok(Expr::Not(Box::new(self.unary()?)))
            }
            _ => self.atom(),
        }
    }
    fn atom(&mut self) -> Result<Expr, String> {
        match self.next() {
            Some(Tok::Num(n)) => Ok(Expr::Lit(Val::Num(n))),
            Some(Tok::Str(s)) => Ok(Expr::Lit(Val::Str(s))),
            Some(Tok::LParen) => {
                let e = self.expr(0)?;
                match self.next() {
                    Some(Tok::RParen) => Ok(e),
                    _ => Err(crate::i18n::t("Бракує «)»").into()),
                }
            }
            Some(Tok::Id(w)) => {
                let lw = w.to_lowercase();
                if self.peek() == Some(&Tok::LParen) {
                    self.i += 1;
                    let fi = FUNCS.iter().position(|f| f.0 == lw || f.1 == lw).ok_or_else(|| crate::tr!("Невідома функція «{w}»", w))?;
                    let mut args = Vec::new();
                    if self.peek() == Some(&Tok::RParen) {
                        self.i += 1;
                    } else {
                        loop {
                            args.push(self.expr(0)?);
                            match self.next() {
                                Some(Tok::Comma) => continue,
                                Some(Tok::RParen) => break,
                                _ => return Err(crate::tr!("Бракує «)» після аргументів «{w}»", w)),
                            }
                        }
                    }
                    let (_, en, lo, hi) = FUNCS[fi];
                    if args.len() < lo || args.len() > hi {
                        let n = if lo == hi { lo.to_string() } else { format!("{lo}–{hi}") };
                        return Err(crate::tr!("«{w}» потребує аргументів: {n}", w, n));
                    }
                    let re = match (en, args.get(1)) {
                        ("regex" | "matches" | "regex_replace", Some(Expr::Lit(Val::Str(p)))) => {
                            Some(regex::Regex::new(p).map_err(|_| crate::tr!("Помилка в регулярному виразі ({what})", p))?)
                        }
                        _ => None,
                    };
                    return Ok(Expr::Call(fi, args, re));
                }
                match lw.as_str() {
                    "так" | "true" => return Ok(Expr::Lit(Val::Bool(true))),
                    "ні" | "false" => return Ok(Expr::Lit(Val::Bool(false))),
                    _ => {}
                }
                VARS.iter().find(|v| v.0 == lw || v.1 == lw).map(|v| Expr::Var(v.2)).ok_or_else(|| crate::tr!("Невідоме слово «{w}»", w))
            }
            Some(t) => Err(crate::tr!("Неочікуване «{}»", tok_text(&t))),
            None => Err(crate::i18n::t("Вираз обірвано").into()),
        }
    }
}

fn tok_text(t: &Tok) -> String {
    match t {
        Tok::Num(n) => fmt_num(*n),
        Tok::Str(s) => format!("\"{s}\""),
        Tok::Id(s) => s.clone(),
        Tok::Op(o) => o.to_string(),
        Tok::LParen => "(".into(),
        Tok::RParen => ")".into(),
        Tok::Comma => ",".into(),
    }
}

/// A compiled expression.
#[derive(Debug)]
pub struct Compiled(Expr);

pub fn compile(src: &str) -> Result<Compiled, String> {
    let t = lex(src)?;
    if t.is_empty() {
        return Err(crate::i18n::t("Порожній вираз").into());
    }
    if t.len() > MAX_TOKENS {
        return Err(crate::i18n::t("Вираз задовгий або має забагато вкладених частин").into());
    }
    let mut p = P { deep: 0, t, i: 0 };
    let e = p.expr(0)?;
    if let Some(t) = p.peek() {
        return Err(crate::tr!("Зайве «{}»", tok_text(t)));
    }
    Ok(Compiled(e))
}

// ---------- evaluation ----------

impl Compiled {
    pub fn eval(&self, e: &Entry) -> Val {
        ev(&self.0, e)
    }
    /// Without an item (the file variables are empty) — for scripts without a selected file.
    pub fn eval_blank(&self) -> Val {
        ev(&self.0, &blank())
    }
}

fn blank() -> Entry {
    Entry::blank()
}

fn var(v: Var, e: &Entry) -> Val {
    let s = |x: &str| Val::Str(x.to_string());
    match v {
        Var::Name => s(&e.name),
        Var::Stem => s(crate::model::stem(&e.name, e.is_dir)),
        Var::Ext => s(if e.is_dir { "" } else { &e.ext }),
        Var::Size => e.size_val().map_or(Val::Null, |b| Val::Num(b as f64)),
        Var::Modified => from_time(e.modified),
        Var::Created => from_time(e.created),
        Var::Accessed => from_time(e.accessed),
        Var::IsDir => Val::Bool(e.is_dir),
        Var::Path => s(&e.path.to_string_lossy()),
        Var::Parent => s(&e.path.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()),
        Var::Type => s(&e.type_name),
        Var::Label if e.label == 0 => s(""),
        Var::Label => s(crate::i18n::saved(crate::tools::label_name(e.label))),
        Var::Status if e.status == 0 => s(""),
        Var::Status => s(crate::i18n::saved(crate::tools::status_name(e.status))),
        Var::Attrs => s(&crate::model::attrs_str(e.attrs)),
        Var::Depth => Val::Num(e.depth as f64),
        Var::Now => from_time(Some(SystemTime::now())),
    }
}

fn cmp(a: &Val, b: &Val) -> Option<std::cmp::Ordering> {
    match (a, b) {
        (Val::Str(x), Val::Str(y)) => Some(x.to_lowercase().cmp(&y.to_lowercase())),
        (Val::Null, Val::Null) => Some(std::cmp::Ordering::Equal),
        (Val::Null, _) | (_, Val::Null) => None,
        _ => match (a.num(), b.num()) {
            (Some(x), Some(y)) => x.partial_cmp(&y),
            _ => Some(a.text().to_lowercase().cmp(&b.text().to_lowercase())),
        },
    }
}

fn ev(x: &Expr, e: &Entry) -> Val {
    match x {
        Expr::Lit(v) => v.clone(),
        Expr::Var(v) => var(*v, e),
        Expr::Neg(a) => ev(a, e).num().map_or(Val::Null, |n| Val::Num(-n)),
        Expr::Not(a) => Val::Bool(!ev(a, e).truthy()),
        Expr::Bin(Op::And, a, b) => Val::Bool(ev(a, e).truthy() && ev(b, e).truthy()),
        Expr::Bin(Op::Or, a, b) => Val::Bool(ev(a, e).truthy() || ev(b, e).truthy()),
        Expr::Bin(op, a, b) => bin(*op, ev(a, e), ev(b, e)),
        Expr::Call(fi, args, re) => call(FUNCS[*fi].1, args, re.as_ref(), e),
    }
}

fn bin(op: Op, a: Val, b: Val) -> Val {
    use std::cmp::Ordering::*;
    match op {
        Op::Eq => return Val::Bool(cmp(&a, &b) == Some(Equal)),
        Op::Ne => return Val::Bool(cmp(&a, &b) != Some(Equal)),
        Op::Lt => return Val::Bool(cmp(&a, &b) == Some(Less)),
        Op::Le => return Val::Bool(matches!(cmp(&a, &b), Some(Less | Equal))),
        Op::Gt => return Val::Bool(cmp(&a, &b) == Some(Greater)),
        Op::Ge => return Val::Bool(matches!(cmp(&a, &b), Some(Greater | Equal))),
        _ => {}
    }
    // “+” with a string joins strings
    if op == Op::Add && (matches!(a, Val::Str(_)) || matches!(b, Val::Str(_))) {
        return Val::Str(format!("{}{}", a.text(), b.text()));
    }
    let (Some(x), Some(y)) = (a.num(), b.num()) else { return Val::Null };
    const DAY: f64 = 86_400.0;
    match (op, &a, &b) {
        // date − date = days; date ± number = date (the number is days)
        (Op::Sub, Val::Date(_), Val::Date(_)) => Val::Num((x - y) / DAY),
        (Op::Add | Op::Sub, Val::Date(_), _) => Val::Date(if op == Op::Add { x + y * DAY } else { x - y * DAY }),
        (Op::Add, _, Val::Date(_)) => Val::Date(y + x * DAY),
        (Op::Add, ..) => Val::Num(x + y),
        (Op::Sub, ..) => Val::Num(x - y),
        (Op::Mul, ..) => Val::Num(x * y),
        (Op::Div, ..) if y == 0.0 => Val::Null,
        (Op::Div, ..) => Val::Num(x / y),
        (Op::Mod, ..) if y == 0.0 => Val::Null,
        (Op::Mod, ..) => Val::Num(x % y),
        _ => Val::Null,
    }
}

fn call(f: &str, args: &[Expr], re: Option<&regex::Regex>, e: &Entry) -> Val {
    if f == "if" {
        return if ev(&args[0], e).truthy() { ev(&args[1], e) } else { ev(&args[2], e) };
    }
    let a: Vec<Val> = args.iter().map(|x| ev(x, e)).collect();
    let s = |i: usize| a.get(i).map(|v| v.text()).unwrap_or_default();
    let n = |i: usize| a.get(i).and_then(|v| v.num());
    let rx = |i: usize| -> Option<regex::Regex> {
        match re {
            Some(r) => Some(r.clone()),
            None => regex::Regex::new(&s(i)).ok(),
        }
    };
    let chars = |t: &str| t.chars().collect::<Vec<char>>();
    let date = |i: usize| match a.get(i) {
        Some(Val::Date(d)) => to_time(*d).and_then(crate::win::local_parts),
        _ => None,
    };
    match f {
        "upper" => Val::Str(s(0).to_uppercase()),
        "lower" => Val::Str(s(0).to_lowercase()),
        "len" => Val::Num(s(0).chars().count() as f64),
        "trim" => Val::Str(s(0).trim().to_string()),
        "left" => Val::Str(chars(&s(0)).into_iter().take(n(1).unwrap_or(0.0).max(0.0) as usize).collect()),
        "right" => {
            let c = chars(&s(0));
            let k = (n(1).unwrap_or(0.0).max(0.0) as usize).min(c.len());
            Val::Str(c[c.len() - k..].iter().collect())
        }
        "mid" => {
            // part(string, start from 1, [length])
            let c = chars(&s(0));
            let st = (n(1).unwrap_or(1.0).max(1.0) as usize - 1).min(c.len());
            let len = n(2).map_or(c.len(), |l| l.max(0.0) as usize);
            Val::Str(c[st..].iter().take(len).collect())
        }
        "contains" => Val::Bool(s(0).to_lowercase().contains(&s(1).to_lowercase())),
        "starts" => Val::Bool(s(0).to_lowercase().starts_with(&s(1).to_lowercase())),
        "ends" => Val::Bool(s(0).to_lowercase().ends_with(&s(1).to_lowercase())),
        "replace" => {
            let p = s(1);
            // (one inside of another they could fill the memory)
            if p.is_empty() || s(0).len().saturating_mul(s(2).len().max(1)) > 16 << 20 {
                Val::Str(s(0))
            } else {
                Val::Str(s(0).replace(&p, &s(2)))
            }
        }
        "regex" => {
            let Some(r) = rx(1) else { return Val::Null };
            let t = s(0);
            let g = n(2).unwrap_or(0.0).max(0.0) as usize;
            match r.captures(&t).and_then(|c| c.get(g)) {
                Some(m) => {
                    let v = m.as_str().to_string();
                    Val::Str(v)
                }
                None => Val::Null,
            }
        }
        "matches" => rx(1).map_or(Val::Null, |r| Val::Bool(r.is_match(&s(0)))),
        "regex_replace" => rx(1).map_or(Val::Null, |r| Val::Str(r.replace_all(&s(0), s(2).as_str()).into_owned())),
        "round" => {
            let Some(x) = n(0) else { return Val::Null };
            let p = 10f64.powi(n(1).unwrap_or(0.0).clamp(0.0, 10.0) as i32);
            Val::Num((x * p).round() / p)
        }
        "floor" => n(0).map_or(Val::Null, |x| Val::Num(x.floor())),
        "ceil" => n(0).map_or(Val::Null, |x| Val::Num(x.ceil())),
        "abs" => n(0).map_or(Val::Null, |x| Val::Num(x.abs())),
        "min" | "max" => match (cmp(&a[0], &a[1]), f) {
            (Some(std::cmp::Ordering::Greater), "min") | (Some(std::cmp::Ordering::Less), "max") => a[1].clone(),
            (None, _) if a[0] == Val::Null => a[1].clone(),
            _ => a[0].clone(),
        },
        "fmt_size" => n(0).map_or(Val::Null, |x| Val::Str(crate::model::fmt_size(x.max(0.0) as u64))),
        "year" => date(0).map_or(Val::Null, |d| Val::Num(d[0] as f64)),
        "month" => date(0).map_or(Val::Null, |d| Val::Num(d[1] as f64)),
        "day" => date(0).map_or(Val::Null, |d| Val::Num(d[2] as f64)),
        "hour" => date(0).map_or(Val::Null, |d| Val::Num(d[3] as f64)),
        "weekday" => match a.first() {
            // 1 — Monday … 7 — Sunday (by the local day)
            Some(Val::Date(d)) => to_time(*d).and_then(crate::win::local_day).map_or(Val::Null, |z| Val::Num(((z + 3).rem_euclid(7) + 1) as f64)),
            _ => Val::Null,
        },
        "days" => match a.first() {
            Some(Val::Date(d)) => {
                let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |x| x.as_secs_f64());
                Val::Num(((now - d) / 86_400.0).floor())
            }
            _ => Val::Null,
        },
        "date" => date(0).map_or(Val::Null, |p| Val::Str(format!("{:02}.{:02}.{}", p[2], p[1], p[0]))),
        "str" => Val::Str(s(0)),
        "num" => n(0).map_or(Val::Null, Val::Num),
        "empty" => Val::Bool(match &a[0] {
            Val::Null => true,
            Val::Str(t) => t.is_empty(),
            _ => false,
        }),
        "coalesce" => match &a[0] {
            Val::Null => a[1].clone(),
            Val::Str(t) if t.is_empty() => a[1].clone(),
            v => v.clone(),
        },
        _ => Val::Null,
    }
}

// ---------- the set of columns ----------

struct Col {
    id: u16,
    name: &'static str,
    right: bool,
    expr: Option<Compiled>,
}

static COLS: RwLock<Vec<Col>> = RwLock::new(Vec::new());

/// Apply the custom columns from the settings (in `App::new` and after “Apply”). The names are “leaked” into
/// `&'static str` on purpose — like the label names (`SortKey::title`).
pub fn set_cols(defs: &[CustomCol]) {
    let mut v = COLS.write().unwrap_or_else(|e| e.into_inner());
    let old: Vec<&'static str> = v.iter().map(|c| c.name).collect();
    *v = defs
        .iter()
        .map(|d| {
            let name = if d.name.trim().is_empty() { crate::tr!("Стовпець {}", d.id) } else { d.name.trim().to_string() };
            let name = old.iter().copied().find(|o| *o == name).unwrap_or_else(|| Box::leak(name.into_boxed_str()));
            Col { id: d.id, name, right: d.right, expr: compile(&d.expr).ok() }
        })
        .collect();
}

/// Numbers of all custom columns (for the menu).
pub fn ids() -> Vec<u16> {
    COLS.read().unwrap_or_else(|e| e.into_inner()).iter().map(|c| c.id).collect()
}

pub fn title(id: u16) -> &'static str {
    COLS.read().unwrap_or_else(|e| e.into_inner()).iter().find(|c| c.id == id).map_or(crate::i18n::t("(вилучений стовпець)"), |c| c.name)
}

pub fn right(id: u16) -> bool {
    COLS.read().unwrap_or_else(|e| e.into_inner()).iter().find(|c| c.id == id).is_some_and(|c| c.right)
}

/// Value of a column for an item.
pub fn value(id: u16, e: &Entry) -> Val {
    COLS.read().unwrap_or_else(|e| e.into_inner()).iter().find(|c| c.id == id).and_then(|c| c.expr.as_ref()).map_or(Val::Null, |x| x.eval(e))
}

pub fn col_val(id: u16, e: &Entry) -> ColVal {
    let v = value(id, e);
    let num = match &v {
        Val::Num(n) | Val::Date(n) => Some(*n),
        Val::Bool(b) => Some(*b as u8 as f64),
        _ => None,
    };
    ColVal { text: v.text(), num }
}

/// Ready examples for the settings page: (name, expression, right-aligned).
pub const EXAMPLES: &[(crate::i18n::TextKey, &str, bool)] = &[
    (k!("Розмір, КБ"), "округлити(розмір / 1024)", true),
    (k!("Розмір, МБ"), "округлити(розмір / 1048576, 1)", true),
    (k!("Число з назви"), "regex(назва, \"\\d+\")", false),
    (k!("Рік зміни"), "рік(змінено)", true),
    (k!("Днів від зміни"), "днів(змінено)", true),
    (k!("Велике/мале"), "якщо(розмір > 100 * 1048576, \"великий\", якщо(розмір > 1048576, \"середній\", \"малий\"))", false),
    (k!("Розширення великими"), "якщо(тека, \"тека\", великі(розширення))", false),
    (k!("Довжина назви"), "довжина(назва)", true),
];

/// An example in the language of the interface: not in Ukrainian — with the English names, and the texts in quotes translated.
pub fn example(expr: &str) -> String {
    if crate::i18n::is_uk() {
        return expr.to_string();
    }
    let word = |w: &str| VARS.iter().find(|v| v.0 == w).map(|v| v.1).or_else(|| FUNCS.iter().find(|f| f.0 == w).map(|f| f.1)).unwrap_or(w).to_string();
    let mut out = String::new();
    for (i, part) in expr.split('"').enumerate() {
        if i > 0 {
            out.push('"');
        }
        if i % 2 == 1 {
            out += crate::i18n::saved(part);
            continue;
        }
        let mut w = String::new();
        for c in part.chars().chain(['\0']) {
            if c.is_alphanumeric() || c == '_' {
                w.push(c);
            } else {
                out += &word(&std::mem::take(&mut w));
                out.extend((c != '\0').then_some(c));
            }
        }
    }
    out
}

/// Value of an expression for the example “Фото_2024_0042.jpg” (3.5 MB, changed 3 days ago) or the error text.
pub fn sample(src: &str) -> Result<String, String> {
    if src.trim().is_empty() {
        return Err(crate::i18n::t("Порожній вираз").into());
    }
    let c = compile(src)?;
    let now = SystemTime::now();
    let e = Entry {
        name: crate::i18n::t("Фото_2024_0042.jpg").into(),
        skey: Vec::new(),
        path: std::path::PathBuf::from(crate::i18n::t(r"C:\Фото\Фото_2024_0042.jpg")),
        is_dir: false,
        size: 3 * 1024 * 1024 + 512 * 1024,
        modified: now.checked_sub(Duration::from_secs(3 * 86_400)),
        created: now.checked_sub(Duration::from_secs(40 * 86_400)),
        dir_size: None,
        depth: 0,
        label: 0,
        status: 0,
        attrs: 0x20,
        ext: "jpg".into(),
        type_name: crate::i18n::t("Файл JPG").into(),
        accessed: Some(now),
        extra: Vec::new(),
    };
    Ok(c.eval(&e).text())
}

/// Help for the settings page.
pub fn help() -> String {
    // not in Ukrainian — English names: both work in expressions
    let uk = crate::i18n::is_uk();
    let vars: Vec<&str> = VARS.iter().map(|v| if uk { v.0 } else { v.1 }).collect();
    let funcs: Vec<&str> = FUNCS.iter().map(|f| if uk { f.0 } else { f.1 }).collect();
    crate::tr!(
        "Змінні: {}.\nФункції: {}.\nОператори: + − * / %, == != < <= > >=, і / або / не (&& || !). Рядки — у лапках \"…\"; «+» з рядком склеює.\nДати: дата − дата = дні, дата + 7 = через тиждень. Англійські назви теж працюють (name, size, upper, regex…).",
        vars.join(", "),
        funcs.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// Expressions that would fill the stack are errors.
    #[test]
    fn deep_expressions() {
        for bad in ["(".repeat(5000), format!("{}1{}", "(".repeat(3000), ")".repeat(3000)), "-".repeat(4000) + "1", vec!["1"; 5000].join("+")] {
            assert!(compile(&bad).is_err());
        }
        assert!(compile(&vec!["1"; 300].join("+")).is_ok() && compile(&format!("{}1{}", "(".repeat(20), ")".repeat(20))).is_ok());
    }

    fn entry(name: &str, size: u64, dir: bool) -> Entry {
        Entry {
            name: name.into(),
            skey: Vec::new(),
            path: PathBuf::from(format!(r"C:\Фото\{name}")),
            is_dir: dir,
            size,
            modified: UNIX_EPOCH.checked_add(Duration::from_secs(1_700_000_000)),
            created: UNIX_EPOCH.checked_add(Duration::from_secs(1_699_000_000)),
            dir_size: None,
            depth: 0,
            label: 0,
            status: 0,
            attrs: 0,
            ext: name.rsplit_once('.').map(|x| x.1.to_lowercase()).unwrap_or_default(),
            type_name: String::new(),
            accessed: None,
            extra: Vec::new(),
        }
    }

    fn run(src: &str, e: &Entry) -> String {
        compile(src).unwrap_or_else(|m| panic!("{src}: {m}")).eval(e).text()
    }

    #[test]
    fn expressions() {
        let f = entry("IMG_2024_0042.JPG", 3 * 1024 * 1024 + 512 * 1024, false);
        assert_eq!(run("розмір / 1024", &f), "3584");
        assert_eq!(run("size / 1024 / 1024", &f), "3,5");
        assert_eq!(run(r#"regex(назва, "\d+")"#, &f), "2024");
        assert_eq!(run(r#"regex(назва, "(\d+)\.", 1)"#, &f), "0042");
        assert_eq!(run("великі(розширення) + \"!\"", &f), "JPG!");
        assert_eq!(run("1 + 2 * 3", &f), "7");
        assert_eq!(run("(1 + 2) * 3", &f), "9");
        assert_eq!(run("-2 + 5 % 3", &f), "0");
        assert_eq!(run(r#"якщо(розмір > 1000000, "великий", "малий")"#, &f), "великий");
        assert_eq!(run(r#"if(isdir, "📁", ext)"#, &f), "jpg");
        assert_eq!(run("розмір > 10 і не тека", &f), "так");
        assert_eq!(run("змінено - створено", &f), format!("{}", (1_000_000.0f64 / 86_400.0 * 100.0).round() / 100.0).replace('.', ","));
        assert_eq!(run("округлити(змінено - створено)", &f), "12");
        assert_eq!(run("ліворуч(назва, 3) + праворуч(назва, 4)", &f), "IMG.JPG");
        assert_eq!(run("частина(назва, 5, 4)", &f), "2024");
        assert_eq!(run(r#"заміна(основа, "_", " ")"#, &f), "IMG 2024 0042");
        assert_eq!(run(r##"regex_заміна(назва, "\d", "#")"##, &f), "IMG_####_####.JPG");
        assert_eq!(run(r#"збіг(назва, "^img")"#, &f), "ні"); // the regex is case-sensitive
        assert_eq!(run(r#"містить(назва, "img")"#, &f), "так");
        assert_eq!(run("розмір_текст(розмір)", &f), "3,50 МБ");
        assert_eq!(run("1 / 0", &f), "");
        assert_eq!(run("перше(мітка, \"—\")", &f), "—");
        assert_eq!(run("довжина(назва)", &f), "17");
        assert_eq!(run("'a' == 'A'", &f), "так");
        // a folder without a counted size — empty
        let d = entry("Альбом", 0, true);
        assert_eq!(run("розмір", &d), "");
        assert_eq!(run("розширення", &d), "");
        assert!(run("рік(змінено)", &d).starts_with("2023"));
        // parsing errors
        assert!(compile("розмір +").is_err());
        assert!(compile("невідоме").is_err());
        assert!(compile("ліворуч(назва)").is_err());
        assert!(compile(r#"regex(назва, "(")"#).is_err());
        assert!(compile("\"незакритий").is_err());
        assert!(compile("1 2").is_err());
    }

    #[test]
    fn columns_registry() {
        set_cols(&[CustomCol { id: 7, name: "КБ".into(), expr: "розмір / 1024".into(), right: true }]);
        let f = entry("a.txt", 2048, false);
        assert_eq!(title(7), "КБ");
        assert!(right(7));
        let v = col_val(7, &f);
        assert_eq!((v.text.as_str(), v.num), ("2", Some(2.0)));
        assert_eq!(col_val(8, &f).text, "");
    }
}
