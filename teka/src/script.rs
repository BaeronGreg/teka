//! Сценарії власних кнопок: якщо «Програма» починається з «@», це список команд «Теки»,
//! по одній у рядку (порожні рядки й «#…» пропускаються):
//!
//! ```text
//! @go D:\Фото            перейти (у активній панелі)
//! @newtab C:\            нова вкладка (без шляху — копія поточної)
//! @pane left|right|other активувати панель
//! @select *.jpg; *.png   виділити за шаблоном   (@deselect — зняти, @selectall, @clear)
//! @copyto D:\Архів       копіювати вибране      (@moveto — перемістити; {other} — тека іншої панелі)
//! @filter *.txt          фільтр списку (порожньо — прибрати)
//! @run notepad.exe {path} запустити програму з підстановками
//! @status Готово         повідомлення в рядку стану
//! @refresh, @new_folder… будь-яка команда з keys::COMMANDS
//! ```
//! @set ім'я = значення   змінна; використання — {$ім'я}
//! @if умова … @else … @endif   умови (можна вкладати): selected, !selected, exists ШЛЯХ, ext jpg,png,
//!                        pane left|right, {$x} == значення, {$x} != значення
//! @confirm Текст         питання «Так/Ні»; «Ні» — зупинити сценарій
//! @foreach … @next       повторити для кожного виділеного (0.29): {item}, {item_name}, {=вираз} — про поточний
//! @selectwhere вираз     виділити файли, для яких вираз істинний (мова власних стовпців, `evalcol`)
//! @rename нова назва     перейменувати поточний елемент (у @foreach) або елемент під курсором
//! @if =вираз             умова-вираз: @if =розмір > 1048576
//! ```
//! Підстановки: {path} (вибрані, у лапках), {name}, {dir} (тека активної панелі), {other} (тека іншої панелі), {$змінна},
//! {item}/{item_name} (поточний у @foreach), {=вираз} — значення виразу для поточного елемента або елемента під курсором.

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Go(String),
    NewTab(String),
    Pane(Side),
    Select(String, bool),
    SelectAll,
    Clear,
    Transfer(String, bool),
    Filter(String),
    Run(String, String),
    Status(String),
    Cmd(&'static str),
    Set(String, String),
    If(String),
    Else,
    EndIf,
    Confirm(String),
    /// Цикл по виділених (0.29): тіло — до `Next`.
    ForEach,
    Next,
    /// Поточний елемент циклу (вставляється під час виконання, у сценарії не пишеться).
    Item(std::path::PathBuf),
    SelectWhere(String),
    Rename(String),
    /// Кроки сценаріїв Rhai (0.30) — з готовими шляхами, без підстановок.
    SelectPaths(Vec<std::path::PathBuf>),
    TransferPaths(Vec<std::path::PathBuf>, std::path::PathBuf, bool),
    RenamePath(std::path::PathBuf, String),
    Recycle(Vec<std::path::PathBuf>),
    MkDir(std::path::PathBuf),
}

/// Ідентифікатор команди «Теки» (`keys::COMMANDS`) у вигляді `&'static str`.
pub fn command_id(id: &str) -> Option<&'static str> {
    crate::keys::COMMANDS.iter().find(|c| c.0.eq_ignore_ascii_case(id.trim())).map(|c| c.0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side {
    Left,
    Right,
    Other,
}

/// Чи є текст «Програми» сценарієм.
pub fn is_script(program: &str) -> bool {
    program.trim_start().starts_with('@')
}

/// Розібрати сценарій. Помилка — з номером рядка.
pub fn parse(src: &str) -> Result<Vec<Step>, String> {
    let mut v = Vec::new();
    let mut depth = 0usize;
    let mut loops = 0usize;
    for (n, line) in src.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        let line = line.strip_prefix('@').unwrap_or(line);
        let (cmd, arg) = match line.split_once(char::is_whitespace) {
            Some((c, a)) => (c, a.trim().to_string()),
            None => (line, String::new()),
        };
        let need = |a: &String| if a.is_empty() { Err(format!("Рядок {}: «@{cmd}» потребує аргументу", n + 1)) } else { Ok(()) };
        let step = match cmd.to_lowercase().as_str() {
            "go" | "cd" => {
                need(&arg)?;
                Step::Go(arg)
            }
            "newtab" => Step::NewTab(arg),
            "pane" => Step::Pane(match arg.to_lowercase().as_str() {
                "left" | "ліва" => Side::Left,
                "right" | "права" => Side::Right,
                "other" | "інша" | "" => Side::Other,
                _ => return Err(format!("Рядок {}: @pane left / right / other", n + 1)),
            }),
            "select" => {
                need(&arg)?;
                Step::Select(arg, false)
            }
            "deselect" => {
                need(&arg)?;
                Step::Select(arg, true)
            }
            "selectall" => Step::SelectAll,
            "clear" => Step::Clear,
            "copyto" => {
                need(&arg)?;
                Step::Transfer(arg, false)
            }
            "moveto" => {
                need(&arg)?;
                Step::Transfer(arg, true)
            }
            "filter" => Step::Filter(arg),
            "run" => {
                need(&arg)?;
                let (prog, args) = split_program(&arg);
                Step::Run(prog, args)
            }
            "status" => Step::Status(arg),
            "set" => {
                let (k, v) = arg.split_once('=').ok_or_else(|| format!("Рядок {}: @set ім'я = значення", n + 1))?;
                Step::Set(k.trim().trim_start_matches('$').to_string(), v.trim().to_string())
            }
            "if" => {
                need(&arg)?;
                depth += 1;
                Step::If(arg)
            }
            "else" => {
                if depth == 0 {
                    return Err(format!("Рядок {}: @else без @if", n + 1));
                }
                Step::Else
            }
            "endif" => {
                if depth == 0 {
                    return Err(format!("Рядок {}: @endif без @if", n + 1));
                }
                depth -= 1;
                Step::EndIf
            }
            "confirm" => Step::Confirm(arg),
            "foreach" | "для_кожного" => {
                if loops > 0 {
                    return Err(format!("Рядок {}: вкладені @foreach не підтримуються", n + 1));
                }
                loops += 1;
                Step::ForEach
            }
            "next" | "далі" => {
                if loops == 0 {
                    return Err(format!("Рядок {}: @next без @foreach", n + 1));
                }
                loops -= 1;
                Step::Next
            }
            "selectwhere" | "виділити_де" => {
                need(&arg)?;
                // вираз із підстановками перевіряється вже під час виконання
                if !arg.contains('{') {
                    crate::evalcol::compile(&arg).map_err(|e| format!("Рядок {}: {e}", n + 1))?;
                }
                Step::SelectWhere(arg)
            }
            "rename" | "перейменувати" => {
                need(&arg)?;
                Step::Rename(arg)
            }
            other => match command_id(other) {
                Some(c) => Step::Cmd(c),
                None => return Err(format!("Рядок {}: невідома команда «@{other}»", n + 1)),
            },
        };
        v.push(step);
    }
    if v.is_empty() {
        return Err("Сценарій порожній".into());
    }
    if depth > 0 {
        return Err("Не закрито @if (немає @endif)".into());
    }
    if loops > 0 {
        return Err("Не закрито @foreach (немає @next)".into());
    }
    Ok(v)
}

