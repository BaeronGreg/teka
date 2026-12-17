//! Вкладки й панелі: розташування, історія, вміст, формат, групи, виділення.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::format::{FmtSource, FolderFormat, GroupKey};
use crate::model::{group_of, list_dir, sort_entries, Entry, SortKey, TypeNames};
use crate::search::SearchSpec;

#[derive(Clone, PartialEq, Debug)]
pub enum Loc {
    ThisPc,
    Dir(PathBuf),
    /// Результати пошуку (умови, номер пошуку); також «плоский вигляд» теки.
    Search(Box<SearchSpec>, u64),
    /// Колекція файлів (назва).
    Collection(String),
    /// Тека всередині ZIP-архіву: (файл архіву, внутрішній шлях «a/b», порожній — корінь).
    Archive(PathBuf, String),
    /// Тека на FTP-сервері: (адреса сервера без пароля «ftp://user@host:port», шлях «/a/b»).
    Ftp(String, String),
    /// Кошик Windows (усі локальні диски), див. recycle.rs.
    Recycle,
    /// Мережа: `None` — комп'ютери, `Some("\\\\сервер")` — спільні теки сервера (network.rs).
    Network(Option<String>),
}

/// Префікс повідомлення запущеній «Теці»: відкрити архів (`Teka.exe --archive`).
pub const ARCHIVE_MSG: &str = "archive:";

impl Loc {
    pub fn title(&self) -> String {
        match self {
            Loc::ThisPc => crate::i18n::t("Цей ПК").into(),
            Loc::Dir(p) => match p.file_name() {
                Some(n) => crate::icons::shown_name(p, None, &n.to_string_lossy()).into_owned(),
                None => p.to_string_lossy().trim_end_matches('\\').to_string(),
            },
                        Loc::Search(s, _) => s.title(),
            Loc::Collection(n) => n.clone(),
            Loc::Archive(z, inner) => match inner.rsplit('/').next().filter(|s| !s.is_empty()) {
                Some(last) => last.to_string(),
                None => z.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            },
            Loc::Ftp(b, p) => match p.rsplit('/').next().filter(|s| !s.is_empty()) {
                Some(last) => last.to_string(),
                None => crate::ftp::strip_scheme(b).rsplit('@').next().unwrap_or(b).to_string(),
            },
            Loc::Recycle => crate::i18n::t("Кошик").into(),
            Loc::Network(None) => crate::i18n::t("Мережа").into(),
            Loc::Network(Some(s)) => s.trim_start_matches('\\').to_string(),
        }
    }
    pub fn parent(&self) -> Option<Loc> {
        match self {
            Loc::ThisPc => None,
            // корінь спільної теки \\сервер\тека → спільні теки сервера
            Loc::Dir(p) if crate::network::share_server(p).is_some() => Some(Loc::Network(crate::network::share_server(p))),
            Loc::Dir(p) => Some(p.parent().map_or(Loc::ThisPc, |x| Loc::Dir(x.to_path_buf()))),
            Loc::Search(s, _) => Some(Loc::Dir(s.root.clone())),
            Loc::Collection(_) => None,
            Loc::Archive(z, inner) if inner.is_empty() => z.parent().map(|p| Loc::Dir(p.to_path_buf())),
            Loc::Archive(z, inner) => Some(Loc::Archive(z.clone(), inner.rsplit_once('/').map(|(a, _)| a.to_string()).unwrap_or_default())),
            Loc::Ftp(_, p) if p == "/" => None,
            Loc::Ftp(b, p) => Some(Loc::Ftp(b.clone(), p.rsplit_once('/').map(|(a, _)| a).filter(|a| !a.is_empty()).unwrap_or("/").to_string())),
            Loc::Recycle | Loc::Network(None) => None,
            Loc::Network(Some(_)) => Some(Loc::Network(None)),
        }
    }
    pub fn dir(&self) -> Option<&Path> {
        match self {
            Loc::Dir(p) => Some(p),
            _ => None,
        }
    }
    pub fn is_search(&self) -> bool {
        matches!(self, Loc::Search(..))
    }
    /// Віртуальна панель (пошук, плоский вигляд, колекція): немає «поточної теки».
    pub fn is_virtual(&self) -> bool {
        matches!(self, Loc::Search(..) | Loc::Collection(_) | Loc::Archive(..) | Loc::Ftp(..) | Loc::Recycle | Loc::Network(_))
    }
    /// Повний шлях для підказки / рядка шляху.
    pub fn full(&self) -> String {
        match self {
            Loc::ThisPc => crate::i18n::t("Цей ПК").into(),
            Loc::Dir(d) => d.to_string_lossy().into_owned(),
            Loc::Search(s, _) => crate::tr!("Пошук {} у {}", s.title(), s.root.display()),
            Loc::Collection(n) => crate::tr!("Колекція «{n}»", n),
            Loc::Archive(z, inner) => crate::tr!("Архів {}  {}", z.display(), inner),
            Loc::Ftp(b, p) => format!("{b}{p}"),
            Loc::Recycle => crate::i18n::t("Кошик").into(),
            Loc::Network(None) => crate::i18n::t("Мережа").into(),
            Loc::Network(Some(s)) => s.clone(),
        }
    }
    /// У налаштування пошук зберігається як тека, де шукали.
    pub fn to_config(&self) -> String {
        match self {
            Loc::ThisPc => String::new(),
            Loc::Dir(p) => p.to_string_lossy().into_owned(),
            Loc::Search(s, _) => s.root.to_string_lossy().into_owned(),
            Loc::Collection(n) => format!("collection:{n}"),
            Loc::Archive(z, _) => z.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
            Loc::Ftp(b, p) => format!("{b}{p}"),
            Loc::Recycle => "recycle:".into(),
            Loc::Network(s) => format!("network:{}", s.as_deref().unwrap_or("")),
        }
    }
    /// Місце ззовні, що не є текою на диску: архів (`ARCHIVE_MSG`) або значок робочого столу.
    /// Значок робочого столу, відкритий оболонкою: «::{CLSID}» (`system::SHELL_ICONS`).
    pub fn from_shell(s: &str) -> Option<Loc> {
        if let Some(z) = s.trim().strip_prefix(ARCHIVE_MSG) {
            return Some(Loc::Archive(PathBuf::from(z), String::new()));
        }
        let id = s.trim().strip_prefix("::")?;
        match crate::system::SHELL_ICONS.iter().position(|c| c.eq_ignore_ascii_case(id))? {
            0 => Some(Loc::ThisPc),
            1 => Some(Loc::Recycle),
            _ => Some(Loc::Network(None)),
        }
    }

