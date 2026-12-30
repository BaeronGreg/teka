//! Actions (`Action`), dialogs (`Dialog`) and small state types shared by all parts of `App` (moved out of app.rs,
//! 0.34).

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
    /// Sign in to the server of a network folder (the Windows window) and read it again.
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
    /// A new text document on a server (on a drive “New ▸” of Windows does it).
    StartNewFile,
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
    /// Recycle Bin: restore the selected items to their place.
    RecycleRestore,
    /// Recycle Bin: empty (with a question).
    EmptyRecycleBin,
    ShowDialog(Dialog),
    Exit,
    // --- phase 1
    ToggleGroup(usize, String),
    ToggleCol(usize, SortKey),
    ToggleThumbCol(usize),
    ReverseSort(usize),
    /// Open a saved synchronization job / delete it.
    OpenSyncTask(usize),
    DeleteSyncTask(usize),
    /// Select the items that pass a saved filter (true — add to the selection, false — deselect).
    SelectFilter(usize, bool),
    /// The “Filter library” window.
    OpenFilters,
    /// Tab: own label (dialog) and colour.
    StartTabLabel(usize, usize),
    SetTabColor(usize, usize, u8),
    /// Manual sorting: remember the order of names for the folder.
    SaveManualOrder(PathBuf, Vec<String>),
    /// Rename a folder or file by its path (F2 in the tree).
    RenamePath(PathBuf),
    /// Tree: collapse everything except the path to the current folder.
    TreeCollapseOthers,
    /// Collapse the whole tree (double click on “⊟”)
    TreeCollapseAll,
    /// Move a column: (pane, which one, before/after which one, after?).
    MoveCol(usize, SortKey, SortKey, bool),
    SetColWidths(usize, Vec<(SortKey, f32)>),
    GroupOrder(usize, u8),
    AllGroups(usize, bool),
    /// The “Folder format” dialog for a pane.
    EditFormat(usize),
    /// Move a tab: (pane, number) → (pane, insert position).
    MoveTab { from: (usize, usize), to: (usize, usize) },
    /// Move the whole tab stack that contains the tab `from` (0.46.30).
    MoveStack { from: (usize, usize), to: (usize, usize) },
    /// Put the tab `from` into the stack of the tab `onto` (the stack is created if there is none).
    StackTab { from: (usize, usize), onto: (usize, usize) },
    /// Take a tab out of its stack (it goes after the stack).
    UnstackTab(usize, usize),
    /// Break up the stack that contains the tab.
    DissolveStack(usize, usize),
    /// Copy (false) / move (true) with a filter to the other pane.
    StartCopyFilter(bool),
    ToggleCheckboxes,
    SetGroup(usize, GroupKey),
    SetView(usize, ViewMode),
    ThumbSize(usize, f32),
    /// Scale of the text and rows of “Details” (Ctrl+wheel).
    RowScale(usize, f32),
    ToggleBigIcons(usize),
    RenameTo(PathBuf, String),
    StartBatchRename,
    UndoRename,
    StartSelectPattern(bool),
    SelectSameType,
    /// Comparison selection between the panes (in both panes).
    CompareSelect(crate::pane::CmpSel),
    /// Select empty folders.
    SelectEmptyDirs,
    /// Power mode; drive buttons; linked panes.
    TogglePower,
    ToggleDriveButtons,
    ToggleLink,
    ComputeSizes,
    /// Open an archive with a separate program (password-protected or in an unknown format).
    OpenArchiver(PathBuf),
    /// Ask for the password of an archive; for this file of it.
    ArcKey(PathBuf, Option<PathBuf>),
    /// The pointer rested on a folder — count its size.
    HoverSize(PathBuf),
    ToggleFolderSizes,
    ToggleViewer,
    /// Save the format of the pane's tab for its folder (and subfolders).
    FormatSave(usize, bool),
    FormatForget(usize),
    FormatMakeDefault,
    FormatReset,
    // --- phase 2: search
    OpenSearch,
    StartSearch(SearchSpec),
    StopSearch(u64),
    Reveal(usize, PathBuf),
    /// Open an image in the built-in viewer (pane, file).
    ViewImage(usize, PathBuf),
    /// The viewer for the photos of the current tab (from the cursor or from the first one).
    Slideshow,
    RestoreTab,
    /// The “Map network drive” window (the shared folder, if already known).
    NetMap(Option<PathBuf>),
    /// Remove a saved drive; `None` — the “Disconnect network drives” window.
    NetUnmap(Option<PathBuf>),
    FtpConnect,
    AddressBook,
    AddToAddressBook,
    /// Change a saved server (number in the address book).
    EditServer(usize),
    OpenInExplorer,
    ControlPanel,
    /// PowerShell (`ps`) or cmd in the current folder, as administrator if wanted.
    ShellHere { ps: bool, admin: bool },
    RestartAdmin,
    StartSelectAdvanced,
    StartConvert,
    /// A search from the field in the menu bar (in the current folder and its subfolders).
    QuickSearch(String),
    /// Text in the search field of the menu bar: filters the list of the active pane at once.
    QuickFilter(String),
    /// Close a pane (the other one stays, one-pane mode).
    ClosePane(usize),
    ToggleFavBar,
    /// The “Home” button (where to — in the settings).
    Home(usize),
    /// A new tab as set in the settings (Ctrl+T, “+”).
    NewTabDefault(usize),
    /// Panes one above the other / side by side.
    ToggleVertical,
    /// Lock / unlock a tab (pane, tab).
    ToggleLockTab(usize, usize),
    /// Close the tabs to the left (true) or to the right of a tab.
    CloseSide(usize, usize, bool),
    /// Open with the Windows shell (e.g. “shell:NetworkPlacesFolder”).
    OpenShell(String),
    /// Open a file with a program from the “Open with ▸” submenu (the Windows id of the program).
    OpenWithApp(PathBuf, String),
    /// “Choose another app” — the Windows window for choosing a program (the default one is set there too, 0.46.8).
    ChooseDefault(PathBuf),
    OpenSync,
    OpenDupes,
    // --- the rest of phase 2
    ToggleExpand(usize, PathBuf),
    ToggleFlat(usize),
    SetLabel(u8),
    /// Status icon for the selected items (0 — remove).
    SetStatus(u8),
    AddToCollection(String),
    /// true — add the selected files at once.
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
    /// Erase the selected files so that they cannot be brought back (after a question).
    StartErase,
    /// The same for the free space of a drive.
    StartWipe(PathBuf),
    JoinParts,
    TypeSummary,
    SelectType(String),
    ExportList,
    CopyList,
    ShowJobs,
    /// “Help → Check for updates”
    CheckUpdate,
    /// “Help → Crash log”
    ShowCrashLog,
    /// Open the form for a problem on GitHub with the line about the system filled in.
    ReportProblem,
    // --- phase 3
    /// The combined context menu: Windows items + Teka's items.
    ContextMenu(usize, crate::ctxmenu::MenuTarget),
    CopyNames,
    OpenDupesAt(PathBuf),
    OpenSettings,
    /// The “Settings backups” window (0.44).
    OpenBackups,
    /// A new Teka window (Ctrl+N) and closing the current one.
    NewWindow,
    CloseWindow,
    /// Show/hide a custom toolbar (number in `NavPrefs::user_bars`).
    ToggleUserBar(usize),
    /// Editing mode of the built-in menus (“show” marks).
    ToggleMenuEdit,
    /// Show all items of the built-in menus and restore the default order.
    ResetMenus,
    /// A button of a custom toolbar or menu: “cmd:…” or “c:…”.
    UserItem(String),
    /// Open the settings on a page (number in `settings::CATS`).
    SettingsPage(u8),
    RunCustom(usize),
    /// A custom button from the tree or drive menu (0.35): the path of the node instead of the pane's selection.
    RunCustomOn(usize, PathBuf),
    SaveLayout,
    /// Print the list of the active tab (HTML in the browser, the print dialog).
    PrintList,
    /// Tab groups: save the pane's tabs; open a group in a pane (true — instead of its tabs); delete.
    SaveTabGroup(usize),
    OpenTabGroup(usize, String, bool),
    DeleteTabGroup(String),
    ApplyLayout(String),
    DeleteLayout(String),
    /// Extract a whole archive (the selected .zip or the open one): true — to the other pane, false — next to it
    /// into a folder named after the archive.
    ExtractAll(bool),
    StartZip,
}

