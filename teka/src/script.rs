//! Scripts of custom buttons: if the “Program” starts with “@”, it is a list of Teka commands, one per line (empty
//! lines and “#…” are skipped):
//!
//! ```text
//! @go D:\Photos          go there (in the active pane)
//! @newtab C:\            a new tab (without a path — a copy of the current one)
//! @pane left|right|other activate a pane
//! @select *.jpg; *.png   select by pattern (@deselect — deselect, @selectall, @clear)
//! @copyto D:\Archive     copy the selection (@moveto — move; {other} — the other pane's folder)
//! @filter *.txt          filter the list (empty — remove the filter)
//! @run notepad.exe {path} run a program with substitutions
//! @status Done           a message in the status bar
//! @refresh, @new_folder… any command from keys::COMMANDS
//! @set name = value      a variable; use it as {$name}
//! @if condition … @else … @endif conditions (can be nested): selected, !selected, exists PATH,
//! ext jpg,png, pane left|right, {$x} == value, {$x} != value
//! @confirm Text          a “Yes/No” question; “No” stops the script
//! @foreach … @next       repeat for every selected item (0.29): {item}, {item_name}, {=expression}
//! @selectwhere expression select the files for which the expression is true (the language of `evalcol`)
//! @rename new name       rename the current item (in @foreach) or the item under the cursor
//! @if =expression        a condition as an expression: @if =розмір > 1048576
//! ```
//!
//! Substitutions: {path} (the selected ones, in quotes), {name}, {dir} (the active pane's folder), {other} (the
//! other pane's folder), {$variable}, {item}/{item_name} (the current one in @foreach), {=expression} — the value of
//! an expression for the current item or the item under the cursor.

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
    /// A loop over the selected items (0.29): the body goes up to `Next`.
    ForEach,
    Next,
    /// The current item of the loop (inserted at run time, not written in a script).
    Item(std::path::PathBuf),
    SelectWhere(String),
    Rename(String),
    /// Steps of Rhai scripts (0.30) — with ready paths, without substitutions.
    SelectPaths(Vec<std::path::PathBuf>),
    TransferPaths(Vec<std::path::PathBuf>, std::path::PathBuf, bool),
    RenamePath(std::path::PathBuf, String),
    Recycle(Vec<std::path::PathBuf>),
    MkDir(std::path::PathBuf),
}

/// Id of a Teka command (`keys::COMMANDS`) as a `&'static str`.
pub fn command_id(id: &str) -> Option<&'static str> {
    crate::keys::COMMANDS.iter().find(|c| c.0.eq_ignore_ascii_case(id.trim())).map(|c| c.0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side {
    Left,
    Right,
    Other,
}

/// Whether the text of the “Program” is a script.
pub fn is_script(program: &str) -> bool {
    program.trim_start().starts_with('@')
}

/// Parse a script. An error comes with the line number.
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
        let need = |a: &String| if a.is_empty() { Err(crate::tr!("Рядок {}: «@{cmd}» потребує аргументу", n + 1, cmd)) } else { Ok(()) };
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
                _ => return Err(crate::tr!("Рядок {}: @pane left / right / other", n + 1)),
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
                let (k, v) = arg.split_once('=').ok_or_else(|| crate::tr!("Рядок {}: @set ім'я = значення", n + 1))?;
                Step::Set(k.trim().trim_start_matches('$').to_string(), v.trim().to_string())
            }
            "if" => {
                need(&arg)?;
                depth += 1;
                Step::If(arg)
            }
            "else" => {
                if depth == 0 {
                    return Err(crate::tr!("Рядок {}: @else без @if", n + 1));
                }
                Step::Else
            }
            "endif" => {
                if depth == 0 {
                    return Err(crate::tr!("Рядок {}: @endif без @if", n + 1));
                }
                depth -= 1;
                Step::EndIf
            }
            "confirm" => Step::Confirm(arg),
            "foreach" | "для_кожного" => {
                if loops > 0 {
                    return Err(crate::tr!("Рядок {}: вкладені @foreach не підтримуються", n + 1));
                }
                loops += 1;
                Step::ForEach
            }
            "next" | "далі" => {
                if loops == 0 {
                    return Err(crate::tr!("Рядок {}: @next без @foreach", n + 1));
                }
                loops -= 1;
                Step::Next
            }
            "selectwhere" | "виділити_де" => {
                need(&arg)?;
                // an expression with substitutions is checked only at run time
                if !arg.contains('{') {
                    crate::evalcol::compile(&arg).map_err(|e| crate::tr!("Рядок {}: {e}", n + 1, e))?;
                }
                Step::SelectWhere(arg)
            }
            "rename" | "перейменувати" => {
                need(&arg)?;
                Step::Rename(arg)
            }
            other => match command_id(other) {
                Some(c) => Step::Cmd(c),
                None => return Err(crate::tr!("Рядок {}: невідома команда «@{other}»", n + 1, other)),
            },
        };
        v.push(step);
    }
    if v.is_empty() {
        return Err(crate::i18n::t("Сценарій порожній").into());
    }
    if depth > 0 {
        return Err(crate::i18n::t("Не закрито @if (немає @endif)").into());
    }
    if loops > 0 {
        return Err(crate::i18n::t("Не закрито @foreach (немає @next)").into());
    }
    Ok(v)
}

/// Replace every “{=expression}” with the result of `f` (an error — “⚠ text”). Braces inside the expression are
/// taken into account: `{=якщо(тека, "{", "}")}` does not end at the first “}”.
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

/// “"C:\Program Files\x.exe" -a b” → (program, arguments).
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
        // substitutions {=…}
        assert_eq!(expand_exprs("a {=1+2} b {=\"x\" + \"y\"}", &mut |e| crate::evalcol::compile(e).map(|c| c.eval_blank().text())), "a 3 b xy");
        assert_eq!(expand_exprs("{=1+}", &mut |e| crate::evalcol::compile(e).map(|c| c.eval_blank().text())), "⚠ Вираз обірвано");
    }
}