    pub fn from_config(s: &str) -> Loc {
        if let Some(n) = s.strip_prefix("collection:") {
            return Loc::Collection(n.to_string());
        }
        if s == "recycle:" {
            return Loc::Recycle;
        }
        if let Some(n) = s.strip_prefix("network:") {
            return Loc::Network((!n.is_empty()).then(|| n.to_string()));
        }
        if let Some((site, path, _)) = crate::ftp::parse(s) {
            return Loc::Ftp(site.base, path);
        }
        // мережеву теку й теку сплячого диска не перевіряти: список однаково читається у фоні
        if s.is_empty() || !crate::win::is_dir_quick(Path::new(s)).unwrap_or(true) {
            Loc::ThisPc
        } else {
            Loc::Dir(PathBuf::from(s))
        }
    }
}

/// Рядок відображення: заголовок групи або елемент (індекс у `entries`).
#[derive(Clone, Debug)]
pub enum Row {
    Group { label: String, count: usize, open: bool },
    Item(usize),
}

/// Стан пошуку для вкладки результатів.
#[derive(Clone, Default)]
pub struct SearchInfo {
    pub running: bool,
    pub dirs: u64,
    pub error: Option<String>,
}

/// Перейменування прямо в списку.
pub struct InlineRename {
    pub path: PathBuf,
    pub text: String,
    pub first: bool,
}

static NEXT_UID: AtomicU64 = AtomicU64::new(1);

pub struct Tab {
    pub uid: u64,
    pub loc: Loc,
    /// Закріплена вкладка (🔒): перехід в іншу теку відкриває нову вкладку.
    pub locked: bool,
    /// Власний підпис вкладки (порожньо — назва теки).
    pub label: String,
    /// Колір вкладки: 0 — без кольору, інакше номер у `tools::LABELS` + 1.
    pub color: u8,
    /// Стос вкладок (0.46.30): 0 — поза стосом. Вкладки стосу стоять поруч (`Pane::normalize_stacks`).
    pub stack: u32,
    /// Повільний подвійний клік: (файл, коли клацнули) — через паузу почнеться перейменування.
    pub slow_rename: Option<(PathBuf, std::time::Instant)>,
    pub back: Vec<Loc>,
    /// Найглибша тека, у якій побували: поки переходимо вгору її шляхом, решта шляху
    /// показується в рядку шляху сірим і по ній можна клацнути.
    pub trail: Option<PathBuf>,
    pub fwd: Vec<Loc>,
    pub entries: Vec<Entry>,
    /// Видимі елементи (індекси `entries`) у порядку показу — без згорнутих груп.
    pub view: Vec<usize>,
    /// Рядки для відображення (заголовки груп + елементи).
    pub rows: Vec<Row>,
    pub collapsed: HashSet<String>,
    pub error: Option<String>,
    pub selected: HashSet<PathBuf>,
    pub cursor: Option<PathBuf>,
    pub anchor: Option<PathBuf>,
    pub filter: String,
    /// Поточний формат (сортування, стовпці, групи, вигляд).
    pub fmt: FolderFormat,
    pub fmt_src: FmtSource,
    /// Власний формат вкладки для тек без збереженого формату.
    pub sticky: FolderFormat,
    /// Формат треба підібрати заново (після переходу в іншу теку).
    pub fmt_pending: bool,
    pub loaded: bool,
    pub scroll_to_cursor: bool,
    pub path_edit: Option<String>,
    pub focus_path_edit: bool,
    pub rename: Option<InlineRename>,
    /// Кількість стовпців сітки мініатюр (для стрілок ←→↑↓), оновлюється під час малювання.
    pub grid_cols: usize,
    pub search: Option<SearchInfo>,
    /// Теки, розгорнуті прямо в списку.
    pub expanded: HashSet<PathBuf>,
    /// Ручний порядок назв у теці (для `SortKey::Manual`).
    pub manual: Vec<String>,
    /// Мережева тека: список, прочитаний у фоні (`App::poll_net`), який забере наступний `load`.
    pub net_ready: Option<Result<Vec<Entry>, String>>,
    /// Чи показано вже список цієї мережевої теки (тоді під час перечитування він лишається на екрані).
    pub net_shown: bool,
    /// Тека змінилася сама (подія стеження), а не через дію користувача: перечитати можна у фоні.
    pub quiet: bool,
    /// Мітки з потоків NTFS уже прочитав фоновий потік (у `Entry::label`).
    pub labels_ready: bool,
}