/// What to do after “Yes” in the confirmation window.
pub struct Printing {
    pub job: crate::print::Job,
    /// What has been said of it last.
    pub said: crate::print::State,
    /// The viewer that has asked for it: it is told there.
    pub viewer: Option<isize>,
    /// The user has cancelled it; what came of it is still to be told.
    pub stopping: bool,
}

pub enum ConfirmThen {
    Recycle(Vec<PathBuf>),
    /// Deleting from a server: the items (path, is it a folder) and the caption for the log.
    ServerDelete(Vec<(PathBuf, bool)>, String),
    /// The `@confirm` step of a script: “Yes” — the script goes on, “No” — it stops.
    Script,
    /// Open the backups of the settings.
    Backups,
    /// Give up the list that is being printed.
    StopPrint,
    /// Undo of a log entry whose files have been changed since.
    Undo(u64),
    /// A new name with another extension.
    Rename(PathBuf, String),
    /// The same where there is no Recycle Bin.
    UndoForGood(u64),
    /// Synchronization that deletes.
    Sync,
    /// Shift+Del: past the Recycle Bin.
    ForGood(Vec<PathBuf>),
    /// Recycle Bin: delete the selected items permanently.
    RecyclePurge(Vec<PathBuf>),
    /// Empty the whole Recycle Bin.
    EmptyBin,
    /// Copying or moving that was asked about (`NavPrefs::confirm_ops`).
    Op(FileOp, Vec<PathBuf>, PathBuf),
    /// Copying from an archive, from or to a server over files that already have these names.
    Replace(FileOp, Vec<PathBuf>, PathBuf),
    /// The same for a whole archive into the other pane.
    ReplaceAll(PathBuf, PathBuf),
    /// Join these parts into this file although something seems to be missing.
    Join(Vec<PathBuf>, PathBuf),
    /// Close Teka although it is at work.
    Quit,
}

