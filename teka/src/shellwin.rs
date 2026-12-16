//! «Показати в теці» з інших програм (0.42). Браузери й інші програми викликають
//! `SHOpenFolderAndSelectItems`: Windows шукає серед зареєстрованих вікон оболонки (IShellWindows)
//! вікно з цією текою й просить його виділити файл (`IShellView::SelectItem`). «Тека» реєструє
//! теки обох панелей головного вікна як такі вікна — лише коли вона замінює Провідник
//! (`system::explorer_replaced`), інакше «Показати в теці» й далі відкриває Провідник.
//! Самого виділення тут немає: повний шлях файлу йде в `inbox` (як від другого запуску «Теки»),
//! а `App::open_external` знаходить вкладку з цією текою або відкриває нову.
//! Усе — у потоці вікна (STA): виклики з інших процесів приходять через його цикл повідомлень.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;
use windows::core::{implement, ComObject, IUnknown, IUnknownImpl, Interface, Ref, BOOL, GUID, HRESULT, HSTRING, PCWSTR, Result};
use windows::Win32::Foundation::{E_NOTIMPL, HWND, LPARAM, LRESULT, RECT, S_FALSE, WPARAM};
use windows::Win32::System::Com::{CoCreateInstance, IDispatch, IDispatch_Impl, IServiceProvider, IServiceProvider_Impl, IStream, ITypeInfo, CLSCTX_ALL, DISPATCH_FLAGS, DISPPARAMS, EXCEPINFO};
use windows::Win32::System::Ole::{IOleWindow_Impl, OLEMENUGROUPWIDTHS};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Controls::{LPFNSVADDPROPSHEETPAGE, TBBUTTON};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    ILCombine, ILCreateFromPathW, ILFree, IShellBrowser, IShellBrowser_Impl, IShellView, IShellView_Impl, IShellWindows, SHGetPathFromIDListW, ShellWindows, FOLDERSETTINGS, SVSI_SELECT, SWC_BROWSER, _SVGIO,
};
use windows::Win32::UI::WindowsAndMessaging::{HMENU, MSG};
use windows::Win32::UI::Shell::{IShellFolderViewDual, IShellFolderViewDual_Impl, IWebBrowser2};

type Inbox = Arc<Mutex<Vec<String>>>;

#[implement(IWebBrowser2, IServiceProvider, IShellBrowser, IShellView)]
struct ShellWin {
    hwnd: isize,
    folder: Mutex<PathBuf>,
    inbox: Inbox,
    ctx: egui::Context,
}

fn notimpl<T>() -> Result<T> {
    Err(E_NOTIMPL.into())
}

impl IDispatch_Impl for ShellWin_Impl {
    fn GetTypeInfoCount(&self) -> Result<u32> {
        Ok(0)
    }
    fn GetTypeInfo(&self, _: u32, _: u32) -> Result<ITypeInfo> {
        notimpl()
    }
    fn GetIDsOfNames(&self, _: *const GUID, _: *const PCWSTR, _: u32, _: u32, _: *mut i32) -> Result<()> {
        notimpl()
    }
    fn Invoke(&self, _: i32, _: *const GUID, _: u32, _: DISPATCH_FLAGS, _: *const DISPPARAMS, _: *mut VARIANT, _: *mut EXCEPINFO, _: *mut u32) -> Result<()> {
        notimpl()
    }
}

impl IServiceProvider_Impl for ShellWin_Impl {
    // SID_STopLevelBrowser / SID_SShellBrowser тощо — усе тут, в одному об'єкті
    fn QueryService(&self, _: *const GUID, riid: *const GUID, ppv: *mut *mut core::ffi::c_void) -> Result<()> {
        unsafe { self.to_interface::<IUnknown>().query(riid, ppv).ok() }
    }
}

impl IOleWindow_Impl for ShellWin_Impl {
    fn GetWindow(&self) -> Result<HWND> {
        Ok(HWND(self.hwnd as _))
    }
    fn ContextSensitiveHelp(&self, _: BOOL) -> Result<()> {
        notimpl()
    }
}