impl Tab {
    pub fn new(loc: Loc, fmt: FolderFormat) -> Self {
        let trail = loc.dir().map(Path::to_path_buf);
        Tab {
            uid: NEXT_UID.fetch_add(1, Ordering::Relaxed),
            loc,
            locked: false,
            label: String::new(),
            color: 0,
            stack: 0,
            slow_rename: None,
            back: Vec::new(),
            fwd: Vec::new(),
            trail,
            entries: Vec::new(),
            view: Vec::new(),
            rows: Vec::new(),
            collapsed: HashSet::new(),
            error: None,
            selected: HashSet::new(),
            cursor: None,
            anchor: None,
            filter: String::new(),
            sticky: fmt.clone(),
            fmt,
            fmt_src: FmtSource::Tab,
            fmt_pending: true,
            loaded: false,
            scroll_to_cursor: false,
            path_edit: None,
            focus_path_edit: false,
            rename: None,
            grid_cols: 1,
            search: None,
            expanded: HashSet::new(),
            manual: Vec::new(),
            net_ready: None,
            net_shown: false,
            quiet: false,
            labels_ready: false,
        }
    }

    pub fn meta(&self) -> crate::config::TabMeta {
        crate::config::TabMeta { label: self.label.clone(), color: self.color, locked: self.locked, stack: self.stack }
    }

    pub fn set_meta(&mut self, m: &crate::config::TabMeta) {
        self.label = m.label.clone();
        self.color = m.color;
        self.locked = m.locked;
        self.stack = m.stack;
    }

    fn reset(&mut self) {
        self.selected.clear();
        self.cursor = None;
        self.anchor = None;
        self.filter.clear();
        self.loaded = false;
        self.path_edit = None;
        self.rename = None;
        self.collapsed.clear();
        self.expanded.clear();
        self.fmt_pending = true;
        self.net_ready = None;
        self.net_shown = false;
        self.quiet = false;
    }

    /// Оновити «слід»: нова тека поза ним — новий слід; тека на шляху сліду (або «Цей ПК») — слід лишається.
    fn update_trail(&mut self) {
        match &self.loc {
            Loc::Dir(p) => {
                if !self.trail.as_ref().is_some_and(|t| t.starts_with(p)) {
                    self.trail = Some(p.clone());
                }
            }
            Loc::ThisPc => {}
            _ => self.trail = None,
        }
    }

    pub fn navigate(&mut self, loc: Loc) {
        // \\сервер — не тека, а перелік його спільних тек
        let loc = match loc {
            Loc::Dir(p) if crate::network::is_server_root(&p) => Loc::Network(Some(p.to_string_lossy().trim_end_matches('\\').to_string())),
            l => l,
        };
        if loc != self.loc {
            let old = std::mem::replace(&mut self.loc, loc);
            self.back.push(old);
            self.fwd.clear();
        }
        self.update_trail();
        self.reset();
    }

    pub fn go_back(&mut self) {
        if let Some(l) = self.back.pop() {
            let old = std::mem::replace(&mut self.loc, l);
            self.fwd.push(old.clone());
            self.update_trail();
            self.reset();
            self.focus_on(old);
        }
    }

    pub fn go_fwd(&mut self) {
        if let Some(l) = self.fwd.pop() {
            let old = std::mem::replace(&mut self.loc, l);
            self.back.push(old);
            self.update_trail();
            self.reset();
        }
    }

    pub fn go_up(&mut self) {
        if let Some(p) = self.loc.parent() {
            let from = self.loc.clone();
            self.navigate(p);
            self.focus_on(from);
        }
    }