/// What waits for the password of an archive.
#[derive(Clone)]
pub enum AfterKey {
    Nothing,
    /// An item was opened: the window, its pane, the archive, the item.
    Open(u32, usize, PathBuf, PathBuf),
    Op(FileOp, Vec<PathBuf>, Option<PathBuf>),
    /// The whole archive: into this folder, or into a new one beside it.
    All(PathBuf, Option<PathBuf>),
}

pub enum Dialog {
    /// The password of an archive: the archive, what is typed, what goes on then; it is being tried; what was wrong.
    ArcKey { arc: PathBuf, file: Option<String>, text: String, first: bool, then: AfterKey, busy: bool, wrong: Option<String> },
    /// A “Yes / No” question in Teka's style (instead of a Windows window).
    Confirm { title: String, text: String, danger: bool, then: ConfirmThen },
    Rename { path: PathBuf, text: String, first: bool },
    /// Renaming `path` to `name` has failed: a program holds the file.
    Busy { path: PathBuf, name: String, who: Box<super::busy::Busy> },
    NewFolder { dir: PathBuf, text: String, first: bool },
    NewFile { dir: PathBuf, text: String, first: bool },
    /// FTP password: (server, password, save in Credential Manager).
    FtpPassword { base: String, text: String, save: bool, first: bool },
    /// Signing in to cloud storage through the browser (0.37).
    CloudLogin { base: String },
    /// “FTP → Connect”: protocol, server, port, user, password, folder, save the password, add to the address book.
    /// `edit` — change the address book entry with this number (0.46.7) instead of making a new connection.
    FtpConnect { proto: u8, host: String, port: String, user: String, pass: String, path: String, save: bool, book: bool, first: bool, edit: Option<usize> },
    AddressBook,
    NetMap(Box<crate::netmap::MapDlg>),
    NetUnmap(Box<crate::netmap::UnmapDlg>),
    /// Selecting by conditions: pattern, size from/to (MB), changed within N days (0 — any time), older than N days,
    /// attributes (hidden, read-only, system, archive), what (0 — everything, 1 — files, 2 — folders), deselect.
    SelectAdvanced(Box<SelCond>),
    /// Converting images: the files and the parameters (format, quality, size, rotation, where to).
    Convert(Vec<PathBuf>, Box<ConvForm>),
    CopyFilter(Vec<PathBuf>, PathBuf, Box<crate::copyfilter::CopyFilter>),
    Format(usize, Box<FolderFormat>),
    /// An unknown SFTP server: (address, key fingerprint).
    HostKey { base: String, fp: String },
    Hotkeys,
    About,
    BatchRename(Box<BatchRename>),
    SelectPattern { text: String, deselect: bool, first: bool },
    Attrs(Box<AttrDlg>),
    Split(Box<SplitDlg>),
    Erase(Box<crate::erase::EraseDlg>),
    TypeSummary(Vec<(String, usize, u64)>),
    /// Name of a collection: a new one (with the files `add`) or the renaming of `rename`.
    CollectionName { text: String, first: bool, add: Vec<PathBuf>, rename: Option<String> },
    /// Name of a new layout.
    LayoutName { text: String, first: bool },
    /// Name of a new tab group of the pane `pane`.
    TabGroupName { pane: usize, text: String, first: bool },
    TabLabel { pane: usize, idx: usize, text: String, first: bool },
    /// Name of a new ZIP archive.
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
    /// The name field has got the focus.
    pub shown: bool,
}

