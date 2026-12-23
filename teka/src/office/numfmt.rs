//! Numbers of a table as the program that wrote it shows them: number formats (“#,##0.00 ₴;[Red]-0”), dates, times,
//! percents, fractions. A format is taken apart once and then used for every cell.

/// Signs and names that depend on the language; the caller fills it from Windows.
#[derive(Clone, Debug)]
pub struct Locale {
    pub decimal: char,
    pub thousands: char,
    /// The short date of the system as a format (“dd.mm.yyyy”).
    pub date: String,
    pub months: [String; 12],
    /// With a day before them (“5 травня”).
    pub months_of: [String; 12],
    pub months_short: [String; 12],
    /// From Sunday.
    pub days: [String; 7],
    pub days_short: [String; 7],
    /// False and true.
    pub truth: [String; 2],
}

fn names<const N: usize>(s: &str) -> [String; N] {
    let mut it = s.split(' ');
    std::array::from_fn(|_| it.next().unwrap_or("").to_owned())
}

impl Default for Locale {
    fn default() -> Self {
        let months = "January February March April May June July August September October November December";
        Locale {
            decimal: '.',
            thousands: ',',
            date: "yyyy-mm-dd".into(),
            months: names(months),
            months_of: names(months),
            months_short: names("Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec"),
            days: names("Sunday Monday Tuesday Wednesday Thursday Friday Saturday"),
            days_short: names("Sun Mon Tue Wed Thu Fri Sat"),
            truth: names("FALSE TRUE"),
        }
    }
}

