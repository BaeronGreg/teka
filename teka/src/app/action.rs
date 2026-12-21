//! Дії (`Action`), діалоги (`Dialog`) і дрібні типи стану, спільні для всіх частин `App` (винесено з app.rs, 0.34).

use super::*;

pub enum Action {
    Activate(usize),
    Navigate(usize, Loc),
    GoPath(usize, String),
    NewTab(usize, Loc),
    SelectTab(usize, usize),
    CloseTab(usize, usize),
    CloseOthers(usize, usize),
    Back(usize),
    Fwd(usize),
    Up(usize),
    Refresh(usize),
    /// Увійти на сервер мережевої теки (вікно Windows) і прочитати її знову.
    NetLogin(usize),
    Open(usize, PathBuf, bool),
    Sort(usize, SortKey),
    ClipCopy(bool),
    Paste,
    Transfer { paths: Vec<PathBuf>, dest: PathBuf, mv: bool },
    TransferToOther(bool),
    Delete(bool),
    StartRename,
    StartNewFolder,
    Properties,
    Terminal,
    CopyPath,
    AddFavorite(PathBuf),
    RemoveFavorite(PathBuf),
    SelectAll,
    InvertSelection,
    ClearSelection,
    ToggleHidden,
    ToggleDual,
    ToggleTree,
    SwapPanes,
    EditPath(usize),
    FocusFilter,
    OpenRecycleBin,
    /// Кошик: відновити вибране на місце.
    RecycleRestore,
    /// Кошик: очистити (із запитом).
    EmptyRecycleBin,
    ShowDialog(Dialog),
    Exit,
    // --- фаза 1
    ToggleGroup(usize, String),
    ToggleCol(usize, SortKey),
    ToggleThumbCol(usize),
    ReverseSort(usize),
    /// Відкрити збережене завдання синхронізації / видалити його.
    OpenSyncTask(usize),
    DeleteSyncTask(usize),
    /// Виділити елементи, що проходять збережений фільтр (true — додати до виділення, false — зняти).
    SelectFilter(usize, bool),
    /// Вікно «Бібліотека фільтрів».
    OpenFilters,
    /// Вкладка: власний підпис (діалог) і колір.
    StartTabLabel(usize, usize),
    SetTabColor(usize, usize, u8),
    /// Ручне сортування: запам'ятати порядок назв для теки.
    SaveManualOrder(PathBuf, Vec<String>),
    /// Перейменувати теку чи файл за шляхом (F2 у дереві).
    RenamePath(PathBuf),
    /// Дерево: згорнути все, крім шляху до поточної теки.
    TreeCollapseOthers,
    /// Згорнути все дерево (подвійний клік по «⊟»)
    TreeCollapseAll,
    /// Перенести стовпець: (панель, який, перед/після якого, після?).
    MoveCol(usize, SortKey, SortKey, bool),
    SetColWidths(usize, Vec<(SortKey, f32)>),
    GroupOrder(usize, u8),
    AllGroups(usize, bool),
    /// Діалог «Формат теки» для панелі.
    EditFormat(usize),
    /// Перенести вкладку: (панель, номер) → (панель, позиція вставки).
    MoveTab { from: (usize, usize), to: (usize, usize) },
    /// Перенести цілий стос вкладок, у якому вкладка `from` (0.46.30).
    MoveStack { from: (usize, usize), to: (usize, usize) },
    /// Покласти вкладку `from` у стос до вкладки `onto` (стос створюється, якщо його немає).
    StackTab { from: (usize, usize), onto: (usize, usize) },
    /// Вийняти вкладку зі стосу (стає за стосом).
    UnstackTab(usize, usize),
    /// Розібрати стос, у якому вкладка.
    DissolveStack(usize, usize),
    /// Копіювати (false) / перемістити (true) з фільтром в іншу панель.
    StartCopyFilter(bool),
    ToggleCheckboxes,
    SetGroup(usize, GroupKey),
    SetView(usize, ViewMode),
    ThumbSize(usize, f32),
    /// Масштаб тексту й рядків «Деталей» (Ctrl+коліщатко).
    RowScale(usize, f32),
    ToggleBigIcons(usize),
    RenameTo(PathBuf, String),
    StartBatchRename,
    UndoRename,
    StartSelectPattern(bool),
    SelectSameType,
    /// Порівняльне виділення між панелями (в обох панелях).
    CompareSelect(crate::pane::CmpSel),
    /// Виділити порожні теки.
    SelectEmptyDirs,
    /// Режим Power; кнопки дисків; пов'язані панелі.
    TogglePower,
    ToggleDriveButtons,
    ToggleLink,
    ComputeSizes,
    /// Відкрити архів окремою програмою (захищений паролем чи в незнайомому форматі).
    OpenArchiver(PathBuf),
    /// Курсор затримався на теці — обчислити її розмір.
    HoverSize(PathBuf),
    ToggleFolderSizes,
    ToggleViewer,
    /// Зберегти формат вкладки панелі для її теки (і підтек).
    FormatSave(usize, bool),
    FormatForget(usize),
    FormatMakeDefault,
    FormatReset,
    // --- фаза 2: пошук
    OpenSearch,
    StartSearch(SearchSpec),
    StopSearch(u64),
    Reveal(usize, PathBuf),
    /// Відкрити зображення у вбудованому переглядачі (панель, файл).
    ViewImage(usize, PathBuf),
    /// Переглядач для фото поточної вкладки (з курсора або з першого).
    Slideshow,
    RestoreTab,
    /// Вікно «Підключити мережевий диск» (спільна тека, якщо вже відома).
    NetMap(Option<PathBuf>),
    /// Прибрати збережений диск; `None` — вікно «Відключити мережеві диски».
    NetUnmap(Option<PathBuf>),
    FtpConnect,
    AddressBook,
    AddToAddressBook,
    /// Змінити збережений сервер (номер в адресній книзі).
    EditServer(usize),
    OpenInExplorer,
    ControlPanel,
    /// PowerShell (`ps`) або cmd у поточній теці, за бажанням від адміністратора.
    ShellHere { ps: bool, admin: bool },
    RestartAdmin,
    StartSelectAdvanced,
    StartConvert,
    /// Пошук з поля в рядку меню (у поточній теці й підтеках).
    QuickSearch(String),
    /// Текст у полі пошуку рядка меню: одразу фільтрує список активної панелі.
    QuickFilter(String),
    /// Закрити панель (лишається інша, режим однієї панелі).
    ClosePane(usize),
    ToggleFavBar,
    /// Кнопка «Додому» (куди — у налаштуваннях).
    Home(usize),
    /// Нова вкладка за налаштуванням (Ctrl+T, «+»).
    NewTabDefault(usize),
    /// Панелі одна над одною / поруч.
    ToggleVertical,
    /// Закріпити / відкріпити вкладку (панель, вкладка).
    ToggleLockTab(usize, usize),
    /// Закрити вкладки ліворуч (true) або праворуч від вкладки.
    CloseSide(usize, usize, bool),
    /// Відкрити оболонкою Windows (напр. «shell:NetworkPlacesFolder»).
    OpenShell(String),
    /// Відкрити файл програмою з підменю «Відкрити за допомогою ▸» (ідентифікатор програми Windows).
    OpenWithApp(PathBuf, String),
    /// «Вибрати іншу програму» — вікно вибору програми Windows (там же — за замовчуванням, 0.46.8).
    ChooseDefault(PathBuf),
    OpenSync,
    OpenDupes,
    // --- решта фази 2
    ToggleExpand(usize, PathBuf),
    ToggleFlat(usize),
    SetLabel(u8),
    /// Значок стану вибраним (0 — прибрати).
    SetStatus(u8),
    AddToCollection(String),
    /// true — одразу додати вибрані файли.
    NewCollection(bool),
    RenameCollection(String),
    DeleteCollection(String),
    RemoveFromCollection,
    OpenAttrs,
    MakeLink(LinkKind),
    /// Files dropped with the right mouse button: ask what to do (copy, move, shortcut, archivers).
    DropMenu { paths: Vec<PathBuf>, dest: PathBuf },
    /// Create shortcuts to the files in the folder.
    ShortcutsIn { paths: Vec<PathBuf>, dest: PathBuf },
    StartSplit,
    JoinParts,
    TypeSummary,
    SelectType(String),
    ExportList,
    CopyList,
    ShowJobs,
    /// «Довідка → Перевірити оновлення»
    CheckUpdate,
    /// «Довідка → Журнал збоїв»
    ShowCrashLog,
    // --- фаза 3
    /// Спільне контекстне меню: пункти Windows + пункти «Теки».
    ContextMenu(usize, crate::ctxmenu::MenuTarget),
    CopyNames,
    OpenDupesAt(PathBuf),
    OpenSettings,
    /// Вікно «Резервні копії налаштувань» (0.44).
    OpenBackups,
    /// Нове вікно «Теки» (Ctrl+N) і закриття поточного.
    NewWindow,
    CloseWindow,
    /// Показати/сховати власну панель (номер у `NavPrefs::user_bars`).
    ToggleUserBar(usize),
    /// Режим редагування вбудованих меню (позначки «показувати»).
    ToggleMenuEdit,
    /// Показати всі пункти вбудованих меню й повернути типовий порядок.
    ResetMenus,
    /// Кнопка власної панелі чи меню: «cmd:…» або «c:…».
    UserItem(String),
    /// Відкрити налаштування на сторінці (номер у `settings::CATS`).
    SettingsPage(u8),
    RunCustom(usize),
    /// Власна кнопка з меню дерева чи диска (0.35): шлях вузла замість виділення панелі.
    RunCustomOn(usize, PathBuf),
    SaveLayout,
    /// Друк списку активної вкладки (HTML у браузері, діалог друку).
    PrintList,
    /// Групи вкладок: зберегти вкладки панелі; відкрити групу в панелі (true — замість її вкладок); видалити.
    SaveTabGroup(usize),
    OpenTabGroup(usize, String, bool),
    DeleteTabGroup(String),
    ApplyLayout(String),
    DeleteLayout(String),
    /// Розпакувати весь архів (вибраний .zip або відкритий): true — в іншу панель, false — поруч у теку з назвою архіву.
    ExtractAll(bool),
    StartZip,
}