    /// Поставити курсор на теку, з якої щойно вийшли.
    fn focus_on(&mut self, from: Loc) {
        if let Loc::Dir(fp) = from {
            if self.loc.dir().is_some_and(|d| fp.parent() == Some(d)) || self.loc == Loc::ThisPc {
                self.selected.insert(fp.clone());
                self.cursor = Some(fp.clone());
                self.anchor = Some(fp);
                self.scroll_to_cursor = true;
            }
        }
    }

    pub fn load(&mut self, show_hidden: bool, types: &mut TypeNames) {
        self.loaded = true;
        self.quiet = false;
        match &self.loc {
            Loc::ThisPc => {
                self.entries.clear();
                self.error = None;
            }
            // результати пошуку наповнює App::poll_searches
            // вміст наповнює App (пошук, колекція, архів)
            Loc::Search(..) | Loc::Collection(_) | Loc::Archive(..) | Loc::Ftp(..) | Loc::Recycle | Loc::Network(_) => self.error = None,
            Loc::Dir(p) => {
                let net = self.net_ready.take();
                self.net_shown = matches!(net, Some(Ok(_)));
                self.labels_ready = false; // мітки з потоків NTFS дочитуються у фоні (0.46.3)
                let res = net.unwrap_or_else(|| {
                    list_dir(p, show_hidden, types).map_err(|e| crate::model::io_err(&e)).map(|mut v| {
                        crate::model::list_expanded(&mut v, &self.expanded, show_hidden, types);
                        v
                    })
                });
                match res {
                    Ok(v) => {
                        self.entries = v;
                        self.error = None;
                    }
                    Err(e) => {
                        self.entries.clear();
                        self.error = Some(e);
                    }
                }
            }
        }
        if let Loc::Dir(_) = self.loc {
            let names: HashSet<&PathBuf> = self.entries.iter().map(|e| &e.path).collect();
            self.selected.retain(|p| names.contains(p));
            if self.cursor.as_ref().is_some_and(|c| !names.contains(c)) {
                self.cursor = None;
            }
        }
        self.resort();
    }

    pub fn toggle_expand(&mut self, p: &Path) {
        if !self.expanded.remove(p) {
            self.expanded.insert(p.to_path_buf());
        } else {
            self.expanded.retain(|x| !x.starts_with(p));
        }
        self.loaded = false;
    }

    pub fn resort(&mut self) {
        // японські, китайські, корейські назви — підвантажити шрифт (0.46.7)
        for e in &self.entries {
            crate::cjk::note(&e.name);
        }
        sort_entries(&mut self.entries, self.fmt.sort, self.fmt.asc);
        if self.fmt.sort == SortKey::Manual {
            // ручний порядок: відомі назви — як перетягнуто, нові — у кінці (за назвою)
            let pos: HashMap<&str, usize> = self.manual.iter().enumerate().map(|(i, n)| (n.as_str(), i)).collect();
            let n = pos.len();
            let mut keyed: Vec<(usize, Entry)> = self.entries.drain(..).map(|e| (pos.get(e.name.as_str()).copied().unwrap_or(n), e)).collect();
            keyed.sort_by_key(|k| k.0);
            if !self.fmt.asc {
                keyed.reverse();
            }
            self.entries = keyed.into_iter().map(|k| k.1).collect();
        }
        self.refilter();
    }

    /// Ручне сортування: поставити `names` перед (або після) елемента `target` у поточному порядку показу.
    pub fn manual_move(&mut self, names: &[String], target: &str, after: bool) {
        let mut order: Vec<String> = self.view.iter().map(|&i| self.entries[i].name.clone()).collect();
        for e in &self.entries {
            if !order.contains(&e.name) {
                order.push(e.name.clone());
            }
        }
        if names.iter().any(|n| n == target) {
            return;
        }
        order.retain(|n| !names.contains(n));
        let at = order.iter().position(|n| n == target).map(|i| if after { i + 1 } else { i }).unwrap_or(order.len());
        for (k, n) in names.iter().enumerate() {
            order.insert(at + k, n.clone());
        }
        if !self.fmt.asc {
            order.reverse();
        }
        self.manual = order;
        self.resort();
    }