impl IShellBrowser_Impl for ShellWin_Impl {
    fn InsertMenusSB(&self, _: HMENU, _: *mut OLEMENUGROUPWIDTHS) -> Result<()> {
        notimpl()
    }
    fn SetMenuSB(&self, _: HMENU, _: isize, _: HWND) -> Result<()> {
        notimpl()
    }
    fn RemoveMenusSB(&self, _: HMENU) -> Result<()> {
        notimpl()
    }
    fn SetStatusTextSB(&self, _: &PCWSTR) -> Result<()> {
        notimpl()
    }
    fn EnableModelessSB(&self, _: BOOL) -> Result<()> {
        notimpl()
    }
    fn TranslateAcceleratorSB(&self, _: *const MSG, _: u16) -> Result<()> {
        notimpl()
    }
    fn BrowseObject(&self, pidl: *const ITEMIDLIST, flags: u32) -> Result<()> {
        const SBSP_RELATIVE: u32 = 0x1000;
        if pidl.is_null() {
            return notimpl();
        }
        let folder = self.folder.lock().unwrap().clone();
        let p = unsafe { if flags & SBSP_RELATIVE != 0 { item_path(&folder, pidl) } else { pidl_path(pidl) } };
        self.go(p)
    }
    fn GetViewStateStream(&self, _: u32) -> Result<IStream> {
        notimpl()
    }
    fn GetControlWindow(&self, _: u32) -> Result<HWND> {
        notimpl()
    }
    fn SendControlMsg(&self, _: u32, _: u32, _: WPARAM, _: LPARAM, _: *mut LRESULT) -> Result<()> {
        notimpl()
    }
    fn QueryActiveShellView(&self) -> Result<IShellView> {
        Ok(self.to_interface::<IShellView>())
    }
    fn OnViewWindowActive(&self, _: Ref<IShellView>) -> Result<()> {
        Ok(())
    }
    fn SetToolbarItems(&self, _: *const TBBUTTON, _: u32, _: u32) -> Result<()> {
        notimpl()
    }
}

impl IShellView_Impl for ShellWin_Impl {
    fn TranslateAccelerator(&self, _: *const MSG) -> HRESULT {
        S_FALSE
    }
    fn EnableModeless(&self, _: BOOL) -> Result<()> {
        notimpl()
    }
    fn UIActivate(&self, _: u32) -> Result<()> {
        Ok(())
    }
    fn Refresh(&self) -> Result<()> {
        Ok(())
    }
    fn CreateViewWindow(&self, _: Ref<IShellView>, _: *const FOLDERSETTINGS, _: Ref<IShellBrowser>, _: *const RECT) -> Result<HWND> {
        notimpl()
    }
    fn DestroyViewWindow(&self) -> Result<()> {
        notimpl()
    }
    fn GetCurrentInfo(&self) -> Result<FOLDERSETTINGS> {
        Ok(FOLDERSETTINGS::default())
    }
    fn AddPropertySheetPages(&self, _: u32, _: LPFNSVADDPROPSHEETPAGE, _: LPARAM) -> Result<()> {
        notimpl()
    }
    fn SaveViewState(&self) -> Result<()> {
        Ok(())
    }
    fn SelectItem(&self, pidl: *const ITEMIDLIST, flags: u32) -> Result<()> {
        if pidl.is_null() || flags & SVSI_SELECT.0 as u32 == 0 {
            return Ok(());
        }
        let folder = self.folder.lock().unwrap().clone();
        if let Some(p) = unsafe { item_path(&folder, pidl) } {
            deliver(&self.inbox, &self.ctx, &p);
        }
        Ok(())
    }
    fn GetItemObject(&self, _: &_SVGIO, _: *const GUID, _: *mut *mut core::ffi::c_void) -> Result<()> {
        notimpl()
    }
}

/// Шлях елемента: `SelectItem` дає ідентифікатор відносно теки вікна (один рівень) або повний.
unsafe fn item_path(folder: &Path, pidl: *const ITEMIDLIST) -> Option<PathBuf> {
    unsafe {
        let path_of = |p: *const ITEMIDLIST| {
            let mut buf = [0u16; 260];
            SHGetPathFromIDListW(p, &mut buf).as_bool().then(|| {
                let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                PathBuf::from(String::from_utf16_lossy(&buf[..n]))
            })
        };
        let cb = (*pidl).mkid.cb as usize;
        if cb == 0 {
            return None;
        }
        let next = (pidl as *const u8).add(cb) as *const ITEMIDLIST;
        if (*next).mkid.cb == 0 {
            let fp = ILCreateFromPathW(&HSTRING::from(folder.as_os_str()));
            if !fp.is_null() {
                let full = ILCombine(Some(fp), Some(pidl));
                ILFree(Some(fp));
                if !full.is_null() {
                    let r = path_of(full);
                    ILFree(Some(full));
                    if let Some(r) = r.filter(|r| r.exists()) {
                        return Some(r);
                    }
                }
            }
        }
        path_of(pidl).filter(|p| p.exists())
    }
}

/// Шлях повного ідентифікатора елемента.
unsafe fn pidl_path(p: *const ITEMIDLIST) -> Option<PathBuf> {
    let mut buf = [0u16; 260];
    unsafe { SHGetPathFromIDListW(p, &mut buf) }.as_bool().then(|| {
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        PathBuf::from(String::from_utf16_lossy(&buf[..n]))
    })
}