/// Що зробити після «Так» у вікні підтвердження.
pub enum ConfirmThen {
    Recycle(Vec<PathBuf>),
    /// Видалення з сервера: елементи (шлях, чи тека) і підпис для журналу.
    ServerDelete(Vec<(PathBuf, bool)>, String),
    /// Крок `@confirm` сценарію: «Так» — сценарій іде далі, «Ні» — зупиняється.
    Script,
    /// Кошик: видалити вибране назавжди.
    RecyclePurge(Vec<PathBuf>),
    /// Очистити весь Кошик.
    EmptyBin,
    /// Копіювання чи переміщення, про яке спитали (`NavPrefs::confirm_ops`).
    Op(FileOp, Vec<PathBuf>, PathBuf),
}

pub enum Dialog {
    /// Запит «Так / Ні» у стилі «Теки» (замість вікна Windows).
    Confirm { title: String, text: String, danger: bool, then: ConfirmThen },
    Rename { path: PathBuf, text: String, first: bool },
    NewFolder { dir: PathBuf, text: String, first: bool },
    /// Пароль FTP: (сервер, пароль, зберегти в Диспетчері облікових даних).
    FtpPassword { base: String, text: String, save: bool, first: bool },
    /// Вхід у хмарне сховище через браузер (0.37).
    CloudLogin { base: String },
    /// «FTP → Підключитися»: протокол, сервер, порт, користувач, пароль, тека, зберегти пароль, додати в адресну книгу.
    /// `edit` — змінити запис адресної книги з цим номером (0.46.7) замість нового підключення.
    FtpConnect { proto: u8, host: String, port: String, user: String, pass: String, path: String, save: bool, book: bool, first: bool, edit: Option<usize> },
    AddressBook,
    NetMap(Box<crate::netmap::MapDlg>),
    NetUnmap(Box<crate::netmap::UnmapDlg>),
    /// Виділення за умовами: шаблон, розмір від/до (МБ), змінено за N днів (0 — будь-коли), старше за N днів,
    /// атрибути (приховані, лише читання, системні, архівний), що (0 — усе, 1 — файли, 2 — теки), зняти виділення.
    SelectAdvanced(Box<SelCond>),
    /// Перетворення зображень: файли й параметри (формат, якість, розмір, поворот, куди).
    Convert(Vec<PathBuf>, Box<ConvForm>),
    CopyFilter(Vec<PathBuf>, PathBuf, Box<crate::copyfilter::CopyFilter>),
    Format(usize, Box<FolderFormat>),
    /// Невідомий сервер SFTP: (адреса, відбиток ключа).
    HostKey { base: String, fp: String },
    Hotkeys,
    About,
    BatchRename(Box<BatchRename>),
    SelectPattern { text: String, deselect: bool, first: bool },
    Attrs(Box<AttrDlg>),
    Split(Box<SplitDlg>),
    TypeSummary(Vec<(String, usize, u64)>),
    /// Назва колекції: нова (з файлами `add`) або перейменування `rename`.
    CollectionName { text: String, first: bool, add: Vec<PathBuf>, rename: Option<String> },
    /// Назва нової розкладки.
    LayoutName { text: String, first: bool },
    /// Назва нової групи вкладок панелі `pane`.
    TabGroupName { pane: usize, text: String, first: bool },
    TabLabel { pane: usize, idx: usize, text: String, first: bool },
    /// Назва нового ZIP-архіву.
    ZipName { text: String, first: bool, files: Vec<PathBuf>, dir: PathBuf },
}