    /// Перебудувати `view` і `rows` з урахуванням фільтра й групування.
    pub fn refilter(&mut self) {
        let f = self.filter.to_lowercase();
        // розгорнуті теки: деревоподібний порядок (лише «Деталі» без групування й фільтра)
        let tree = !self.expanded.is_empty()
            && self.fmt.group == GroupKey::None
            && self.fmt.view == crate::format::ViewMode::Details
            && f.is_empty();
        if tree {
            if let Some(root) = self.loc.dir().map(Path::to_path_buf) {
                let mut kids: HashMap<PathBuf, Vec<usize>> = HashMap::new();
                for (i, e) in self.entries.iter().enumerate() {
                    if let Some(p) = e.path.parent() {
                        kids.entry(p.to_path_buf()).or_default().push(i);
                    }
                }
                let mut out = Vec::new();
                let mut stack: Vec<usize> = kids.get(&root).map(|v| v.iter().rev().copied().collect()).unwrap_or_default();
                while let Some(i) = stack.pop() {
                    out.push(i);
                    let e = &self.entries[i];
                    if e.is_dir && self.expanded.contains(&e.path) {
                        if let Some(v) = kids.get(&e.path) {
                            stack.extend(v.iter().rev());
                        }
                    }
                }
                self.rows = out.iter().map(|&i| Row::Item(i)).collect();
                self.view = out;
                return;
            }
        }
        let all_levels = !f.is_empty();
        let filtered: Vec<usize> = (0..self.entries.len())
            .filter(|&i| all_levels || self.entries[i].depth == 0)
            .filter(|&i| f.is_empty() || wildcard_contains(&self.entries[i].name.to_lowercase(), &f))
            .collect();
        if self.fmt.group == GroupKey::None {
            self.rows = filtered.iter().map(|&i| Row::Item(i)).collect();
            self.view = filtered;
            return;
        }
        let today = crate::win::local_day(std::time::SystemTime::now());
        let mut keyed: Vec<((u32, String), usize)> =
            filtered.into_iter().map(|i| (group_of(&self.entries[i], self.fmt.group, today), i)).collect();
        // стабільне сортування: усередині групи зберігається порядок сортування
        // назви груп — «природно» (600 × 400 раніше за 1076 × 226)
        keyed.sort_by(|a, b| a.0 .0.cmp(&b.0 .0).then_with(|| crate::win::cmp_logical(&crate::win::wide(&a.0 .1.to_lowercase()), &crate::win::wide(&b.0 .1.to_lowercase()))));
        self.rows.clear();
        self.view.clear();
        let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
        let mut i = 0;
        while i < keyed.len() {
            let label = keyed[i].0 .1.clone();
            let mut j = i;
            while j < keyed.len() && keyed[j].0 .1 == label {
                j += 1;
            }
            groups.push((label, keyed[i..j].iter().map(|k| k.1).collect()));
            i = j;
        }
        match self.fmt.group_order {
            1 => groups.reverse(),
            2 => groups.sort_by(|a, b| b.1.len().cmp(&a.1.len())),
            _ => {}
        }
        for (label, items) in groups {
            let open = !self.collapsed.contains(&label);
            self.rows.push(Row::Group { label, count: items.len(), open });
            if open {
                for k in items {
                    self.rows.push(Row::Item(k));
                    self.view.push(k);
                }
            }
        }
    }

    /// Розгорнути (true) або згорнути всі групи.
    pub fn set_all_groups(&mut self, open: bool) {
        self.collapsed.clear();
        if !open {
            let today = crate::win::local_day(std::time::SystemTime::now());
            for e in &self.entries {
                self.collapsed.insert(group_of(e, self.fmt.group, today).1);
            }
        }
        self.refilter();
    }

    pub fn toggle_group(&mut self, label: &str) {
        if !self.collapsed.remove(label) {
            self.collapsed.insert(label.to_string());
        }
        self.refilter();
    }

    pub fn view_paths(&self) -> impl Iterator<Item = &Entry> {
        self.view.iter().map(|&i| &self.entries[i])
    }

    /// Обрані шляхи в порядку показу; якщо нічого не обрано — елемент під курсором.
    pub fn selection(&self) -> Vec<PathBuf> {
        let v: Vec<PathBuf> = self.view_paths().filter(|e| self.selected.contains(&e.path)).map(|e| e.path.clone()).collect();
        if v.is_empty() {
            self.cursor
                .iter()
                .filter(|c| self.loc.is_virtual() || self.loc.dir().is_some_and(|d| c.starts_with(d)))
                .cloned()
                .collect()
        } else {
            v
        }
    }

    /// Елемент під курсором (якщо він у поточній теці).
    pub fn cursor_entry(&self) -> Option<&Entry> {
        let c = self.cursor.as_ref()?;
        self.entries.iter().find(|e| &e.path == c)
    }
}

/// Повний збіг з шаблоном `*`/`?` (без урахування регістру — передавати вже в нижньому).
pub fn wild_match(name: &str, pat: &str) -> bool {
    fn m(n: &[char], p: &[char]) -> bool {
        match p.first() {
            None => n.is_empty(),
            Some('*') => (0..=n.len()).any(|i| m(&n[i..], &p[1..])),
            Some('?') => !n.is_empty() && m(&n[1..], &p[1..]),
            Some(c) => n.first() == Some(c) && m(&n[1..], &p[1..]),
        }
    }
    let n: Vec<char> = name.chars().collect();
    let p: Vec<char> = pat.chars().collect();
    m(&n, &p)
}