impl ShellWin {
    /// Перехід вікна в теку (Windows так відкриває теку, якої немає у вкладках, перед `SelectItem`).
    fn go(&self, p: Option<PathBuf>) -> Result<()> {
        let Some(p) = p.filter(|p| p.is_dir()) else { return notimpl() };
        // `folder` тут не змінювати: його оновить `sync`, коли вкладка перейде, — і тоді ж
        // заново зареєструє вікно з новою текою (інакше Windows і далі бачила б стару)
        deliver(&self.inbox, &self.ctx, &p);
        Ok(())
    }
}

/// Шлях файлу — у `inbox` (далі `App::open_external`), вікно — наперед.
fn deliver(inbox: &Inbox, ctx: &egui::Context, p: &Path) {
    inbox.lock().unwrap().push(p.to_string_lossy().into_owned());
    crate::system::bring_to_front();
    ctx.request_repaint();
}

/// Перегляд теки для `IWebBrowser2::Document`: Windows викликає `SelectItem` з елементом, який треба виділити.
#[implement(IShellFolderViewDual, IServiceProvider, IShellView)]
struct FolderView {
    hwnd: isize,
    folder: PathBuf,
    inbox: Inbox,
    ctx: egui::Context,
}

/// Опис IShellFolderViewDual з бібліотеки типів shell32: Windows викликає перегляд теки через
/// `IDispatch::Invoke`, а `DispInvoke` за цим описом передає виклик у звичайні методи.
fn view_typeinfo() -> Result<ITypeInfo> {
    unsafe {
        let tl = windows::Win32::System::Ole::LoadTypeLib(windows::core::w!("shell32.dll"))?;
        tl.GetTypeInfoOfGuid(&IShellFolderViewDual::IID)
    }
}

impl IDispatch_Impl for FolderView_Impl {
    fn GetTypeInfoCount(&self) -> Result<u32> {
        Ok(1)
    }
    fn GetTypeInfo(&self, _: u32, _: u32) -> Result<ITypeInfo> {
        view_typeinfo()
    }
    fn GetIDsOfNames(&self, _: *const GUID, names: *const PCWSTR, n: u32, _: u32, ids: *mut i32) -> Result<()> {
        unsafe { windows::Win32::System::Ole::DispGetIDsOfNames(&view_typeinfo()?, names, n, ids) }
    }
    fn Invoke(&self, id: i32, _: *const GUID, _: u32, flags: DISPATCH_FLAGS, params: *const DISPPARAMS, result: *mut VARIANT, excep: *mut EXCEPINFO, argerr: *mut u32) -> Result<()> {
        let this = self.to_interface::<IShellFolderViewDual>();
        unsafe { windows::Win32::System::Ole::DispInvoke(this.as_raw(), &view_typeinfo()?, id, flags.0, params as *mut _, result, excep, argerr) }
    }
}

impl IShellFolderViewDual_Impl for FolderView_Impl {
    fn Application(&self) -> Result<IDispatch> {
        notimpl()
    }
    fn Parent(&self) -> Result<IDispatch> {
        notimpl()
    }
    fn Folder(&self) -> Result<windows::Win32::UI::Shell::Folder> {
        notimpl()
    }
    fn SelectedItems(&self) -> Result<windows::Win32::UI::Shell::FolderItems> {
        notimpl()
    }
    fn FocusedItem(&self) -> Result<windows::Win32::UI::Shell::FolderItem> {
        notimpl()
    }
    fn SelectItem(&self, pvfi: *const VARIANT, flags: i32) -> Result<()> {
        if pvfi.is_null() || flags & SVSI_SELECT.0 == 0 {
            return Ok(());
        }
        if let Some(p) = unsafe { variant_path(&self.folder, &*pvfi) } {
            deliver(&self.inbox, &self.ctx, &p);
        }
        Ok(())
    }
    fn PopupItemMenu(&self, _: Ref<windows::Win32::UI::Shell::FolderItem>, _: &VARIANT, _: &VARIANT) -> Result<windows::core::BSTR> {
        notimpl()
    }
    fn Script(&self) -> Result<IDispatch> {
        notimpl()
    }
    fn ViewOptions(&self) -> Result<i32> {
        Ok(0)
    }
}

impl IServiceProvider_Impl for FolderView_Impl {
    fn QueryService(&self, _: *const GUID, riid: *const GUID, ppv: *mut *mut core::ffi::c_void) -> Result<()> {
        unsafe { self.to_interface::<IUnknown>().query(riid, ppv).ok() }
    }
}