/// Замінити кожне «{=вираз}» результатом `f` (помилка — «⚠ текст»). Дужки всередині виразу
/// враховуються: `{=якщо(тека, "{", "}")}` не обривається на першій «}».
pub fn expand_exprs(s: &str, f: &mut dyn FnMut(&str) -> Result<String, String>) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("{=") {
        out.push_str(&rest[..i]);
        let body = &rest[i + 2..];
        let (mut depth, mut quote, mut end) = (0i32, None::<char>, None);
        for (k, c) in body.char_indices() {
            match (quote, c) {
                (Some(q), _) if c == q => quote = None,
                (Some(_), _) => {}
                (None, '"' | '\'') => quote = Some(c),
                (None, '(') => depth += 1,
                (None, ')') => depth -= 1,
                (None, '}') if depth <= 0 => {
                    end = Some(k);
                    break;
                }
                _ => {}
            }
        }
        let Some(e) = end else {
            out.push_str(&rest[i..]);
            return out;
        };
        out.push_str(&f(&body[..e]).unwrap_or_else(|m| format!("⚠ {m}")));
        rest = &body[e + 1..];
    }
    out.push_str(rest);
    out
}

/// «"C:\Program Files\x.exe" -a b» → (програма, аргументи).
fn split_program(s: &str) -> (String, String) {
    let s = s.trim();
    if let Some(rest) = s.strip_prefix('"') {
        if let Some((p, a)) = rest.split_once('"') {
            return (p.to_string(), a.trim().to_string());
        }
    }
    match s.split_once(char::is_whitespace) {
        Some((p, a)) => (p.to_string(), a.trim().to_string()),
        None => (s.to_string(), String::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses() {
        let s = "@go D:\\Фото\n# коментар\n\n@select *.jpg; *.png\n@copyto {other}\n@run \"C:\\Program Files\\x.exe\" -a {path}\n@refresh\npane other";
        let v = parse(s).unwrap();
        assert_eq!(
            v,
            vec![
                Step::Go("D:\\Фото".into()),
                Step::Select("*.jpg; *.png".into(), false),
                Step::Transfer("{other}".into(), false),
                Step::Run("C:\\Program Files\\x.exe".into(), "-a {path}".into()),
                Step::Cmd("refresh"),
                Step::Pane(Side::Other),
            ]
        );
        assert!(parse("@go").is_err());
        assert!(parse("@нема").unwrap_err().contains("Рядок 1"));
        assert!(is_script(" @go C:\\") && !is_script("notepad.exe"));
    }

    #[test]
    fn conditions() {
        let v = parse("@set x = 5\n@if {$x} == 5\n@status так\n@else\n@status ні\n@endif").unwrap();
        assert_eq!(v[0], Step::Set("x".into(), "5".into()));
        assert_eq!(v[1], Step::If("{$x} == 5".into()));
        assert!(parse("@if selected\n@go C:\\").is_err());
        assert!(parse("@endif").is_err());
    }

    #[test]
    fn loops_and_exprs() {
        let v = parse("@foreach\n@rename {=великі(основа)}.{=розширення}\n@next\n@selectwhere розмір > 1024\n@if =тека\n@endif").unwrap();
        assert_eq!(v[0], Step::ForEach);
        assert_eq!(v[1], Step::Rename("{=великі(основа)}.{=розширення}".into()));
        assert_eq!(v[2], Step::Next);
        assert_eq!(v[3], Step::SelectWhere("розмір > 1024".into()));
        assert!(parse("@foreach\n@status x").unwrap_err().contains("@next"));
        assert!(parse("@next").is_err());
        assert!(parse("@selectwhere розмір >").unwrap_err().contains("Рядок 1"));
        // підстановки {=…}
        assert_eq!(expand_exprs("a {=1+2} b {=\"x\" + \"y\"}", &mut |e| crate::evalcol::compile(e).map(|c| c.eval_blank().text())), "a 3 b xy");
        assert_eq!(expand_exprs("{=1+}", &mut |e| crate::evalcol::compile(e).map(|c| c.eval_blank().text())), "⚠ Вираз обірвано");
    }
}