/// Фільтр: з `*`/`?` — повний збіг, без них — входження підрядка.
fn wildcard_contains(name: &str, pat: &str) -> bool {
    if pat.contains(['*', '?']) {
        wild_match(name, pat)
    } else {
        name.contains(pat)
    }
}

/// Формат вкладки з результатами пошуку: зі стовпцем «Тека».
/// Текст у панелі, поки читається Кошик чи Мережа.
pub const READING: &str = "Читання…";

/// Напис, поки тека читається у фоні.
pub fn loading(dir: &Path) -> &'static str {
    if crate::win::is_net_path(dir) { crate::ftp::LOADING } else { READING }
}

/// Кошик: звідки й коли видалено; найновіші зверху.
pub fn recycle_format(mut f: FolderFormat) -> FolderFormat {
    f.cols = vec![SortKey::Name, SortKey::DeletedFrom, SortKey::Deleted, SortKey::Size, SortKey::Type];
    f.group = GroupKey::None;
    f.view = crate::format::ViewMode::Details;
    f.sort = SortKey::Deleted;
    f.asc = false;
    f
}

/// «Мережа»: розмірів і дат у комп'ютерів і пристроїв немає.
pub fn network_format(mut f: FolderFormat) -> FolderFormat {
    f.cols = vec![SortKey::Name, SortKey::Type];
    f.group = GroupKey::None;
    f.view = crate::format::ViewMode::Details;
    f.sort = SortKey::Name;
    f.asc = true;
    f
}

pub fn search_format(mut f: FolderFormat) -> FolderFormat {
    f.cols = vec![SortKey::Name, SortKey::Location, SortKey::Size, SortKey::Type, SortKey::Modified];
    f.group = GroupKey::None;
    f.view = crate::format::ViewMode::Details;
    f
}

pub struct Pane {
    pub tabs: Vec<Tab>,
    pub active: usize,
}