impl IOleWindow_Impl for FolderView_Impl {
    fn GetWindow(&self) -> Result<HWND> {
        Ok(HWND(self.hwnd as _))
    }
    fn ContextSensitiveHelp(&self, _: BOOL) -> Result<()> {
        notimpl()
    }
}

/// `SID_SFolderView` → IShellView: сюди Windows надсилає `SelectItem` з файлом.
impl IShellView_Impl for FolderView_Impl {
    fn TranslateAccelerator(&self, _: *const MSG) -> HRESULT {
        S_FALSE
    }
    fn EnableModeless(&self, _: BOOL) -> Result<()> {
        notimpl()
    }
    fn UIActivate(&self, _: u32) -> Result<()> {
        Ok(())
    }
    fn Refresh(&self) -> Result<()> {
        Ok(())
    }
    fn CreateViewWindow(&self, _: Ref<IShellView>, _: *const FOLDERSETTINGS, _: Ref<IShellBrowser>, _: *const RECT) -> Result<HWND> {
        notimpl()
    }
    fn DestroyViewWindow(&self) -> Result<()> {
        notimpl()
    }
    fn GetCurrentInfo(&self) -> Result<FOLDERSETTINGS> {
        Ok(FOLDERSETTINGS::default())
    }
    fn AddPropertySheetPages(&self, _: u32, _: LPFNSVADDPROPSHEETPAGE, _: LPARAM) -> Result<()> {
        notimpl()
    }
    fn SaveViewState(&self) -> Result<()> {
        Ok(())
    }
    fn SelectItem(&self, pidl: *const ITEMIDLIST, flags: u32) -> Result<()> {
        if pidl.is_null() || flags & SVSI_SELECT.0 as u32 == 0 {
            return Ok(());
        }
        if let Some(p) = unsafe { item_path(&self.folder, pidl) } {
            deliver(&self.inbox, &self.ctx, &p);
        }
        Ok(())
    }
    fn GetItemObject(&self, _: &_SVGIO, _: *const GUID, _: *mut *mut core::ffi::c_void) -> Result<()> {
        notimpl()
    }
}

/// Елемент з VARIANT: FolderItem, рядок шляху (або назва в теці) чи PIDL масивом байтів.
unsafe fn variant_path(folder: &Path, v: &VARIANT) -> Option<PathBuf> {
    use windows::Win32::System::Variant::{VT_ARRAY, VT_BSTR, VT_BYREF, VT_DISPATCH, VT_UI1, VT_VARIANT};
    unsafe {
        let inner = &v.Anonymous.Anonymous;
        let vt = inner.vt;
        if vt == VT_BYREF | VT_VARIANT {
            let r = inner.Anonymous.pvarVal;
            return if r.is_null() { None } else { variant_path(folder, &*r) };
        }
        if vt == VT_DISPATCH {
            let d: &Option<IDispatch> = &inner.Anonymous.pdispVal;
            let fi = d.as_ref()?.cast::<windows::Win32::UI::Shell::FolderItem>().ok()?;
            let p = PathBuf::from(String::from_utf16_lossy(&fi.Path().ok()?));
            return p.exists().then_some(p);
        }
        if vt == VT_BSTR {
            let b: &windows::core::BSTR = &inner.Anonymous.bstrVal;
            let p = PathBuf::from(String::from_utf16_lossy(b));
            let p = if p.is_absolute() { p } else { folder.join(p) };
            return p.exists().then_some(p);
        }
        if vt == VT_ARRAY | VT_UI1 {
            let sa = inner.Anonymous.parray;
            if sa.is_null() || (*sa).pvData.is_null() {
                return None;
            }
            return item_path(folder, (*sa).pvData as *const ITEMIDLIST);
        }
        None
    }
}

struct Reg {
    cookie: i32,
    obj: ComObject<ShellWin>,
}