impl Locale {
    pub fn uk() -> Self {
        Locale {
            decimal: ',',
            thousands: '\u{A0}',
            date: "dd.mm.yyyy".into(),
            months: names("січень лютий березень квітень травень червень липень серпень вересень жовтень листопад грудень"),
            months_of: names("січня лютого березня квітня травня червня липня серпня вересня жовтня листопада грудня"),
            months_short: names("січ лют бер кві тра чер лип сер вер жов лис гру"),
            days: names("неділя понеділок вівторок середа четвер п’ятниця субота"),
            days_short: names("Нд Пн Вт Ср Чт Пт Сб"),
            truth: names("ХИБНІСТЬ ІСТИНА"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Lit(String),
    /// “0”, “#” or “?”.
    Digit(u8),
    Dot,
    /// Between digits; what it means is decided when the format is taken apart.
    Percent,
    /// “E+” (true — the plus is written).
    Exp(bool),
    Slash,
    Text,
    General,
    Year(u8),
    Month(u8),
    Day(u8),
    Hour(u8),
    Minute(u8),
    Second(u8),
    /// Parts of a second, so many digits.
    Part(u8),
    /// “AM/PM” or “A/P”.
    Noon(bool),
    /// “[h]”, “[m]”, “[s]”: all of them since zero.
    All(char, u8),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Cond {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
}

#[derive(Clone, Debug, Default)]
struct Section {
    toks: Vec<Tok>,
    cond: Option<(Cond, f64)>,
    color: Option<[u8; 3]>,
    date: bool,
    text: bool,
    thousands: bool,
    /// Commas at the end: thousands are left out.
    scale: i32,
    percent: i32,
}

#[derive(Clone, Debug, Default)]
pub struct Format {
    parts: Vec<Section>,
    /// The date of the system in place of the one written.
    system_date: bool,
}

/// What a cell shows.
#[derive(Debug, PartialEq, Clone, Default)]
pub struct Shown {
    pub text: String,
    /// The colour the format asks for (“[Red]”).
    pub color: Option<[u8; 3]>,
    /// The number has no such look (a date before 1900): the cell is filled with “#”.
    pub bad: bool,
}

impl Format {
    /// Formats that are known by number only.
    pub fn builtin(id: u32) -> Self {
        let code = match id {
            1 => "0",
            2 => "0.00",
            3 => "#,##0",
            4 => "#,##0.00",
            5 | 6 => "#,##0",
            7 | 8 => "#,##0.00",
            9 => "0%",
            10 => "0.00%",
            11 => "0.00E+00",
            12 => "# ?/?",
            13 => "# ??/??",
            14 | 27..=31 | 36 | 50..=54 | 57 | 58 => return Format { parts: Vec::new(), system_date: true },
            15 => "d-mmm-yy",
            16 => "d-mmm",
            17 => "mmm-yy",
            18 => "h:mm AM/PM",
            19 => "h:mm:ss AM/PM",
            20 | 32 | 55 => "h:mm",
            21 | 33 | 56 => "h:mm:ss",
            22 => {
                let mut f = Format::new("yyyy h:mm");
                f.system_date = true;
                return f;
            }
            34 | 35 => "h:mm",
            37 | 38 => "#,##0;-#,##0",
            39 | 40 => "#,##0.00;-#,##0.00",
            41 | 42 => "#,##0;-#,##0;\"-\"",
            43 | 44 => "#,##0.00;-#,##0.00;\"-\"??",
            45 => "mm:ss",
            46 => "[h]:mm:ss",
            47 => "mm:ss.0",
            48 => "##0.0E+0",
            49 => "@",
            _ => "General",
        };
        Format::new(code)
    }

    pub fn new(code: &str) -> Self {
        let lower = code.to_ascii_lowercase();
        // “the long date / the time of the system”
        if lower.starts_with("[$-f800]") {
            return Format::new("d mmmm yyyy");
        }
        if lower.starts_with("[$-f400]") {
            return Format::new("h:mm:ss");
        }
        let parts = split(code).into_iter().take(4).map(|p| section(&p)).collect();
        Format { parts, system_date: false }
    }

    pub fn is_general(&self) -> bool {
        !self.system_date && self.parts.len() <= 1 && self.parts.first().map_or(true, |p| p.toks == [Tok::General])
    }

    pub fn is_date(&self) -> bool {
        self.system_date || self.parts.first().is_some_and(|p| p.date)
    }

    /// A number; `from_1904` — days are counted from 1904 (files of old Macs).
    pub fn number(&self, v: f64, from_1904: bool, l: &Locale) -> Shown {
        if !v.is_finite() {
            return Shown { text: "#NUM!".into(), ..Default::default() };
        }
        if self.system_date {
            let mut out = Format::new(&l.date).number(v, from_1904, l);
            if !self.parts.is_empty() && !out.bad {
                out.text.push(' ');
                out.text += &Format::new("h:mm").number(v, from_1904, l).text;
            }
            return out;
        }
        let numeric: Vec<&Section> = self.parts.iter().filter(|p| !p.text).collect();
        let Some((s, minus)) = pick(&numeric, v) else {
            return Shown { text: general(v, l), ..Default::default() };
        };
        let mut out = Shown { color: s.color, ..Default::default() };
        if s.date {
            match date(s, v, from_1904, l) {
                Some(t) => out.text = t,
                None => out.bad = true,
            }
            return out;
        }
        out.text = plain(s, v.abs(), minus, l);
        out
    }

    /// A text: only the fourth part of a format (or the only one with “@”) changes it.
    pub fn text(&self, t: &str) -> Shown {
        let s = self.parts.get(3).or_else(|| self.parts.last().filter(|p| p.text));
        let Some(s) = s else { return Shown { text: t.to_owned(), ..Default::default() } };
        let text = s.toks.iter().map(|k| match k {
            Tok::Lit(l) => l.as_str(),
            Tok::Text | Tok::General => t,
            _ => "",
        });
        Shown { text: text.collect(), color: s.color, bad: false }
    }
}

/// The part for a number, and whether a minus must be written.
fn pick<'a>(parts: &[&'a Section], v: f64) -> Option<(&'a Section, bool)> {
    let holds = |(c, x): (Cond, f64)| match c {
        Cond::Lt => v < x,
        Cond::Le => v <= x,
        Cond::Gt => v > x,
        Cond::Ge => v >= x,
        Cond::Eq => v == x,
        Cond::Ne => v != x,
    };
    if parts.iter().any(|p| p.cond.is_some()) {
        let i = parts.iter().position(|p| p.cond.map_or(true, holds))?;
        // the part for numbers below something writes its sign itself
        let own = matches!(parts[i].cond, Some((Cond::Lt | Cond::Le, x)) if x <= 0.0);
        return Some((parts[i], v < 0.0 && !own));
    }
    Some(match parts {
        [] => return None,
        [a] => (a, v < 0.0),
        [_, b, ..] if v < 0.0 => (b, false),
        [_, _, c, ..] if v == 0.0 => (c, false),
        [a, ..] => (a, false),
    })
}

/// Parts between “;” that are not inside quotes, brackets or after “\”.
fn split(code: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let (mut quote, mut bracket) = (false, false);
    let mut it = code.chars().take(2000);
    while let Some(c) = it.next() {
        let last = out.last_mut().expect("never empty");
        match c {
            '\\' | '_' | '*' if !quote && !bracket => {
                last.push(c);
                last.extend(it.next());
                continue;
            }
            '"' if !bracket => quote = !quote,
            '[' if !quote => bracket = true,
            ']' if !quote => bracket = false,
            ';' if !quote && !bracket => {
                out.push(String::new());
                continue;
            }
            _ => {}
        }
        last.push(c);
    }
    out
}

fn section(code: &str) -> Section {
    let mut s = Section::default();
    let c: Vec<char> = code.chars().collect();
    let mut i = 0;
    let lit = |toks: &mut Vec<Tok>, t: &str| match toks.last_mut() {
        Some(Tok::Lit(l)) => l.push_str(t),
        _ => toks.push(Tok::Lit(t.to_owned())),
    };
    let mut commas: Vec<usize> = Vec::new();
    while i < c.len() {
        let ch = c[i];
        let same = c[i..].iter().take_while(|x| x.eq_ignore_ascii_case(&ch)).count();
        let n = same.min(9) as u8;
        let word = |w: &str| w.chars().enumerate().all(|(k, x)| c.get(i + k).is_some_and(|y| y.eq_ignore_ascii_case(&x)));
        match ch {
            '"' => {
                let end = c[i + 1..].iter().position(|x| *x == '"').map_or(c.len(), |p| i + 1 + p);
                lit(&mut s.toks, &c[i + 1..end].iter().collect::<String>());
                i = end + 1;
            }
            '\\' => {
                if let Some(x) = c.get(i + 1) {
                    lit(&mut s.toks, &x.to_string());
                }
                i += 2;
            }
            // as wide as the next letter: a space is close enough
            '_' => {
                lit(&mut s.toks, " ");
                i += 2;
            }
            // the next letter fills the cell
            '*' => i += 2,
            '[' => {
                let end = c[i + 1..].iter().position(|x| *x == ']').map_or(c.len(), |p| i + 1 + p);
                let inner: String = c[i + 1..end].iter().collect();
                bracket(&mut s, &inner, &lit);
                i = end + 1;
            }
            _ if word("general") => {
                s.toks.push(Tok::General);
                i += 7;
            }
            _ if word("am/pm") => {
                s.toks.push(Tok::Noon(true));
                i += 5;
            }
            _ if word("a/p") => {
                s.toks.push(Tok::Noon(false));
                i += 3;
            }
            '0' | '#' | '?' => {
                s.toks.push(Tok::Digit(ch as u8));
                i += 1;
            }
            '.' => {
                // “ss.00”
                let zeros = c[i + 1..].iter().take_while(|x| **x == '0').count();
                if zeros > 0 && matches!(s.toks.last(), Some(Tok::Second(_) | Tok::All('s', _))) {
                    s.toks.push(Tok::Part(zeros.min(3) as u8));
                    i += zeros + 1;
                } else {
                    s.toks.push(Tok::Dot);
                    i += 1;
                }
            }
            // “dddd, mmmm d”: only beside digits it has a meaning
            ',' if !s.toks.iter().any(|t| matches!(t, Tok::Digit(_))) && !matches!(c.get(i + 1), Some('0' | '#' | '?')) => {
                lit(&mut s.toks, ",");
                i += 1;
            }
            ',' => {
                commas.push(s.toks.len());
                i += 1;
            }
            '%' => {
                s.percent += 1;
                s.toks.push(Tok::Percent);
                i += 1;
            }
            'E' | 'e' if matches!(c.get(i + 1), Some('+' | '-')) => {
                s.toks.push(Tok::Exp(c[i + 1] == '+'));
                i += 2;
            }
            '/' if s.toks.iter().any(|t| matches!(t, Tok::Digit(_))) => {
                s.toks.push(Tok::Slash);
                i += 1;
            }
            '@' => {
                s.text = true;
                s.toks.push(Tok::Text);
                i += 1;
            }
            'y' | 'Y' | 'e' | 'E' => {
                s.toks.push(Tok::Year(n));
                i += same;
            }
            'm' | 'M' => {
                s.toks.push(Tok::Month(n));
                i += same;
            }
            'd' | 'D' => {
                s.toks.push(Tok::Day(n));
                i += same;
            }
            'h' | 'H' => {
                s.toks.push(Tok::Hour(n));
                i += same;
            }
            's' | 'S' => {
                s.toks.push(Tok::Second(n));
                i += same;
            }
            _ => {
                lit(&mut s.toks, &ch.to_string());
                i += 1;
            }
        }
    }
    // “m” after hours or before seconds means minutes
    let time: Vec<usize> = (0..s.toks.len()).filter(|i| !matches!(s.toks[*i], Tok::Lit(_) | Tok::Noon(_))).collect();
    for (k, &i) in time.iter().enumerate() {
        if let Tok::Month(n) = s.toks[i] {
            let before = k.checked_sub(1).map(|p| &s.toks[time[p]]);
            let after = time.get(k + 1).map(|p| &s.toks[*p]);
            if n <= 2 && (matches!(before, Some(Tok::Hour(_) | Tok::All('h', _))) || matches!(after, Some(Tok::Second(_) | Tok::All('s', _)))) {
                s.toks[i] = Tok::Minute(n);
            }
        }
    }
    s.date = s.toks.iter().any(|t| matches!(t, Tok::Year(_) | Tok::Month(_) | Tok::Day(_) | Tok::Hour(_) | Tok::Minute(_) | Tok::Second(_) | Tok::All(..) | Tok::Noon(_)));
    s.text &= !s.date;
    // a comma between digits — groups of thousands; after the last digit — thousands are left out
    let last = s.toks.iter().rposition(|t| matches!(t, Tok::Digit(_)));
    let dot = s.toks.iter().position(|t| *t == Tok::Dot);
    let first = s.toks.iter().position(|t| matches!(t, Tok::Digit(_)));
    for at in commas {
        match (first, last) {
            (_, Some(l)) if at > l || dot == Some(at) => s.scale += 1,
            (Some(f), Some(_)) if at > f => s.thousands = true,
            _ => {}
        }
    }
    s
}

fn bracket(s: &mut Section, inner: &str, lit: &dyn Fn(&mut Vec<Tok>, &str)) {
    let low = inner.to_ascii_lowercase();
    // “[$₴-422]”: a sign of money and the language
    if let Some(money) = inner.strip_prefix('$') {
        let sign = money.rsplit_once('-').map_or(money, |(m, _)| m);
        if !sign.is_empty() {
            lit(&mut s.toks, sign);
        }
        return;
    }
    if let Some(c) = low.chars().next().filter(|c| "hms".contains(*c) && low.chars().all(|x| x == *c)) {
        s.toks.push(Tok::All(c, low.len().min(9) as u8));
        return;
    }
    for (sign, c) in [("<=", Cond::Le), (">=", Cond::Ge), ("<>", Cond::Ne), ("<", Cond::Lt), (">", Cond::Gt), ("=", Cond::Eq)] {
        if let Some(v) = low.strip_prefix(sign) {
            s.cond = v.trim().parse().ok().map(|v| (c, v));
            return;
        }
    }
    s.color = Some(match low.as_str() {
        "red" => [255, 0, 0],
        "green" => [0, 128, 0],
        "blue" => [0, 0, 255],
        "yellow" => [200, 200, 0],
        "magenta" => [255, 0, 255],
        "cyan" => [0, 170, 170],
        "white" => [255, 255, 255],
        "black" => return,
        "color3" => [255, 0, 0],
        "color10" => [0, 128, 0],
        _ => return,
    });
}

/// The digits of a number with so many places after the point, rounded as people do (half goes up) by its 15
/// significant digits: 1.005 → 1.01, though the number in the memory is a little less.
fn digits(v: f64, places: usize) -> (String, String) {
    let e = format!("{:.14e}", v.abs());
    let (m, exp) = e.split_once('e').unwrap_or(("0", "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let mut d: Vec<u8> = m.bytes().filter(u8::is_ascii_digit).map(|c| c - b'0').collect();
    // so many digits stay
    let keep = exp + 1 + places as i32;
    if keep < 0 {
        return ("0".into(), "0".repeat(places));
    }
    let keep = keep as usize;
    let mut whole = exp + 1;
    if keep < d.len() {
        let up = d[keep] >= 5;
        d.truncate(keep);
        if up {
            let mut i = keep;
            loop {
                if i == 0 {
                    d.insert(0, 1);
                    whole += 1;
                    break;
                }
                i -= 1;
                if d[i] == 9 {
                    d[i] = 0;
                } else {
                    d[i] += 1;
                    break;
                }
            }
        }
    }
    let s: String = d.iter().map(|c| (c + b'0') as char).collect();
    let (int, frac) = if whole <= 0 {
        (String::new(), "0".repeat(-whole as usize) + s.as_str())
    } else if s.len() <= whole as usize {
        (s.clone() + "0".repeat(whole as usize - s.len()).as_str(), String::new())
    } else {
        (s[..whole as usize].to_owned(), s[whole as usize..].to_owned())
    };
    let int = int.trim_start_matches('0');
    let mut frac = frac;
    while frac.len() < places {
        frac.push('0');
    }
    frac.truncate(places);
    (if int.is_empty() { "0".into() } else { int.into() }, frac)
}

/// A number without a format: as many digits as a usual cell shows (11 signs).
pub fn general(v: f64, l: &Locale) -> String {
    let a = v.abs();
    let minus = if v < 0.0 { "-" } else { "" };
    if a == 0.0 {
        return "0".into();
    }
    if !(1e-4..1e11).contains(&a) {
        // a short small number stays as it is: 0.00001
        let (i, f) = digits(a, 9);
        let short = f.trim_end_matches('0');
        if a < 1.0 && short.parse::<f64>().is_ok_and(|n| n > 0.0) && (format!("{i}.{short}").parse::<f64>().unwrap_or(0.0) - a).abs() < a * 1e-12 {
            return format!("{minus}{i}{}{short}", l.decimal);
        }
        let mut exp = a.log10().floor() as i32;
        let mut m = a / 10f64.powi(exp);
        if m >= 9.999995 {
            m /= 10.0;
            exp += 1;
        } else if m < 1.0 {
            m *= 10.0;
            exp -= 1;
        }
        let (i, f) = digits(m, 5);
        let f = f.trim_end_matches('0');
        let dot = if f.is_empty() { String::new() } else { l.decimal.to_string() };
        return format!("{minus}{i}{dot}{f}E{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs());
    }
    let whole = digits(a, 0).0.len();
    let (i, f) = digits(a, 10usize.saturating_sub(whole).min(9));
    let f = f.trim_end_matches('0');
    if f.is_empty() {
        format!("{minus}{i}")
    } else {
        format!("{minus}{i}{}{f}", l.decimal)
    }
}

fn plain(s: &Section, v: f64, minus: bool, l: &Locale) -> String {
    let mut v = v * 100f64.powi(s.percent.min(5)) / 1000f64.powi(s.scale.min(10));
    let t = &s.toks;
    if t.contains(&Tok::Slash) {
        return fraction(s, v, minus);
    }
    let exp_at = t.iter().position(|t| matches!(t, Tok::Exp(_)));
    let dot = t.iter().position(|t| *t == Tok::Dot).filter(|d| exp_at.map_or(true, |e| *d < e));
    let end = exp_at.unwrap_or(t.len());
    let count = |r: std::ops::Range<usize>| t.get(r).map_or(0, |t| t.iter().filter(|t| matches!(t, Tok::Digit(_))).count());
    let ints = count(0..dot.unwrap_or(end));
    let places = dot.map_or(0, |d| count(d..end)).min(30);
    let mut exp = 0;
    if exp_at.is_some() && v > 0.0 {
        // the power goes in steps of the number of digits before the point: ##0.0E+0
        let step = ints.max(1) as i32;
        exp = v.log10().floor() as i32;
        exp = if step > 1 { exp.div_euclid(step) * step } else { exp };
        let m = v / 10f64.powi(exp);
        if digits(m, places).0.len() > step as usize {
            exp += step;
        }
        v /= 10f64.powi(exp);
    }
    let (int, frac) = digits(v, places);
    let zero = int == "0" && frac.bytes().all(|c| c == b'0');
    let mut out = String::new();
    // no minus before a number that was rounded to zero
    if minus && !(zero && ints + places > 0) {
        out.push('-');
    }
    // digits before the point are laid from the right; the first place takes all that are left
    let int: Vec<char> = if int == "0" { Vec::new() } else { int.chars().collect() };
    let mut place = 0;
    let digit = |out: &mut String, from_right: usize, c: Option<char>| {
        if let Some(c) = c {
            out.push(c);
        }
        if s.thousands && from_right > 0 && from_right % 3 == 0 && c.is_some() {
            out.push(l.thousands);
        }
    };
    let mut fi = frac.chars();
    let frac_len = frac.trim_end_matches('0').len();
    let mut shown = 0;
    for (i, tok) in t.iter().enumerate() {
        match tok {
            Tok::Lit(x) => out.push_str(x),
            Tok::Percent => out.push('%'),
            Tok::General => out.push_str(&general(v, l)),
            Tok::Digit(_) if exp_at.is_some_and(|e| i > e) => {}
            Tok::Digit(k) if dot.is_some_and(|d| i > d) => {
                let c = fi.next().unwrap_or('0');
                shown += 1;
                match k {
                    b'0' => out.push(c),
                    _ if shown <= frac_len => out.push(c),
                    b'?' => out.push('\u{2007}'),
                    _ => {}
                }
            }
            Tok::Digit(k) => {
                let from_right = ints - 1 - place;
                if place == 0 && int.len() > ints {
                    for (n, c) in int[..int.len() - ints].iter().enumerate() {
                        digit(&mut out, int.len() - 1 - n, Some(*c));
                    }
                }
                let c = (int.len() > from_right).then(|| int[int.len() - 1 - from_right]);
                match (c, k) {
                    (Some(c), _) => digit(&mut out, from_right, Some(c)),
                    (None, b'0') => digit(&mut out, from_right, Some('0')),
                    // as wide as a digit, so points stay one under another
                    (None, b'?') => out.push('\u{2007}'),
                    _ => {}
                }
                place += 1;
            }
            Tok::Dot => {
                if ints == 0 {
                    out.extend(int.iter());
                }
                out.push(l.decimal);
            }
            Tok::Exp(plus) => {
                let n = t[i..].iter().filter(|t| matches!(t, Tok::Digit(b'0'))).count();
                out.push('E');
                if exp < 0 {
                    out.push('-');
                } else if *plus {
                    out.push('+');
                }
                out += &format!("{:0n$}", exp.abs());
            }
            _ => {}
        }
    }
    out
}

/// “# ?/?”, “# ??/??”, “?/8”.
fn fraction(s: &Section, v: f64, minus: bool) -> String {
    let t = &s.toks;
    let slash = t.iter().position(|t| *t == Tok::Slash).unwrap_or(0);
    // digits before the slash: the last group is the numerator, a group before it the whole part
    let group = t[..slash].iter().rposition(|t| !matches!(t, Tok::Digit(_)));
    let whole = group.is_some_and(|g| t[..g].iter().any(|t| matches!(t, Tok::Digit(_))));
    let after: String = t[slash + 1..].iter().map_while(|t| match t {
        Tok::Digit(_) => Some("0".to_owned()),
        Tok::Lit(l) => Some(l.trim().to_owned()),
        _ => None,
    }).collect();
    // a number written after the slash is the denominator
    let fixed = after.parse::<u64>().ok().filter(|n| *n > 0 && *n <= 100_000);
    let max = 10u64.pow(after.len().clamp(1, 3) as u32) - 1;
    let int = if whole { v.floor() } else { 0.0 };
    let rest = v - int;
    let (mut n, mut d) = (0.0, 1);
    match fixed {
        Some(f) => (n, d) = ((rest * f as f64).round(), f),
        None => {
            let mut best = f64::INFINITY;
            for k in 1..=max {
                let m = (rest * k as f64).round();
                let off = (rest - m / k as f64).abs();
                if off < best - 1e-12 {
                    (best, n, d) = (off, m, k);
                }
            }
        }
    }
    let mut int = int;
    if whole && n as u64 == d {
        int += 1.0;
        n = 0.0;
    }
    let sign = if minus { "-" } else { "" };
    match (whole, n == 0.0) {
        (true, true) => format!("{sign}{int:.0}"),
        (true, false) if int == 0.0 => format!("{sign}{n:.0}/{d}"),
        (true, false) => format!("{sign}{int:.0} {n:.0}/{d}"),
        _ => format!("{sign}{n:.0}/{d}"),
    }
}

/// Year, month (1–12), day, day of the week (0 — Sunday) by the number of days.
fn civil(days: i64, from_1904: bool) -> (i64, usize, i64, usize) {
    let mut days = if from_1904 { days + 1462 } else { days };
    // the calendar of 1900 has a 29th of February that never was (a mistake kept since Lotus 1-2-3)
    let week = (days + 6).rem_euclid(7) as usize;
    if !from_1904 {
        if days == 60 {
            return (1900, 2, 29, week);
        }
        if days == 0 {
            return (1900, 1, 0, week);
        }
        if days < 60 {
            days += 1;
        }
    }
    // 1899-12-30 is day 0; the usual algorithm counts from 0000-03-01
    let z = days + 693_899;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + (m <= 2) as i64, m as usize, doy - (153 * mp + 2) / 5 + 1, week)
}

fn date(s: &Section, v: f64, from_1904: bool, l: &Locale) -> Option<String> {
    let elapsed = s.toks.iter().any(|t| matches!(t, Tok::All(..)));
    if (v < 0.0 && !elapsed) || v.abs() >= 2_958_466.0 {
        return None;
    }
    let part = s.toks.iter().find_map(|t| if let Tok::Part(n) = t { Some(*n as u32) } else { None }).unwrap_or(0);
    // everything in the smallest units shown, so 59.9996 s never becomes “60”
    let unit = 10i64.pow(part);
    let total = (v.abs() * 86_400.0 * unit as f64).round() as i64;
    let day = 86_400 * unit;
    let (days, left) = (total / day, total % day);
    let secs = left / unit;
    let (h, m, sec) = (secs / 3600, secs / 60 % 60, secs % 60);
    let (year, month, dom, week) = civil(days, from_1904);
    let noon = s.toks.iter().any(|t| matches!(t, Tok::Noon(_)));
    let has_day = s.toks.iter().any(|t| matches!(t, Tok::Day(1 | 2)));
    let mut out = String::new();
    if v < 0.0 && total > 0 {
        out.push('-');
    }
    let two = |out: &mut String, n: i64, wide: bool| *out += &if wide { format!("{n:02}") } else { n.to_string() };
    for t in &s.toks {
        match t {
            Tok::Lit(x) => out.push_str(x),
            Tok::Year(n) => out += &if *n <= 2 { format!("{:02}", year % 100) } else { format!("{year:04}") },
            Tok::Month(n) => match n {
                1 | 2 => two(&mut out, month as i64, *n == 2),
                3 => out += &l.months_short[month - 1],
                5 => out.extend(l.months[month - 1].chars().next()),
                _ => out += if has_day { &l.months_of[month - 1] } else { &l.months[month - 1] },
            },
            Tok::Day(n) => match n {
                1 | 2 => two(&mut out, dom, *n == 2),
                3 => out += &l.days_short[week],
                _ => out += &l.days[week],
            },
            Tok::Hour(n) => {
                let h = if noon { (h + 11) % 12 + 1 } else { h };
                two(&mut out, h, *n > 1);
            }
            Tok::Minute(n) => two(&mut out, m, *n > 1),
            Tok::Second(n) => two(&mut out, sec, *n > 1),
            Tok::Part(n) => {
                out.push(l.decimal);
                out += &format!("{:0w$}", left % unit, w = *n as usize);
            }
            Tok::Noon(long) => out += if *long { if h < 12 { "AM" } else { "PM" } } else if h < 12 { "A" } else { "P" },
            Tok::All(c, n) => {
                let all = total / unit;
                let v = match c {
                    'h' => all / 3600,
                    'm' => all / 60,
                    _ => all,
                };
                out += &format!("{v:0w$}", w = *n as usize);
            }
            Tok::Dot => out.push('.'),
            Tok::Slash => out.push('/'),
            Tok::Percent => out.push('%'),
            Tok::Digit(d) => out.push(*d as char),
            _ => {}
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(code: &str, v: f64) -> String {
        Format::new(code).number(v, false, &Locale::default()).text
    }

    #[test]
    fn numbers() {
        for (code, v, want) in [
            ("0", 2.5, "3"),
            ("0", -0.4, "0"),
            ("0.00", 1.005, "1.01"),
            ("0.00", 999.995, "1000.00"),
            ("#,##0", 1234567.0, "1,234,567"),
            ("#,##0", 0.0, "0"),
            ("#,##0.00", -1234.5, "-1,234.50"),
            ("#,##0", 123.0, "123"),
            ("0,000", 12.0, "0,012"),
            ("#", 0.0, ""),
            ("0%", 0.256, "26%"),
            ("0.0#%", 0.5, "50.0%"),
            ("0.00E+00", 12345.0, "1.23E+04"),
            ("0.00E+00", 0.00099996, "1.00E-03"),
            ("##0.0E+0", 12345.0, "12.3E+3"),
            ("#,##0,", 1234567.0, "1,235"),
            ("0.0,,\" млн\"", 12_345_678.0, "12.3 млн"),
            ("# ?/?", 1.5, "1 1/2"),
            ("# ??/??", 3.14159, "3 14/99"),
            ("?/8", 0.75, "6/8"),
            ("000-00-00", 1234567.0, "123-45-67"),
            ("(###) ###-####", 5551234567.0, "(555) 123-4567"),
            ("0.00;[Red]-0.00", -5.0, "-5.00"),
            ("0;(0);\"нуль\"", 0.0, "нуль"),
            ("0;(0)", -7.0, "(7)"),
            ("[<1]0.00;0", 0.5, "0.50"),
            ("[<1]0.00;0", 15.0, "15"),
            ("[>=1000]0,\"K\";0", 5000.0, "5K"),
            ("#,##0.00\\ [$₴-422]", 1234.5, "1,234.50 ₴"),
            ("\"№ \"0", 5.0, "№ 5"),
            (";;;", 5.0, ""),
            ("#.##", 0.5, ".5"),
            ("0.000", 1e20, "100000000000000000000.000"),
        ] {
            assert_eq!(f(code, v), want, "{code} {v}");
        }
        assert_eq!(Format::new("0.00;[Red]-0.00").number(-5.0, false, &Locale::default()).color, Some([255, 0, 0]));
        assert_eq!(Format::new("#,##0.00").number(1234.5, false, &Locale::uk()).text, "1\u{A0}234,50");
    }

    #[test]
    fn without_a_format() {
        let l = Locale::default();
        for (v, want) in [(0.1 + 0.2, "0.3"), (1.0 / 3.0, "0.333333333"), (123456.789012, "123456.789"), (-5.0, "-5"), (1234567890.0, "1234567890"), (12345678901.0, "12345678901"), (1234567890123.0, "1.23457E+12"), (0.0001, "0.0001"), (0.00001, "0.00001"), (0.0000123456, "1.23456E-05"), (0.0, "0"), (1e100, "1E+100"), (9.9999999e11, "1E+12")] {
            assert_eq!(general(v, &l), want, "{v}");
        }
    }

    #[test]
    fn dates() {
        for (code, v, want) in [
            ("yyyy-mm-dd", 45_285.0, "2023-12-25"),
            ("dd.mm.yyyy hh:mm", 45_285.75, "25.12.2023 18:00"),
            ("d mmm yy", 1.0, "1 Jan 00"),
            ("yyyy-mm-dd", 60.0, "1900-02-29"),
            ("yyyy-mm-dd", 61.0, "1900-03-01"),
            ("yyyy-mm-dd", 36_585.0, "2000-02-29"),
            ("dddd, mmmm d", 45_285.0, "Monday, December 25"),
            ("h:mm AM/PM", 0.5, "12:00 PM"),
            ("h:mm AM/PM", 0.0, "12:00 AM"),
            ("mm:ss", 0.5 + 65.0 / 86_400.0, "01:05"),
            ("[h]:mm", 1.5, "36:00"),
            ("[mm]:ss.00", 61.25 / 86_400.0, "01:01.25"),
            ("h:mm:ss", 0.999_999_99, "0:00:00"),
            ("[$-419]d mmm;@", 45_285.0, "25 Dec"),
            ("yyyy\"р.\"", 45_285.0, "2023р."),
        ] {
            assert_eq!(f(code, v), want, "{code} {v}");
        }
        let uk = Locale::uk();
        assert_eq!(Format::new("d mmmm yyyy").number(45_285.0, false, &uk).text, "25 грудня 2023");
        assert_eq!(Format::new("mmmm yyyy").number(45_285.0, false, &uk).text, "грудень 2023");
        assert_eq!(Format::builtin(14).number(45_285.0, false, &uk).text, "25.12.2023");
        assert_eq!(Format::builtin(22).number(45_285.25, false, &uk).text, "25.12.2023 6:00");
        assert_eq!(Format::builtin(14).number(43_823.0, true, &uk).text, "25.12.2023");
        assert!(Format::builtin(14).number(-1.0, false, &uk).bad);
    }

    #[test]
    fn texts() {
        assert_eq!(Format::new("@").text("а").text, "а");
        assert_eq!(Format::new("0;-0;0;\"<\"@\">\"").text("а").text, "<а>");
        assert_eq!(Format::new("0.00").text("а").text, "а");
        assert_eq!(Format::new("@").number(5.5, false, &Locale::default()).text, "5.5");
    }

    #[test]
    fn strange_formats() {
        let l = Locale::uk();
        for code in ["", "\"", "\\", "[", "[$", "_", "*", "E+", "0E+", "//", "?/", "/?", ".", ",", ",,,0", "0.0.0", "yyyyyyyyyyyyyyyy", "[hhhhhhhhhhhhhhhhhh]", "ї;ґ;;;;", "@@@", "0/0/0", "% %", "General General", "AM/PM", "ss.000000", "[>]0", "[<=x]0;0"] {
            for v in [0.0, -1.0, 1e-300, 1e300, 0.5, -1e15, 2_958_465.999_999_9, f64::NAN] {
                Format::new(code).number(v, false, &l);
                Format::new(code).number(v, true, &l);
            }
            Format::new(code).text("ї");
        }
        for id in 0..70 {
            Format::builtin(id).number(1234.5, false, &l);
        }
    }
}