#[derive(Clone)]
pub struct ConvForm {
    pub fmt: u8,
    pub quality: u32,
    pub resize: u8,
    pub max_side: u32,
    pub percent: u32,
    pub rotate: u8,
    pub to_other: bool,
    pub suffix: String,
}

impl Default for ConvForm {
    fn default() -> Self {
        ConvForm { fmt: 0, quality: 90, resize: 0, max_side: 1920, percent: 50, rotate: 0, to_other: false, suffix: "-conv".into() }
    }
}

#[derive(Clone, Default)]
pub struct SelCond {
    pub pattern: String,
    pub min_mb: String,
    pub max_mb: String,
    pub newer_days: String,
    pub older_days: String,
    pub hidden: bool,
    pub readonly: bool,
    pub system: bool,
    pub archive: bool,
    pub kind: u8,
    pub deselect: bool,
}

pub struct DragFiles {
    pub from: usize,
    pub paths: Vec<PathBuf>,
    /// Dragged with the right button: where it was pressed. Dropping then shows a menu.
    pub right: Option<egui::Pos2>,
}

impl DragFiles {
    /// What dropping these files into `dest` does; `None` — nothing.
    pub fn drop_into(&self, dest: &Path, mv: bool) -> Option<Action> {
        let (paths, dest) = (self.paths.clone(), dest.to_path_buf());
        if self.right.is_some() {
            return Some(Action::DropMenu { paths, dest });
        }
        // files that left the window (Alt+Tab) and came back to their own folder: nothing to copy
        if self.from == super::frame::EXTERNAL && paths.iter().all(|p| p.parent() == Some(dest.as_path())) {
            return None;
        }
        Some(Action::Transfer { paths, dest, mv })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_into_by_button() {
        let dir = Path::new(r"C:\a");
        let files = |from, right| DragFiles { from, paths: vec![dir.join("x.txt")], right };
        let other = Path::new(r"C:\b");
        assert!(matches!(files(0, None).drop_into(other, true), Some(Action::Transfer { mv: true, .. })));
        // the right button never copies by itself
        assert!(matches!(files(0, Some(egui::Pos2::ZERO)).drop_into(other, false), Some(Action::DropMenu { .. })));
        assert!(matches!(files(super::super::frame::EXTERNAL, Some(egui::Pos2::ZERO)).drop_into(dir, false), Some(Action::DropMenu { .. })));
        // carried out of the window and back to its own folder
        assert!(files(super::super::frame::EXTERNAL, None).drop_into(dir, false).is_none());
    }
}