struct State {
    sw: IShellWindows,
    regs: Vec<Reg>,
    /// Друге вікно для реєстрації правої панелі (кожна реєстрація потребує окремого вікна).
    aux: isize,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    static CHECK: Cell<Option<(Instant, bool)>> = const { Cell::new(None) };
    static PING: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Чи жива реєстрація (раз на 3 с). Список вікон тримає процес Провідника (оболонки): коли він
/// перезапускається, усі реєстрації зникають, а старий `IShellWindows` відповідає помилкою.
/// Тоді «Показати в теці» не знаходило «Теку» і лише відкривало теку без виділення (0.46.25).
fn shell_alive(sw: &IShellWindows) -> bool {
    let now = Instant::now();
    if PING.get().is_some_and(|t| now.duration_since(t) < Duration::from_secs(3)) {
        return true;
    }
    PING.set(Some(now));
    unsafe { sw.Count() }.is_ok()
}

/// Чи реєструватися: «Тека» замінює Провідник (перевірка реєстру раз на 3 с). Для ручних тестів
/// debug-збірки — `TEKA_SHELLWIN=1` (без зміни реєстру).
fn wanted() -> bool {
    let now = Instant::now();
    if let Some((t, v)) = CHECK.get() {
        if now.duration_since(t) < Duration::from_secs(3) {
            return v;
        }
    }
    let v = crate::system::explorer_replaced() || (cfg!(debug_assertions) && std::env::var("TEKA_SHELLWIN").is_ok_and(|v| v == "1"));
    CHECK.set(Some((now, v)));
    v
}

/// Тека як VARIANT з PIDL (масив байтів) — так місце вікна передає й сам Провідник; рядок — запасний варіант.
fn pidl_variant(f: &Path) -> VARIANT {
    unsafe {
        let p = ILCreateFromPathW(&HSTRING::from(f.as_os_str()));
        if !p.is_null() {
            let v = windows::Win32::System::Variant::InitVariantFromBuffer(p as *const _, windows::Win32::UI::Shell::ILGetSize(Some(p)));
            ILFree(Some(p));
            if let Ok(v) = v {
                return v;
            }
        }
    }
    VARIANT::from(f.to_string_lossy().as_ref())
}

fn aux_window() -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, HWND_MESSAGE};
    let class = crate::win::wide("STATIC");
    let title = crate::win::wide("Teka shell window");
    unsafe { CreateWindowExW(0, class.as_ptr(), title.as_ptr(), 0, 0, 0, 0, 0, HWND_MESSAGE, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null()) as isize }
}

/// Зняти реєстрації (вихід з «Теки»): Windows не прибирає їх сама, і після завершення процесу
/// «Показати в теці» для цих тек нікуди б не вело.
pub fn revoke_all() {
    // try_borrow_mut: повідомлення про завершення сеансу може прийти посеред `sync` (виклик COM крутить повідомлення)
    STATE.with(|c| {
        let Ok(mut st) = c.try_borrow_mut() else { return };
        if let Some(s) = st.take() {
            for r in s.regs {
                unsafe {
                    let _ = s.sw.Revoke(r.cookie);
                }
            }
        }
    });
}

/// Реєстрація вікна оболонки з текою `f`.
fn register(sw: &IShellWindows, disp: &IDispatch, hwnd: isize, f: &Path) -> Result<i32> {
    let loc = pidl_variant(f);
    let root = VARIANT::default();
    let tid = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() } as i32;
    // RegisterPending приймає теку, Register — сам об'єкт; разом це одне вікно оболонки
    let c = unsafe {
        sw.RegisterPending(tid, &loc, &root, SWC_BROWSER)?;
        sw.Register(disp, hwnd as i32, SWC_BROWSER)?
    };
    // місце вікна — ще й через OnNavigate (як після переходу), інакше пошук за текою його не бачить
    unsafe {
        let _ = sw.OnNavigate(c, &loc);
    }
    Ok(c)
}