impl Pane {
    pub fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }
    pub fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    /// Стоси вкладок (0.46.30): після будь-якої зміни порядку вкладки стосу збираються за першою
    /// з них (порядок решти не змінюється), стос з однієї вкладки розпускається. Активна — та сама вкладка.
    pub fn normalize_stacks(&mut self) {
        if self.tabs.iter().all(|t| t.stack == 0) {
            return;
        }
        let uid = self.tabs.get(self.active).map(|t| t.uid);
        let mut rest: Vec<Option<Tab>> = std::mem::take(&mut self.tabs).into_iter().map(Some).collect();
        let mut out: Vec<Tab> = Vec::with_capacity(rest.len());
        let mut placed: Vec<u32> = Vec::new();
        for i in 0..rest.len() {
            let Some(t) = rest[i].take() else { continue };
            let s = t.stack;
            out.push(t);
            if s != 0 && !placed.contains(&s) {
                placed.push(s);
                for j in i + 1..rest.len() {
                    if rest[j].as_ref().is_some_and(|x| x.stack == s) {
                        out.extend(rest[j].take());
                    }
                }
            }
        }
        for k in 0..out.len() {
            let s = out[k].stack;
            if s != 0 && out.iter().filter(|t| t.stack == s).count() < 2 {
                out[k].stack = 0;
            }
        }
        self.tabs = out;
        if let Some(i) = uid.and_then(|u| self.tabs.iter().position(|t| t.uid == u)) {
            self.active = i;
        }
    }

    /// Межі стосу, у якому вкладка `i` (лише якщо вона в стосі).
    pub fn stack_range(&self, i: usize) -> Option<std::ops::Range<usize>> {
        let s = self.tabs.get(i)?.stack;
        if s == 0 {
            return None;
        }
        let mut a = i;
        while a > 0 && self.tabs[a - 1].stack == s {
            a -= 1;
        }
        let mut b = i + 1;
        while b < self.tabs.len() && self.tabs[b].stack == s {
            b += 1;
        }
        Some(a..b)
    }

    /// Номер для нового стосу в цій панелі.
    pub fn new_stack_id(&self) -> u32 {
        self.tabs.iter().map(|t| t.stack).max().unwrap_or(0) + 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stacks_stay_together() {
        let mk = |s: u32| {
            let mut t = Tab::new(Loc::ThisPc, FolderFormat::default());
            t.stack = s;
            t
        };
        // стос 1 розірвано звичайною вкладкою, стос 2 — з однієї вкладки
        let mut p = Pane { tabs: vec![mk(1), mk(0), mk(1), mk(2), mk(0)], active: 2 };
        let active_uid = p.tabs[2].uid;
        let plain = p.tabs[1].uid;
        p.normalize_stacks();
        assert_eq!(p.tabs.iter().map(|t| t.stack).collect::<Vec<_>>(), vec![1, 1, 0, 0, 0]);
        assert_eq!(p.tabs[p.active].uid, active_uid);
        assert_eq!(p.tabs[2].uid, plain);
        assert_eq!(p.stack_range(1), Some(0..2));
        assert_eq!(p.stack_range(2), None);
        assert_eq!(p.new_stack_id(), 2);
    }

    #[test]
    fn manual_order() {
        let base = std::env::temp_dir().join(format!("teka-manual-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        for f in ["a.txt", "b.txt", "c.txt", "d.txt"] {
            std::fs::write(base.join(f), "x").unwrap();
        }
        let mut t = Tab::new(Loc::Dir(base.clone()), FolderFormat::default());
        t.fmt.sort = SortKey::Manual;
        t.manual = vec!["c.txt".into(), "a.txt".into()];
        t.load(false, &mut TypeNames::default());
        let names = |t: &Tab| t.view.iter().map(|&i| t.entries[i].name.clone()).collect::<Vec<_>>();
        // відомі — як збережено, нові — в кінці
        assert_eq!(names(&t), ["c.txt", "a.txt", "b.txt", "d.txt"]);
        t.manual_move(&["d.txt".into(), "b.txt".into()], "c.txt", false);
        assert_eq!(names(&t), ["d.txt", "b.txt", "c.txt", "a.txt"]);
        t.manual_move(&["d.txt".into()], "a.txt", true);
        assert_eq!(names(&t), ["b.txt", "c.txt", "a.txt", "d.txt"]);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn grouping_and_collapse() {
        let base = std::env::temp_dir().join(format!("teka-group-{}", std::process::id()));
        std::fs::create_dir_all(base.join("тека")).unwrap();
        for f in ["a.txt", "b.txt", "c.jpg"] {
            std::fs::write(base.join(f), "x").unwrap();
        }
        let mut t = Tab::new(Loc::Dir(base.clone()), FolderFormat::default());
        t.fmt.group = GroupKey::Kind;
        t.load(false, &mut TypeNames::default());
        // «Теки» (1) + «Файли» (3)
        let groups: Vec<(String, usize)> = t
            .rows
            .iter()
            .filter_map(|r| match r {
                Row::Group { label, count, .. } => Some((label.clone(), *count)),
                _ => None,
            })
            .collect();
        assert_eq!(groups, vec![("Теки".to_string(), 1), ("Файли".to_string(), 3)]);
        assert_eq!(t.view.len(), 4);
        t.toggle_group("Файли");
        assert_eq!(t.view.len(), 1);
        t.filter = "*.txt".into();
        t.toggle_group("Файли");
        assert_eq!(t.view.len(), 2);
        // розгорнута тека: її вміст іде одразу після неї, з глибиною 1
        std::fs::write(base.join("тека").join("всередині.txt"), "x").unwrap();
        t.filter.clear();
        t.fmt.group = GroupKey::None;
        t.collapsed.clear();
        t.toggle_expand(&base.join("тека"));
        t.load(false, &mut TypeNames::default());
        let names: Vec<(String, u8)> = t.view_paths().map(|e| (e.name.clone(), e.depth)).collect();
        assert_eq!(names[0], ("тека".to_string(), 0));
        assert_eq!(names[1], ("всередині.txt".to_string(), 1));
        assert_eq!(names.len(), 5);
        std::fs::remove_dir_all(&base).unwrap();
    }
}

/// Порівняльне виділення між панелями.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CmpSel {
    /// Немає в іншій панелі (за назвою).
    Unique,
    /// Є в обох, але різні розмір або час зміни.
    Different,
    /// Новіші, ніж у іншій панелі.
    Newer,
    /// Однакові: та сама назва, розмір і час.
    Same,
}

/// Що виділити серед `a` відносно `b` (назви без урахування регістру; час — з допуском 2 с, як у FAT).
pub fn compare_select(a: &[&Entry], b: &[&Entry], mode: CmpSel) -> Vec<PathBuf> {
    let other: std::collections::HashMap<String, &Entry> = b.iter().map(|e| (e.name.to_lowercase(), *e)).collect();
    let secs = |e: &Entry| e.modified.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64);
    a.iter()
        .filter(|e| {
            let o = other.get(&e.name.to_lowercase());
            match (mode, o) {
                (CmpSel::Unique, o) => o.is_none(),
                (_, None) => false,
                (_, Some(o)) if o.is_dir != e.is_dir => mode == CmpSel::Different,
                // теки однакові за назвою; вміст не порівнюємо
                (CmpSel::Same, Some(o)) => e.is_dir || (e.size == o.size && secs(e).zip(secs(o)).is_some_and(|(x, y)| (x - y).abs() <= 2)),
                (_, Some(_)) if e.is_dir => false,
                (CmpSel::Different, Some(o)) => e.size != o.size || secs(e).zip(secs(o)).is_some_and(|(x, y)| (x - y).abs() > 2),
                (CmpSel::Newer, Some(o)) => secs(e).zip(secs(o)).is_some_and(|(x, y)| x - y > 2),
            }
        })
        .map(|e| e.path.clone())
        .collect()
}