pub struct DragFiles {
    pub from: usize,
    pub paths: Vec<PathBuf>,
    /// Dragged with the right button: where it was pressed. Dropping then shows a menu.
    pub right: Option<egui::Pos2>,
}

impl DragFiles {
    /// Whether a drop into `dest` moves the files: as in Windows, within a drive they are moved, to another one copied; Shift
    /// moves and Ctrl copies always. What another program gives is copied: it may still need its files. The same for what lies
    /// in an archive or on a server.
    pub fn moves(&self, dest: &Path, mods: egui::Modifiers) -> bool {
        let real = |p: &Path| !crate::ftp::is_ftp_path(p) && crate::archive::virtual_parts(p).is_none();
        if self.paths.iter().any(|p| crate::virtdrop::is_ours(p)) || mods.ctrl {
            return false;
        }
        mods.shift || self.from != super::frame::EXTERNAL && real(dest) && self.paths.iter().all(|p| real(p) && crate::copier::same_volume(p, dest))
    }

    /// The place under the pointer, for the mark by the pointer (“+” or an arrow).
    pub fn over(&self, ctx: &egui::Context, dest: &Path) {
        if self.right.is_none() {
            ctx.data_mut(|d| d.insert_temp(egui::Id::unique("drag-dest"), dest.to_path_buf()));
        }
    }

    /// What dropping these files into `dest` does; `None` — nothing.
    pub fn drop_into(&self, dest: &Path, mods: egui::Modifiers) -> Option<Action> {
        let mv = self.moves(dest, mods);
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
        assert!(matches!(files(0, None).drop_into(other, egui::Modifiers::SHIFT), Some(Action::Transfer { mv: true, .. })));
        // within a drive — move, to another one — copy; the keys are stronger; from another program — copy
        let ctrl = egui::Modifiers { ctrl: true, command: true, ..Default::default() };
        let none = egui::Modifiers::NONE;
        let far = Path::new(r"D:\b");
        assert!(files(0, None).moves(other, none) && !files(0, None).moves(far, none) && !files(0, None).moves(other, ctrl) && files(0, None).moves(far, egui::Modifiers::SHIFT));
        assert!(!files(super::super::frame::EXTERNAL, None).moves(other, none) && !files(0, None).moves(Path::new("ftp://a@b/c"), none));
        // the right button never copies by itself
        assert!(matches!(files(0, Some(egui::Pos2::ZERO)).drop_into(other, egui::Modifiers::NONE), Some(Action::DropMenu { .. })));
        assert!(matches!(files(super::super::frame::EXTERNAL, Some(egui::Pos2::ZERO)).drop_into(dir, egui::Modifiers::NONE), Some(Action::DropMenu { .. })));
        // carried out of the window and back to its own folder
        assert!(files(super::super::frame::EXTERNAL, None).drop_into(dir, egui::Modifiers::NONE).is_none());
    }
}