/// Щокадру з потоку вікна: теки панелей головного вікна (`None` — не звичайна тека).
pub fn sync(ctx: &egui::Context, inbox: &Inbox, folders: [Option<PathBuf>; 2]) {
    let on = wanted() && !crate::system::main_window().is_null();
    STATE.with_borrow_mut(|st| {
        if !on {
            if let Some(s) = st.take() {
                for r in s.regs {
                    unsafe {
                        let _ = s.sw.Revoke(r.cookie);
                    }
                }
            }
            return;
        }
        if let Some(s) = st.as_mut().filter(|s| !shell_alive(&s.sw)) {
            // Провідник перезапустився: старі реєстрації пропали разом з ним — зареєструватися заново
            // (вікно для правої панелі лишається те саме)
            match unsafe { CoCreateInstance::<_, IShellWindows>(&ShellWindows, None, CLSCTX_ALL) } {
                Ok(sw) => {
                    s.sw = sw;
                    s.regs.clear();
                }
                Err(_) => return,
            }
        }
        if st.is_none() {
            crate::win::com_init();
            let Ok(sw) = (unsafe { CoCreateInstance::<_, IShellWindows>(&ShellWindows, None, CLSCTX_ALL) }) else {
                return;
            };
            *st = Some(State { sw, regs: Vec::new(), aux: aux_window() });
        }
        let s = st.as_mut().unwrap();
        for (i, f) in folders.into_iter().enumerate() {
            let Some(f) = f else { continue };
            if let Some(r) = s.regs.get_mut(i) {
                if *r.obj.folder.lock().unwrap() != f {
                    *r.obj.folder.lock().unwrap() = f.clone();
                    // заново, а не OnNavigate: «Показати в теці» для теки, якої не було у вкладках,
                    // відкриває її дієсловом і чекає саме на **нову** реєстрацію вікна з цією текою
                    let disp: IDispatch = r.obj.to_interface::<windows::Win32::UI::Shell::IWebBrowser2>().cast().unwrap();
                    let hwnd = r.obj.hwnd;
                    unsafe {
                        let _ = s.sw.Revoke(r.cookie);
                    }
                    if let Ok(c) = register(&s.sw, &disp, hwnd, &f) {
                        r.cookie = c;
                    }
                }
                continue;
            }
            if s.regs.len() != i {
                break;
            }
            let hwnd = if i == 0 { crate::system::main_window() as isize } else { s.aux };
            if hwnd == 0 {
                break;
            }
            let obj = ComObject::new(ShellWin { hwnd, folder: Mutex::new(f.clone()), inbox: inbox.clone(), ctx: ctx.clone() });
            let disp: IDispatch = obj.to_interface::<windows::Win32::UI::Shell::IWebBrowser2>().cast().unwrap();
            match register(&s.sw, &disp, hwnd, &f) {
                Ok(cookie) => s.regs.push(Reg { cookie, obj }),
                Err(_) => break,
            }
        }
    });
}
impl windows::Win32::UI::Shell::IWebBrowser_Impl for ShellWin_Impl {
    fn GoBack(&self) -> windows::core::Result<()> {
        notimpl()
    }
    fn GoForward(&self) -> windows::core::Result<()> {
        notimpl()
    }
    fn GoHome(&self) -> windows::core::Result<()> {
        notimpl()
    }
    fn GoSearch(&self) -> windows::core::Result<()> {
        notimpl()
    }
    fn Navigate(&self, url: &windows::core::BSTR, _flags: *const windows::Win32::System::Variant::VARIANT, _targetframename: *const windows::Win32::System::Variant::VARIANT, _postdata: *const windows::Win32::System::Variant::VARIANT, _headers: *const windows::Win32::System::Variant::VARIANT) -> windows::core::Result<()> {
        self.go(Some(PathBuf::from(String::from_utf16_lossy(url))))
    }
    fn Refresh(&self) -> windows::core::Result<()> {
        notimpl()
    }
    fn Refresh2(&self, _level: *const windows::Win32::System::Variant::VARIANT) -> windows::core::Result<()> {
        notimpl()
    }
    fn Stop(&self) -> windows::core::Result<()> {
        notimpl()
    }
    fn Application(&self) -> windows::core::Result<windows::Win32::System::Com::IDispatch> {
        notimpl()
    }
    fn Parent(&self) -> windows::core::Result<windows::Win32::System::Com::IDispatch> {
        notimpl()
    }
    fn Container(&self) -> windows::core::Result<windows::Win32::System::Com::IDispatch> {
        notimpl()
    }
    fn Document(&self) -> windows::core::Result<windows::Win32::System::Com::IDispatch> {
        // «Показати в теці» йде саме сюди: Windows бере перегляд теки (IShellFolderViewDual) і виділяє в ньому
        let fv = ComObject::new(FolderView { hwnd: self.hwnd, folder: self.folder.lock().unwrap().clone(), inbox: self.inbox.clone(), ctx: self.ctx.clone() });
        fv.to_interface::<IShellFolderViewDual>().cast()
    }
    fn TopLevelContainer(&self) -> windows::core::Result<windows::Win32::Foundation::VARIANT_BOOL> {
        notimpl()
    }
    fn Type(&self) -> windows::core::Result<windows::core::BSTR> {
        notimpl()
    }
    fn Left(&self) -> windows::core::Result<i32> {
        notimpl()
    }
    fn SetLeft(&self, _left: i32) -> windows::core::Result<()> {
        notimpl()
    }
    fn Top(&self) -> windows::core::Result<i32> {
        notimpl()
    }
    fn SetTop(&self, _top: i32) -> windows::core::Result<()> {
        notimpl()
    }
    fn Width(&self) -> windows::core::Result<i32> {
        notimpl()
    }
    fn SetWidth(&self, _width: i32) -> windows::core::Result<()> {
        notimpl()
    }
    fn Height(&self) -> windows::core::Result<i32> {
        notimpl()
    }
    fn SetHeight(&self, _height: i32) -> windows::core::Result<()> {
        notimpl()
    }
    fn LocationName(&self) -> windows::core::Result<windows::core::BSTR> {
        Ok(windows::core::BSTR::from(self.folder.lock().unwrap().file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()))
    }
    fn LocationURL(&self) -> windows::core::Result<windows::core::BSTR> {
        Ok(windows::core::BSTR::from(self.folder.lock().unwrap().to_string_lossy().as_ref()))
    }
    fn Busy(&self) -> windows::core::Result<windows::Win32::Foundation::VARIANT_BOOL> {
        Ok(windows::Win32::Foundation::VARIANT_FALSE)
    }
}
impl windows::Win32::UI::Shell::IWebBrowserApp_Impl for ShellWin_Impl {
    fn Quit(&self) -> windows::core::Result<()> {
        notimpl()
    }
    fn ClientToWindow(&self, _pcx: *mut i32, _pcy: *mut i32) -> windows::core::Result<()> {
        notimpl()
    }
    fn PutProperty(&self, _property: &windows::core::BSTR, _vtvalue: &windows::Win32::System::Variant::VARIANT) -> windows::core::Result<()> {
        notimpl()
    }
    fn GetProperty(&self, _property: &windows::core::BSTR) -> windows::core::Result<windows::Win32::System::Variant::VARIANT> {
        notimpl()
    }
    fn Name(&self) -> windows::core::Result<windows::core::BSTR> {
        notimpl()
    }
    fn HWND(&self) -> windows::core::Result<windows::Win32::Foundation::SHANDLE_PTR> {
        Ok(windows::Win32::Foundation::SHANDLE_PTR(self.hwnd))
    }
    fn FullName(&self) -> windows::core::Result<windows::core::BSTR> {
        notimpl()
    }
    fn Path(&self) -> windows::core::Result<windows::core::BSTR> {
        notimpl()
    }
    fn Visible(&self) -> windows::core::Result<windows::Win32::Foundation::VARIANT_BOOL> {
        Ok(windows::Win32::Foundation::VARIANT_TRUE)
    }
    fn SetVisible(&self, _value: windows::Win32::Foundation::VARIANT_BOOL) -> windows::core::Result<()> {
        Ok(())
    }
    fn StatusBar(&self) -> windows::core::Result<windows::Win32::Foundation::VARIANT_BOOL> {
        notimpl()
    }
    fn SetStatusBar(&self, _value: windows::Win32::Foundation::VARIANT_BOOL) -> windows::core::Result<()> {
        notimpl()
    }
    fn StatusText(&self) -> windows::core::Result<windows::core::BSTR> {
        notimpl()
    }
    fn SetStatusText(&self, _statustext: &windows::core::BSTR) -> windows::core::Result<()> {
        notimpl()
    }
    fn ToolBar(&self) -> windows::core::Result<i32> {
        notimpl()
    }
    fn SetToolBar(&self, _value: i32) -> windows::core::Result<()> {
        notimpl()
    }
    fn MenuBar(&self) -> windows::core::Result<windows::Win32::Foundation::VARIANT_BOOL> {
        notimpl()
    }
    fn SetMenuBar(&self, _value: windows::Win32::Foundation::VARIANT_BOOL) -> windows::core::Result<()> {
        notimpl()
    }
    fn FullScreen(&self) -> windows::core::Result<windows::Win32::Foundation::VARIANT_BOOL> {
        notimpl()
    }
    fn SetFullScreen(&self, _bfullscreen: windows::Win32::Foundation::VARIANT_BOOL) -> windows::core::Result<()> {
        notimpl()
    }
}
impl windows::Win32::UI::Shell::IWebBrowser2_Impl for ShellWin_Impl {
    fn Navigate2(&self, url: *const windows::Win32::System::Variant::VARIANT, _flags: *const windows::Win32::System::Variant::VARIANT, _targetframename: *const windows::Win32::System::Variant::VARIANT, _postdata: *const windows::Win32::System::Variant::VARIANT, _headers: *const windows::Win32::System::Variant::VARIANT) -> windows::core::Result<()> {
        if url.is_null() {
            return notimpl();
        }
        let folder = self.folder.lock().unwrap().clone();
        let p = unsafe { variant_path(&folder, &*url) };
        self.go(p)
    }
    fn QueryStatusWB(&self, _cmdid: windows::Win32::System::Ole::OLECMDID) -> windows::core::Result<windows::Win32::System::Ole::OLECMDF> {
        notimpl()
    }
    fn ExecWB(&self, _cmdid: windows::Win32::System::Ole::OLECMDID, _cmdexecopt: windows::Win32::System::Ole::OLECMDEXECOPT, _pvain: *const windows::Win32::System::Variant::VARIANT, _pvaout: *mut windows::Win32::System::Variant::VARIANT) -> windows::core::Result<()> {
        notimpl()
    }
    fn ShowBrowserBar(&self, _pvaclsid: *const windows::Win32::System::Variant::VARIANT, _pvarshow: *const windows::Win32::System::Variant::VARIANT, _pvarsize: *const windows::Win32::System::Variant::VARIANT) -> windows::core::Result<()> {
        notimpl()
    }
    fn ReadyState(&self) -> windows::core::Result<windows::Win32::System::Ole::READYSTATE> {
        notimpl()
    }
    fn Offline(&self) -> windows::core::Result<windows::Win32::Foundation::VARIANT_BOOL> {
        notimpl()
    }
    fn SetOffline(&self, _boffline: windows::Win32::Foundation::VARIANT_BOOL) -> windows::core::Result<()> {
        notimpl()
    }
    fn Silent(&self) -> windows::core::Result<windows::Win32::Foundation::VARIANT_BOOL> {
        notimpl()
    }
    fn SetSilent(&self, _bsilent: windows::Win32::Foundation::VARIANT_BOOL) -> windows::core::Result<()> {
        notimpl()
    }
    fn RegisterAsBrowser(&self) -> windows::core::Result<windows::Win32::Foundation::VARIANT_BOOL> {
        notimpl()
    }
    fn SetRegisterAsBrowser(&self, _bregister: windows::Win32::Foundation::VARIANT_BOOL) -> windows::core::Result<()> {
        notimpl()
    }
    fn RegisterAsDropTarget(&self) -> windows::core::Result<windows::Win32::Foundation::VARIANT_BOOL> {
        notimpl()
    }
    fn SetRegisterAsDropTarget(&self, _bregister: windows::Win32::Foundation::VARIANT_BOOL) -> windows::core::Result<()> {
        notimpl()
    }
    fn TheaterMode(&self) -> windows::core::Result<windows::Win32::Foundation::VARIANT_BOOL> {
        notimpl()
    }
    fn SetTheaterMode(&self, _bregister: windows::Win32::Foundation::VARIANT_BOOL) -> windows::core::Result<()> {
        notimpl()
    }
    fn AddressBar(&self) -> windows::core::Result<windows::Win32::Foundation::VARIANT_BOOL> {
        notimpl()
    }
    fn SetAddressBar(&self, _value: windows::Win32::Foundation::VARIANT_BOOL) -> windows::core::Result<()> {
        notimpl()
    }
    fn Resizable(&self) -> windows::core::Result<windows::Win32::Foundation::VARIANT_BOOL> {
        notimpl()
    }
    fn SetResizable(&self, _value: windows::Win32::Foundation::VARIANT_BOOL) -> windows::core::Result<()> {
        notimpl()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Запасний перехід вікна (`Navigate2`, `BrowseObject`) — ззовні, через IShellWindows, як це робить
    /// Windows. Потрібна запущена debug-«Тека» з `TEKA_SHELLWIN=1`, активна вкладка — тека `з`;
    /// `TEKA_NAV_TEST=з|куди1|куди2`.
    #[test]
    #[ignore]
    fn navigate_from_outside() {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        use windows::Win32::UI::Shell::{SID_STopLevelBrowser, SWFO_NEEDDISPATCH};
        let Ok(spec) = std::env::var("TEKA_NAV_TEST") else { return };
        let p: Vec<PathBuf> = spec.split('|').map(PathBuf::from).collect();
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let sw: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).unwrap();
            let find = |f: &Path| -> Option<IDispatch> {
                let mut h = 0i32;
                let d = sw.FindWindowSW(&pidl_variant(f), &VARIANT::default(), SWC_BROWSER, &mut h, SWFO_NEEDDISPATCH).ok()?;
                (h != 0).then_some(d)
            };
            let wait = |f: &Path| (0..60).any(|_| {
                std::thread::sleep(Duration::from_millis(100));
                find(f).is_some()
            });
            let disp = find(&p[0]).expect("вікно «Теки» з першою текою не зареєстроване");
            let wb: IWebBrowser2 = disp.cast().unwrap();
            let e = VARIANT::default();
            let r = wb.Navigate2(&pidl_variant(&p[1]), Some(&e), Some(&e), Some(&e), Some(&e));
            println!("Navigate2: {:?}", r);
            assert!(r.is_ok() && wait(&p[1]), "Navigate2 не перевів «Теку»");
            let disp = find(&p[1]).unwrap();
            let sp: IServiceProvider = disp.cast().unwrap();
            let sb = sp.QueryService::<IShellBrowser>(&SID_STopLevelBrowser);
            println!("QueryService(IShellBrowser): {:?}", sb.as_ref().map(|_| ()));
            let sb = sb.expect("IShellBrowser недоступний ззовні");
            let pidl = ILCreateFromPathW(&HSTRING::from(p[2].as_os_str()));
            let r = sb.BrowseObject(pidl, 0);
            ILFree(Some(pidl));
            println!("BrowseObject: {:?}", r);
            assert!(r.is_ok() && wait(&p[2]), "BrowseObject не перевів «Теку»");
        }
    }
}