/// Вбудовані псевдоніми тек: (назва, тека). Українські й англійські назви.
pub fn builtin_aliases() -> Vec<(&'static str, PathBuf)> {
    use crate::win::{folders as f, known_folder};
    let mut v = Vec::new();
    let mut add = |names: &[&'static str], p: Option<PathBuf>| {
        if let Some(p) = p {
            for n in names {
                v.push((*n, p.clone()));
            }
        }
    };
    add(&["home", "дім"], known_folder(&f::PROFILE));
    add(&["desktop", "стіл"], known_folder(&f::DESKTOP));
    add(&["downloads", "завантаження"], known_folder(&f::DOWNLOADS));
    add(&["documents", "документи"], known_folder(&f::DOCUMENTS));
    add(&["pictures", "зображення"], known_folder(&f::PICTURES));
    add(&["music", "музика"], known_folder(&f::MUSIC));
    add(&["videos", "відео"], known_folder(&f::VIDEOS));
    add(&["temp"], Some(std::env::temp_dir()));
    add(&["appdata"], std::env::var_os("APPDATA").map(PathBuf::from));
    v
}

/// «/назва\\решта» → шлях за псевдонімом (власні мають перевагу над вбудованими). None — не псевдонім.
pub fn resolve_alias(s: &str, own: &[(String, String)], builtin: &[(&str, PathBuf)]) -> Option<PathBuf> {
    let rest = s.strip_prefix('/')?;
    if rest.starts_with('/') {
        return None; // «//сервер» — не псевдонім
    }
    let (name, tail) = match rest.find(['\\', '/']) {
        Some(i) => (&rest[..i], rest[i + 1..].trim_start_matches(['\\', '/'])),
        None => (rest, ""),
    };
    let lname = name.to_lowercase();
    let base = own
        .iter()
        .find(|(n, _)| n.trim().trim_start_matches('/').to_lowercase() == lname)
        .map(|(_, p)| PathBuf::from(crate::win::expand_env(p.trim())))
        .or_else(|| builtin.iter().find(|(n, _)| *n == lname).map(|(_, p)| p.clone()))?;
    Some(if tail.is_empty() { base } else { base.join(tail.replace('/', "\\")) })
}

#[cfg(test)]
mod cmp_tests {
    use super::*;

    fn ent(name: &str, dir: bool, size: u64, secs: u64) -> Entry {
        Entry {
            skey: crate::win::sort_key(name),
            path: PathBuf::from(format!("X:\\{name}")),
            name: name.into(),
            is_dir: dir,
            size,
            modified: Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs)),
            created: None,
            accessed: None,
            dir_size: None,
            depth: 0,
            label: 0,
            status: 0,
            attrs: 0,
            ext: String::new(),
            type_name: String::new(),
            extra: Vec::new(),
        }
    }

    #[test]
    fn compare_between_panes() {
        let a = [ent("Звіт.txt", false, 10, 1000), ent("фото.jpg", false, 5, 2000), ent("лише.txt", false, 1, 1), ent("Тека", true, 0, 5), ent("same.bin", false, 7, 100)];
        let b = [ent("звіт.TXT", false, 12, 1000), ent("фото.jpg", false, 5, 1000), ent("тека", true, 0, 9), ent("same.bin", false, 7, 101)];
        let (ra, rb): (Vec<&Entry>, Vec<&Entry>) = (a.iter().collect(), b.iter().collect());
        let names = |v: Vec<PathBuf>| v.into_iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>();
        assert_eq!(names(compare_select(&ra, &rb, CmpSel::Unique)), ["лише.txt"]);
        assert_eq!(names(compare_select(&ra, &rb, CmpSel::Different)), ["Звіт.txt", "фото.jpg"]);
        assert_eq!(names(compare_select(&ra, &rb, CmpSel::Newer)), ["фото.jpg"]);
        assert_eq!(names(compare_select(&ra, &rb, CmpSel::Same)), ["Тека", "same.bin"]);
        assert!(compare_select(&rb, &ra, CmpSel::Unique).is_empty());
    }

    #[test]
    fn folder_aliases() {
        let builtin = vec![("downloads", PathBuf::from("C:\\Users\\u\\Downloads"))];
        let own = vec![("робота".to_string(), "D:\\Робота".to_string())];
        assert_eq!(resolve_alias("/Робота", &own, &builtin), Some(PathBuf::from("D:\\Робота")));
        assert_eq!(resolve_alias("/робота\\2026/звіти", &own, &builtin), Some(PathBuf::from("D:\\Робота\\2026\\звіти")));
        assert_eq!(resolve_alias("/downloads", &own, &builtin), Some(PathBuf::from("C:\\Users\\u\\Downloads")));
        assert_eq!(resolve_alias("/невідомий", &own, &builtin), None);
        assert_eq!(resolve_alias("D:\\Робота", &own, &builtin), None);
        assert_eq!(resolve_alias("//сервер/тека", &own, &builtin), None);
    }
}
