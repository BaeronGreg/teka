# STRUCTURE.md — карта коду «Теки»

[English](STRUCTURE.en.md) · **Українська**

> **Читати першим перед будь-якою зміною.** Знайди тут потрібний файл/функцію → відкрий лише цей фрагмент
> (`Grep` за назвою функції або `Read` з offset). Не читати цілі великі файли (`settings.rs` ≈850 рядків, `app/menubar.rs` ≈680, `ctxmenu.rs` ≈500).
> Після змін — оновити цей файл (нові функції, перенесення, рецепти).
> Номери рядків приблизні (станом на 2026-12-02, v0.31, egui 0.37) — шукай за назвою.

## Потік кадру (`app.rs`, `impl eframe::App for App` → `fn ui(root)`)
```
poll_ops (готові завдання черги → журнал, перезавантаження) → poll_inbox → poll_searches (вкладки результатів пошуку) → poll_ftp (готові переліки FTP) → poll_changes → ensure_loaded (формат теки + розміри з кешу) → request_sizes → apply_sizes
→ thumbs.poll → sync_watches → handle_keys
→ menu_bar → toolbar → tree_panel → viewer_panel → central(pane_ui ×2) → typeahead_hint
→ dialogs → вікна синхронізації, дублікатів і журналу (`self.sync.ui`, `self.dupes.ui`, `self.jobs.ui`) → external_drop → drag_tooltip
→ apply(кожна Action з черги) → run_script (кроки сценарію власної кнопки) → зняття фокусу з кнопок → track_window → (закриття) save_config
```
**Правило:** UI-функції нічого не змінюють напряму — кладуть `Action` у `cx.actions` / `self.actions`;
усе виконує `App::apply`. Нова дія = варіант `Action` + гілка в `apply` + кнопка/пункт меню/клавіша.
Фонова робота — окремі потоки (`sizes.rs`, `thumbs.rs`, пошук, синхронізація, дублікати).
**Усі файлові операції** (копіювання, переміщення, видалення, атрибути, посилання, розбиття) — через **чергу `jobs.rs`**: `App::run_op` або `self.jobs.submit(назва, замикання)`; замикання повертає `Option<Undo>` для журналу. Синхронні дії (перейменування, нова тека) записуються через `self.jobs.record`.

## Файли

| Файл | Рядків | Що всередині |
|---|---|---|
| `teka/src/main.rs` | 39 | `main`: вікно, іконка, режим `--write-ico`; список модулів |
| `teka/src/app/chrome.rs` | ~445 | Каркас вікна: `toolbar` (кнопки зі стоковими значками, випадні меню), `fav_bar`, `user_bars`; допоміжні `img/timg/tbtn/toggle/lbl/fit_count` (`pub(super)`); `si::*` — номери стокових значків Windows |
| `teka/src/app/menubar.rs` | ~640 | Рядок меню `menu_bar` (меню + праворуч «Вигляд/Тека/Панелі» з перемикачами й поле «Пошук у …») і механіка вбудованих меню (`mii/miie/msep/msub/mflush`, приховування, порядок, перенесення між групами) |
| `teka/src/copier.rs` | ~400 | Власне копіювання/переміщення: `run`, `Progress` (байти, файли, швидкість, ETA, пауза, скасування), `Conflict`/`Answer` (діалог «Файл уже існує» в `App::replace_dialog`), `unique_name`, `set_prefs` (типова відповідь на конфлікт, зняття «лише читання») + тести |
| `teka/src/preview.rs` | ~170 | IPreviewHandler: `handler_clsid`, `wanted`, `PreviewHost` (дочірнє вікно, `open/place/show`) + тест |
| `teka/src/docview.rs` | ~330 | Неграфічні файли в переглядачі: `open` → `DocView` (Host — обробник Windows, Text — текст з номерами рядків / Markdown), `markdown_ui`, `decode_text`, `viewable` + тест |
| `teka/src/imaging.rs` | ~150 | WIC: `decode_file`, `decode_bytes` (з пам'яті), поворот за EXIF, зменшення (`max`), `IMAGE_EXT`/`is_image` + тест |
| `teka/src/imgview.rs` | ~460 | Переглядач фото: окреме вікно (`show_viewport_immediate`), навігація, масштаб, повний екран, наперед завантажені сусіди (кеш 5), `ViewOut` (видалити, перейменувати, показати в теці, відкрити програмою, `Prefs` — фон/поверх вікон/накладка), Ctrl+1…8, `overlay` (F10), шахівка в `canvas`, `set_prefs` |
| `teka/src/app.rs` | ~1350 | `App`: типи (`Action`, `Dialog`), стан, створення/збереження, кадр `ui`; решта `impl App` — у `app/*.rs` (див. «app.rs і app/ — розділи») |
| `teka/src/panel.rs` | ~410 | `Cx` (контекст UI панелі), рамка панелі: навігація, шлях, вкладки, рядок стану, «Цей ПК» |
| `teka/src/list.rs` | ~562 | Вміст теки: таблиця «Деталі», сітка «Мініатюри», меню вигляду, контекстні меню, клік/перетягування |
| `teka/src/pane.rs` | ~360 | `Loc`, `Row`, `InlineRename`, `Tab`, `Pane`; фільтр, групи, `wild_match` + тест |
| `teka/src/format.rs` | ~160 | `FolderFormat`, `GroupKey`, `ViewMode`, `Formats` (збережені формати тек), `FmtSource` |
| `teka/src/model.rs` | ~300 | `Entry`, читання тек, `SortKey` (стовпці), сортування, групи (`group_of`), форматування |
| `teka/src/sizes.rs` | ~130 | `DirSizes` — фоновий підрахунок розмірів тек з кешем і скасуванням |
| `teka/src/thumbs.rs` | ~105 | `Thumbs` — фонові мініатюри (черга LIFO, кеш текстур) |
| `teka/src/viewer.rs` | ~270 | `Viewer` — панель перегляду: зображення, відомості, властивості, **редагування метаданих** (`meta_editor` → `MetaSave`), текст |
| `teka/src/search.rs` | ~740 | Пошук файлів: `SearchSpec` (кілька тек, виключення, діакритика, архіви, дата/час, уточнення `within`), `SearchJob` (фоновий потік, порції результатів, скасування) + тести |
| `teka/src/filters.rs` | ~560 | Бібліотека фільтрів: `Field`, `Op`, `Cond`, `Node` (групи І/АБО/НЕ, `compile`, `describe`, `uses_props`), `Compiled::matches(&Item)`, `parse_size`; редактор `editor`/`group_ui`/`cond_ui`; вікно `FilterWin` → `FilterOut` + тест |
| `teka/src/findpanel.rs` | ~710 | Панель пошуку внизу вікна: `FindState` (умови, зберігається в teka.json, `spec()`), `FindPanel::ui/follow` (прив'язка «Шукати в» до активної панелі), `FindCx`, `FindOut`, `Output`; пресети й історія + тести |
| `teka/src/columns.rs` | ~300 | Додаткові стовпці: `CATS` (категорії меню), `PROPS` (властивості Windows), `HASHES`, `cat_keys`, `all_keys`, `is_lazy`; `ColLoader` (два фонові потоки: властивості пачками й хеші по одному, кеш) ; `hash_file`, CRC32 + тести | З 0.43: `prop_title(i)` — назва властивості мовою Windows (`win::prop_display_name`, кеш), коли мова «Теки» = мова Windows (`i18n::matches_windows`), інакше `t(…)`.
| `teka/src/copyfilter.rs` | ~240 | Копіювання/переміщення з фільтром: `CopyFilter::collect/ui`, `run` (групи за текою призначення → `copier::run`, спільний Undo) + тест |
| `teka/src/archive.rs` | ~470 | Архіви як теки: ZIP вбудовано; 7z/RAR/TAR/GZ/ISO/CAB… — через `7z.exe` (`mod seven`). `is_archive`, `list`, `extract`, `extract_temp`, `create` (.zip або .7z), `inner_of` + тести |
| `teka/src/cloud.rs` | ~1400 | Хмари (0.37): `Kind` (GDrive/OneDrive/Dropbox ← `Site.cloud`), HTTP через WinINet (`send` — будь-яка адреса, `api` — з ключем доступу, оновленням на 401 і повторами на 429/5xx), вхід `login`/`login_with` (OAuth + PKCE, приймач `localhost:53682`, `answer`), ключі (`TOKENS` у пам'яті, `store_read/store_write` — DPAPI-файл `teka-cloud.dat`), `Ids`/`set_ids`/`ids_of` (ідентифікатори з `NavPrefs`), `fetch_file` (Range у «.part»), `chunks` (вивантаження по 10 МБ); `od_*` (Graph: шляхи `/root:/шлях:`), `db_*` (Dropbox: `Dropbox-API-Arg` — `ascii_json`), `g_*` (Drive: шлях → ідентифікатор, кеш `GIDS`); загальні `list/download/upload/delete/mkdir/rename`; `TEKA_CLOUD_MOCK` — адреси на сервер-імітацію + тести (`mock`) |
| `teka/src/webdav.rs` | ~530 | WebDAV через WinINet (HTTP/HTTPS): `connect` (ім'я/пароль у `InternetConnectW` — вхід Basic/Digest/NTLM робить WinINet; `utf8_auth` — Basic у UTF-8 для кириличних даних), `Conn::list` (PROPFIND, `parse_multistatus` — теги з будь-якими префіксами), `get_file` (Range у «.part»), `put_tree` (MKCOL/PUT, `send_file` — власний Content-Length і повтор на ERROR_INTERNET_FORCE_RETRY), `delete`, `mkdir`, `rename` (MOVE), `parse_http_date`, `encode_path` + тести (`live` — з `TEKA_DAV_LOCAL`) |
| `teka/src/sftp.rs` | ~350 | SFTP (crate `ssh2`): `handshake`, `check_host`/`trust` (known_hosts поруч з exe, `HOSTKEY|…`), `connect` (агент → пароль), `list`, `download`, `upload`, `delete`, `mkdir`, `rename` + тести |
| `teka/src/ftp.rs` | ~470 | FTP через WinINet і диспетчер для `sftp://` (`Site.sftp`): `parse` адрес, `list`, `download`, `upload`, `delete`, `mkdir`, `rename`, паролі (пам'ять + Диспетчер облікових даних) + тести (`live` — вручну з `--ignored`) |
| `teka/src/keys.rs` | ~150 | Перепризначувані клавіші: `COMMANDS` (id, підпис, типово), `combo`, `normalize`, `table`, `binding`, `display` + тест |
| `teka/src/script.rs` | ~150 | Сценарії власних кнопок («@go», «@copyto»…): `Step`, `parse`, `is_script` + тест |
| `teka/src/theme.rs` | ~167 | Теми: `Theme`, `ThemeKind`, `ACCENTS`, палітра `Pal` (**`pal()` — усі кольори інтерфейсу**), `apply` |
| `teka/src/settings.rs` | ~850 | Вікно «Налаштування»: `TOOLBAR` (id кнопок), `Settings`, `SettingsWin` (`ui` — сторінки 0–5), `SettingsOut` (+ `Export`, `Import`), `CATS` (група, сторінка, слова, номер); сторінки 6–16 — `more_pages`; `reset_page`, `Settings::defaults`, `export_backup/import_backup/backup_dir` + тести | Резервні копії (0.43): `BACKUP_DIR` = «Backups» (стала назва; стару теку перейменовує `backup_dir`), `export_named`, `export_to` (+ `SettingsOut::ExportAs`), `auto_backup(keep, force)` — під час запуску (`init.rs`, раз на 20 год) і перед оновленням (`app/update.rs`), зайві автоматичні — `win::recycle_quiet`.
| `teka/src/settings/basic.rs` | ~170 | `keys_page` (**Клавіші**, захоплення поєднання), `nav_page` (Запуск і навігація), `backup_page` (17 — скидання й резервна копія) |
| `teka/src/settings/extra.rs` | ~375 | `extra_pages` — сторінки 18–24: псевдоніми, типи файлів, власні стовпці, власні панелі, **події**, контекстне меню, зовнішні декодери |
| `teka/src/evalcol.rs` | ~840 | Власні стовпці (0.28): `CustomCol`, лексер/розбір (`lex`, `P` — пріоритети операторів), `Val`, `VARS`, `FUNCS`, `ev/bin/call`; набір стовпців `set_cols/ids/title/right/value/col_val`, `sample`, `EXAMPLES`, `help` + тести |
| `teka/src/app/wins.rs` | ~200 | Кілька вікон (0.28): `WinState`, `swap_win`, макрос `all_panes!`, `main_state`, `new_window`, `close_window`, `secondary_windows` (`show_viewport_immediate`) |
| `teka/src/rhaiscript.rs` | ~220 | Сценарії Rhai (0.30): `is_rhai`, `source`, `Snapshot`, `run` → (кроки `script::Step`, рядки print), `HELP` + тест |
| `teka/src/decoders.rs` | ~440 | Власні декодери (0.30): `handles`, `decode`, `psd`, `tga`, `downscale` + тест |
| `teka/src/userbars.rs` | ~100 | Власні панелі й меню (0.29): `UserBar` (назва, місце, видимість, елементи «cmd:»/«c:»/«sep»), `PLACES`, `label`, `tip`, `presets` + тест |
| `teka/src/filetypes.rs` | ~130 | Типи файлів (0.27): `FileType` (назва, розширення, програма, аргументи, підказка), `ext_list/matches`, `for_open`, `tip_for`, `expand_tip`, `open_with` + тест |
| `teka/src/background.rs` | ~420 | Фоновий режим (0.26): `Tray` (значок у треї, меню, `TaskbarCreated`), `quitting`/`show_main`, автозапуск (`set_autostart`, `autostart_enabled`, ключ Run), `DesktopHook` (WH_MOUSE_LL, `is_double`, `desktop_hit`/`DesktopHit`, `check_desktop` — LVM_GETSELECTEDCOUNT), `Welcome` (вікно першого запуску) + тести |
| `teka/src/system.rs` | ~296 | Один примірник (named pipe), `main_window`, `bring_to_front`, `Hotkey` (Ctrl+Alt+E), заміна Провідника (HKCU), адміністратор, `CustomCmd` + `expand_args`/`run_custom` + тест |
| `teka/src/ctxmenu.rs` | ~480 | Пункти «Теки» для правого кліку: `MI` (пункт/роздільник/підменю), `MenuTarget`, побудовники для вибраного, фону, диска, дерева, «Вигляд»; налаштування пунктів (0.32): `KINDS`, `customize`, `catalog` |
| `teka/src/shellmenu.rs` | ~250 | Справжнє меню Windows (IContextMenu/2/3 з crate `windows`): для файлів і для фону теки; перехоплення «Видалити»/«Перейменувати» |
| `teka/src/jobs.rs` | ~330 | Черга операцій (один фоновий потік), журнал, `Undo` (Recycle, MoveBack, Rename, Attrs, Meta), вкладка «Журнал» нижньої панелі (`body`), CSV (`teka-journal.csv`), `copy_job`/`move_job` + тест |
| `teka/src/tools.rs` | ~537 | Мітки (`LABELS`), діалог атрибутів і дат, посилання (ярлик/жорстке/символьне/junction), розбиття/об'єднання, зведення типів, експорт CSV/TSV + тест |
| `teka/src/sync.rs` | ~640 | Синхронізація тек: `compare` (фон), режими, дії по рядках, `plan`/`execute`, вікно `SyncWin` + тест |
| `teka/src/dupes.rs` | ~536 | Пошук дублікатів: `scan` (розмір → хеш перших 64 КБ → хеш усього файлу, або назва), вікно `DupWin` з автопозначенням і видаленням у Кошик; `Opts.archives` (файли в архівах, `md5_any`), кеш MD5 між запусками (`with_cache/save_cache`, `teka-md5.cache`) + тести |
| `teka/src/rename.rs` | ~355 | `BatchRename` — пакетне перейменування (UI + обчислення + `execute`) + тест |
| `teka/src/tree.rs` | ~175 | Ліве дерево тек |
| `teka/src/icons.rs` | ~160 | Кеш маленьких системних іконок, іконка програми, ICO |
| `teka/src/win.rs` | ~1200 | Усі виклики Win32/Shell + тести |
| `teka/src/config.rs` | ~60 | `Config` ↔ `teka.json` поруч з exe |
| `teka/rust-toolchain.toml` | — | набір MSVC для «Теки» (потрібні VS Build Tools) |
| `build.ps1` | — | реліз, ICO, вшивання ресурсів, копія `Teka.exe` |

## app.rs і app/ — розділи (з 0.31 `impl App` рознесено по файлах)

Усі файли `app/*.rs` — це `use super::*; impl App { … }`: поля `App` і приватні методи доступні звідусіль, методи, які викликаються з інших файлів, — `pub(super)`. Новий метод класти у файл за темою.

| Файл | Що там |
|---|---|
| `app.rs` (~350) | Список модулів `app/`, кольори (`accent()`, `dim()`, `hidden()`, `BAR_BLUE/RED`), **`struct App` і поля** (карта стану); `status`, `visible_panes`, `tab`, `tab_mut`, `cur_dir`, `sel`, `items`; `impl eframe::App` → `ui` (опитування за кадр → `window_body`) |
| `app/action.rs` (~265) | `enum Action` (**усі дії**), `enum Dialog`, `ConvForm`, `SelCond`, `DragFiles` (реекспорт `pub use action::*`) |
| `app/init.rs` (~300) | `App::new` (**запуск: налаштування → поля**), `apply_background`, `finish_welcome`, `save_config` (**поля → teka.json**) |
| `app/helpers.rs` (~180) | `request_sizes`, `apply_sizes`, `change_fmt` (**будь-яка зміна сортування/стовпців/груп/вигляду**), `rename_one`, `select_pattern`, `sync_watches`, `sync_linked` |
| `app/util.rs` (~280) | Дрібниці (pub, реекспорт): `uv`, `icon`, `nav_btn`, `mi`, `check`, `frequent`, `home_loc`, `spring_hover/spring_key`; `pub(super)`: `HOTKEYS` (**текст довідки**), `set_wallpaper`, `setup_style`, `format_ui`, `tab_fmts`, `tab_meta` |
| `app/apply.rs` (~30) | `apply` — диспетчер: передає дію обробникам за темами по черзі (кожен повертає `Some(дія)`, якщо вона не його) |
| `app/act_nav.rs` (~420) | `act_nav` — навігація й вкладки: переходи, відкриття, історія, вкладки й групи вкладок, обране, пов'язані панелі |
| `app/act_view.rs` (~210) | `act_view` — вигляд: сортування, стовпці, групи, формати тек, режими показу, панелі, меню, розкладки, вікна |
| `app/act_files.rs` (~435) | `act_files` — файли й виділення: буфер обміну, копіювання, видалення, перейменування, мітки, архіви, **`ContextMenu`** |
| `app/act_tools.rs` (~320) | `act_tools` — інструменти й система: пошук, синхронізація, дублікати, колекції, налаштування, власні кнопки, FTP, термінал, вихід |
| `app/load.rs` (~400) | `poll_inbox` (шляхи від інших запусків), `poll_ops` (черга → журнал), `apply_labels`, `label_rules`, `coll_names`, `collection_entries`, `target_dir`, `poll_changes`, `ensure_loaded` (**підбір формату теки**), `poll_ftp`, `poll_searches` (**запуск/скасування пошуків, знахідки у вкладки**), `poll_columns` |
| `app/find.rs` (~200) | `find_panel` (нижня панель: пошук, журнал, синхронізація), `find_results` |
| `app/input.rs` (~320) | `handle_keys`, `key` (спершу власні кнопки й `keys::table` → `command(id)`; далі стрілки, Enter, Del, Tab, Esc, Shift+F10), `other_dir_quoted`, `command` (**id команди → Action**, спільне для клавіш, панелей і сценаріїв), `is_grid`, `grid_step`, `move_cursor`, `toggle_cursor`, `open_cursor`, `typeahead` |
| `app/scripting.rs` (~305) | `run_script` (кроки `script::Step`, розгортання `@foreach`), `script_subst`, `run_rhai`, `run_rhai_with` (знімок для Rhai), `script_entry`, `script_cond` |
| `app/events.rs` (~185) | Події Rhai: `fire_events` (запуск, вхід у теку — 0.31; завершення операції з `ev_ops` — 0.32), `select_event` (виділення, пауза 0,4 с), `tab_event`, `new_files_event` (0.33), `ev_guard` (5 спрацювань / 2 с), `run_rhai_event` |
| `app/ops.rs` (~380) | `sync_out`, `run_op` (FTP, архіви, черга `jobs`), `submit_dialog` (підтвердження всіх `Dialog`), `reload_all`, `select_new` |
| `app/dialogs.rs` (~650) | `replace_dialog` («файл існує»), `dialogs` (перейменувати, нова тека, пакетне перейменування, шаблон виділення, FTP, довідка…) |
| `app/frame.rs` (~460) | `tree_panel`, `pane_anim`, `central`, `viewer_panel`, `typeahead_hint`, `external_drop`, `drag_tooltip`, `window_body` (**тіло вікна за кадр**), `tool_windows`, `track_window` |
| `app/chrome.rs` (~445) | Панель інструментів, обране, власні панелі; допоміжні функції значків і кнопок |
| `app/menubar.rs` (~680) | Рядок меню (`menu_bar`) і вбудовані меню через `mii`/`msep`/`msub` (закриті меню верхнього рівня — «насухо», `sub_body`) |
| `app/wins.rs` (~250) | Кілька вікон (`WinState`, `swap_win`, `all_panes!`) |

## panel.rs
`Cx` (20: icons, thumbs, sizes, drives, actions, active, dual, hover, text_focus, rects) · `pane_ui` (34) · `nav_bar` (79, ←→↑⟳, фільтр, ✏) ·
`path_bar` (125, хлібні крихти / ввід шляху з виділенням усього) · `crumb_menu` (186) · `tabs_bar` (211) · `status_line` (243) · `drives_view` (293).

## list.rs
`Ev` (події кадру) · `row_view_index` · `cursor_row` · `list_view(…, dir, search)` (47, вибір Деталі/Мініатюри; `search` — вкладка результатів: без скидання файлів, своє меню фону) ·
`details` (59, TableBuilder, групи, перейменування на місці) · `select_stem` · `header_cell` (181, клік — сортування, правий клік — `view_menu`) ·
`cell` (200, **вміст стовпця за SortKey**) · `view_menu` (227, **меню вигляду: режим, розмір мініатюр, стовпці, сортування, групи**) ·
`thumbs_grid` (261, ручна сітка через `show_viewport`, Ctrl+коліщатко) · `item_events` · `finish` (420, вибір/відкриття/перетягування, меню фону) ·
`click_select` · `file_tools_menu` (egui-підменю для головного меню «Інструменти»). Правий клік — лише `Action::ContextMenu`.

## Інші модулі
- **pane.rs**: `Loc{ThisPc, Dir, Search(Box<SearchSpec>, id), Collection(name), Archive(файл, inner), Ftp(сервер, шлях)}` + `is_search/is_virtual/full`; `Tab.expanded` + `load_expanded`, `toggle_expand` (деревоподібний порядок у `refilter`); `SearchInfo` (стан пошуку для рядка стану); `search_format` (стовпці для результатів); `Row{Group, Item}`; `InlineRename`; `Tab` (поля: `entries`, `view` — видимі індекси, `rows` — для малювання, `collapsed`, `selected`, `cursor`, `anchor`, `filter`, `fmt`/`fmt_src`/`sticky`/`fmt_pending`, `rename`, `grid_cols`) + `navigate/go_back/go_fwd/go_up/load/resort/refilter/toggle_group/view_paths/selection/cursor_entry`; `wild_match`.
- **format.rs**: `FolderFormat{sort, asc, cols, group, view, thumb}` + `toggle_col`; `Formats{default, saved}` + `lookup/save/update/remove`; `FmtSource{Tab, Folder, Inherited}`; `key_of`.
- **model.rs**: `Entry` (+`created`, `dir_size`, `size_val()`); `TypeNames`; `list_dir`; `list_subdirs`; `SortKey` (`ALL`, `title`, `width`, `default_asc`); `sort_entries`; `attrs_str`; `group_of`; `civil`; `fmt_size`; `fmt_time`; `plural`; `io_err`.
- **sizes.rs**: `DirSizes::new/get/take_changed/set_wanted/is_wanted/invalidate/clear_under`; `worker`; `dir_size` (без переходу за junction).
- **thumbs.rs**: `Thumbs::new/poll/get(path, px, mtime)`; `mtime_key`; `worker` (COM STA).
- **viewer.rs**: `Viewer::ui`; `TEXT_EXT`; `load_text` (BOM UTF-16/UTF-8, інакше ANSI через `win::decode_ansi`); `group_digits`.
- **search.rs**: `Kind`; `SearchSpec` (+`title`, `roots`, `Default`); `strip_diacritics`; `TextRule`/`Fold` (шаблони, слова, повний збіг, regex); `Matcher` (`name_ok`, `date_ok` з датою/часом доби, `excluded`); `run` (обхід кількох тек у ширину, виключення, архіви через `search_archive`, лічильник тек без доступу); `run_within` (уточнення); `accept`/`accept_virtual`/`kind_ok`/`size_ok`; `es_exe`, `es_query_in`, `run_everything` (по одній теці); `file_contains` (UTF-8/UTF-16/ANSI або «вважати UTF-8», regex); тести.
- **findpanel.rs**: `FindState` (усі поля панелі, `Default` з виключеннями `DEFAULT_EXCLUDE`, `reset_conditions`, `spec`, `remember`); `FindPanel::new/follow/ui` (заголовок: пресети, скинути, стан, ✕; `conditions` — ліва частина; `where_ui` — права); у `App`: поля `find`, `find_open`, `coll_jobs`; `find_panel` (малює `Panel::bottom`, обробляє `FindOut`), `find_results` (куди виводити: замінити вкладку / інша панель / нова вкладка / колекція через `coll_jobs` у `poll_searches`).
- **copyfilter.rs**: `CopyFilter` (шаблон, крім, розмір у КБ, дні, перемістити, структура); `collect` (обхід вибраного → пари файл/тека); `run`; у `App`: `Action::StartCopyFilter`, `Dialog::CopyFilter` (виконання — у черзі `jobs`).
- **archive.rs**: віртуальні шляхи елементів архіву — `<архів>\<внутрішній шлях>`; `App::run_op` розпізнає їх (предок — файл-архів) і замість копіювання робить `extract`. `mod seven`: `exe()` (PATH, зокрема псевдонім NanaZip, або Program Files), `items` (`7z l -slt -sccUTF-8`, `parse_list`), `extract` (у тимчасову `.teka-7z-*` всередині призначення, потім `move_merge`), `create` (`7z a`). Пароль — `-p` порожній, щоб 7z не чекав введення.
- **ftp.rs**: віртуальні шляхи елементів — `ftp://user@host:port/шлях/назва` (PathBuf з «/»); `Loc::Ftp(base, path)`; перелік — у потоці з `App::ensure_loaded` (`tab.error = ftp::LOADING`, поки йде), результат — `poll_ftp`. Пароль не пишеться в `teka.json`: `remember_password` (пам'ять, за бажанням `win::cred_write` «Teka:<base>»), `password` (пам'ять → анонім → `win::cred_read`). Помилка входу → `NEED_PASSWORD`.
- **keys.rs / script.rs**: id команд з `keys::COMMANDS` спільні для клавіш і сценаріїв; дію дає `App::command`. Сценарій — текст «Програми» власної кнопки, що починається з «@», по команді в рядку; `App::run_script` після кроку-переходу чекає, доки тека завантажиться.
- **theme.rs / settings.rs / system.rs**: див. таблицю файлів. Кольори брати з `crate::theme::pal()` (і `app::accent()/dim()/hidden()`), не зашивати `Color32::from_rgb`.
- **ctxmenu.rs**: `MI{Item, Sep, Sub}` + `item`; `MenuTarget{Selection, Background, VirtualBg, Drive, Tree}`; `view_items`, `selection_items`, `background_items`, `drive_items`, `tree_items` (**усі пункти правого кліку «Теки»**).
- **shellmenu.rs**: `Picked{Nothing, Invoked, Delete, Rename, Teka(Action)}`; `show(files, background, extended, intercept, extra)` — **одне спільне нативне меню**: пункти Windows (ID 1..0x7FFF) + роздільник + пункти «Теки» (`append`, ID від `TEKA_ID` 0x8000); модальний цикл Windows; `context_menu` (SHParseDisplayName → SHBindToParent → IShellFolder::GetUIObjectOf, або SHBindToObject → CreateViewObject для фону); `subclass_proc` (на час меню пересилає WM_INITMENUPOPUP/DRAWITEM/MEASUREITEM/MENUCHAR у HandleMenuMsg2 — без цього порожні «Надіслати», «Створити»); `InvokeEx` (власна копія CMINVOKECOMMANDINFOEX).
- **jobs.rs**: `Undo` (+`run`); `JobState`; `Jobs::new/submit/record/poll/busy/running_title/last_undoable/undo/ui`; `JournalEntry`; `JobsOut`; `copy_job`, `move_job` (обчислюють відміну); тест.
- **tools.rs**: `LABELS`, `label_color/name/key`; `AttrDlg` → `AttrPlan` → `apply_attrs` (повертає `Undo::Attrs`); `parse_time`; `LinkKind` + `make_links`; `SplitDlg`, `split_file`, `join_parts`, `join_files`; `type_summary`, `summary_ui`; `export_rows`, `write_csv`, `to_tsv`; `DlgOut`; тест.
- **sync.rs**: `Mode{Update, Mirror, TwoWay}`; `DiffKind`; `SyncAction`; `Meta`; `Item` (+`valid_actions`); `default_action(kind, mode)` (**правила режимів**); `Opts`; `list`, `newer` (допуск 2 с), `same_content` (побайтово); `compare`; `Plan` + `plan` + `execute` (копіювання через `win::copy_pairs`, видалення — у Кошик); `SyncWin::new/ui/table/run/poll/summary`; `SyncOut{Close, Done}`; тест.
- **dupes.rs**: `Method{Content, Name, NameSize}`; `Opts`; `DupFile`; `Group` (+`wasted`); `hash_file` (2×SipHash = 128 біт); `regroup`; `scan`; `DupWin::new/start/poll/ui/table/auto_mark/marked`; `Keep`; `DupOut{Close, Reveal, Deleted}`; тест.
- **rename.rs**: `BatchRename::new/compute/plan/ui`; `CaseMode`; `Outcome`; `apply_case`; `execute` (два етапи через тимчасові назви; повертає список для відміни).
- **tree.rs**: `Tree{cache}` + `clear/invalidate/ui/node`; `TreeCx`; `section`; `item`.
- **icons.rs**: `Icons::for_entry/folder/real/clear_per_file`; `PER_FILE`; `app_icon`, `write_ico`.
- **win.rs**: `init`; диски (`DriveKind`, `DriveInfo`, `drives`, `seek_penalty`); shell (`display_name`, `type_name`, `icon_rgba`); `cmp_logical`, `expand_env`, `folders::*`, `known_folder`, `open`, `open_with`, `properties`, `open_terminal`, `open_recycle_bin`; `FileOp` + `file_op`; буфер (`clipboard_*`); `key_down`; час (`local_parts`, `local_time_string`, `local_day`); `copy_pairs` (FOF_MULTIDESTFILES, без питань про заміну), `set_attrs`, `set_times` (і для тек), `local_to_system`, `create_shortcut` (IShellLinkW/IPersistFile, ручні vtable), `hard_link`, `symlink`, `junction` (`mklink /J`), `save_file_dialog` (GetSaveFileNameW), `file_properties` (IPropertyStore → локалізовані назви й значення), `META_FIELDS`, `read_meta`, `write_meta` (GPS_READWRITE, SetValue/Commit), `stars_of`, `cred_read`/`cred_write` (Диспетчер облікових даних), `confirm` (MessageBox Так/Ні), `run_verb`, `com_init`, `thumbnail` (IShellItemImageFactory, ручна vtable), `hbitmap_rgba`, `decode_ansi`; `mod tests`. З 0.43: `prop_display_name`, `open_file_dialog`, `recycle_quiet`; файлові діалоги мають власника `GetActiveWindow()`.
- **config.rs**: `Config{tabs, active_tab, active, dual, tree, hidden, favorites, window, formats, folder_sizes, viewer, labels, collections, theme, toolbar_hidden, custom (+`key`), hotkey, layouts, keys}`; `LayoutSave`; `Collection{name, paths}`.

## Рецепти «де змінювати»

| Хочу… | Куди |
|---|---|
| Новий текст в інтерфейсі | Українською в коді: у помічниках як є, деінде — `crate::i18n::t("…")` або `crate::tr!("… {}", x)` замість `format!`; переклад — пара `uk:`/`en:` у `teka/assets/lang/en.txt` (тест `english_is_complete` нагадає) |
| Ширина стовпців «Деталей» / «Цей ПК» | Усі стовпці — `Column::exact`; «Назва» — `FolderFormat::name_width` (збережена або решта місця); перетягування межі (`resize` у `list.rs`/`panel.rs`) спершу записує поточну ширину «Назви», потім змінює лише свій стовпець |
| Назва теки на екрані (локалізована) | `icons::shown_name(шлях, атрибути, назва)` — для тек з desktop.ini `win::display_name`, кеш; `Entry.name` лишається справжньою назвою (перейменування, сортування, фільтри) |
| Нову мову | `teka/assets/lang/<код>.txt` (копія `en.txt` з кодом мови) + рядок у `i18n::LANGS` + ідентифікатор мови Windows у `system_lang`; форми множини — гілка в `plural_form`; кома чи крапка — `decimal_comma`. Тест `languages_match_english` звіряє рядки й підстановки |
| Нову команду | `Action` → гілка в обробнику за темою (`app/act_*.rs`; дію без гілки ловить `debug_assert` у `apply`) → `menu_bar` / `toolbar` / `ctxmenu.rs`; клавіша — рядок у `keys::COMMANDS` + гілка в `App::command` (тоді вона ж доступна в сценаріях як «@id») |
| Новий формат архіву | розширення в `archive::SEVEN_EXT` (усе, що вміє 7z) |
| Нову команду сценарію | варіант `script::Step` + `parse` + гілка в `App::run_script` |
| Нове поле метаданих | рядок у `win::META_FIELDS` (GUID формату, pid, тип) — редактор у viewer.rs підхопить сам |
| Нову умову фільтра | `filters.rs`: поле в `Field`/`FIELDS`, дії в `ops_for`, розбір у `compile_cond`, перевірка в `leaf`, поле вводу в `cond_ui` |
| Новий стовпець | поле в `Entry` (заповнити в `list_dir`) → варіант `SortKey` (+ `ALL`, `title`, `width`) → `sort_entries` → `list::cell` |
| Новий спосіб групування | `GroupKey` (+ `ALL`) → `model::group_of` |
| Новий режим вигляду | `ViewMode` → `list::list_view` + функція малювання → `view_menu` |
| Щось у формат теки | поле `FolderFormat` (`#[serde(default)]`) → змінювати лише через `App::change_fmt` |
| Новий тип панелі | варіант `Loc` (`pane.rs`: `title/parent/full/to_config`) → гілки в `panel::pane_ui`, `path_bar`, `crumb_menu`, `tabs_bar`, `status_line` → `Tab::load`; приклад — `Loc::Search` |
| Нове інструмент-вікно (як синхронізація/дублікати) | модуль з `XxxWin::ui(ctx) -> Option<XxxOut>` + поле `Option<XxxWin>` в `App` + обробка в `update` + блок у `handle_keys` і зняття фокусу |
| Пункт правого кліку | `ctxmenu.rs` (відповідний `*_items`); правий клік у list.rs/panel.rs/tree.rs лише кладе `Action::ContextMenu(pane, MenuTarget)`; обробка — гілка `ContextMenu` в `app/act_files.rs` (після побудови — `ctxmenu::customize`). Новий пункт з'явиться на сторінці налаштувань сам (`catalog`), якщо він є хоча б в одному зразку виділення |
| Колір / нову тему | `theme.rs` (`Pal` + `palette`), використання — `crate::theme::pal().поле` |
| Кнопку панелі інструментів | `settings::TOOLBAR` (id+підпис) і масив `buttons`/`toggles` в `App::toolbar` |
| Нове налаштування у вікні «Налаштування» | поле `settings::Settings` + сторінка в `SettingsWin::ui` + поле `Config` + обробка `SettingsOut::Changed` в `App::update` |
| Аргумент командного рядка | `main.rs` (до `win::init`), шляхи → `App::new(…, startup)` → `poll_inbox` |
| Нову файлову операцію | функція `… -> Result<Option<Undo>, String>` (tools.rs) → `self.jobs.submit(назва, move || …)` у `apply`; новий вид відміни — варіант `Undo` + гілка в `Undo::run` |
| Пункт головного меню / кнопку панелі інструментів | меню — `app/menubar.rs`, кнопки — `app/chrome.rs` (`mii` — пункт зі значком, `tbtn` — кнопка; значок — `self.icons.stock(ctx, si::…)`); id кнопки — у `settings::TOOLBAR` |
| Новий режим вигляду списку | `format::ViewMode` + малювання в `list::thumbs_grid` (гілка `mode`) + пункт у `view_menu` + `keys::COMMANDS` |
| Нове налаштування поведінки | `config::NavPrefs` (+ `Default`) → `settings::nav_page` → використання через `self.nav` |
| Анімацію | `App::pane_anim` (прогрес на панель) → `Cx.anim` → `panel::pane_ui` (зсув/прозорість), `drives_view` (смуги) |
| Формат зображення для переглядача | `imaging::IMAGE_EXT` (декодує WIC — потрібен кодек Windows) |
| Пункт у головному меню «Інструменти» | `list::file_tools_menu` (egui) — і той самий пункт у `ctxmenu::selection_items` |
| Новий тип віртуальної панелі | як `Loc::Collection`: варіант `Loc` + `is_virtual` + гілки (компілятор покаже всі `match`) + наповнення в `App::ensure_loaded` |
| Нове правило синхронізації | `sync::default_action` (режими), `compare` (як визначається відмінність) |
| Нову умову пошуку | поле `SearchSpec` → `Matcher`/`accept` (search.rs) → поле в `FindState` + `spec()` + `conditions`/`where_ui` (findpanel.rs) |
| Новий стовпець | простий — варіант `SortKey` (model.rs: `title`, `width`, `sort_entries`) + `cell` (list.rs) + `columns::cat_keys`; властивість Windows — лише рядок у `columns::PROPS` (у кінець!) |
| Пункт меню заголовка стовпців | `header_menu` / `columns_menus` (list.rs); те саме для нативного меню — `ctxmenu::view_items` |
| Нову кнопку панелі інструментів | id у `settings::TOOLBAR` → гілка в `match id.as_str()` у `toolbar` (app/chrome.rs); порядок — `settings::toolbar_items` |
| Вміст панелі перегляду | `viewer.rs` (`Viewer::ui`) |
| Новий Win32-виклик | функція в `win.rs`; фіча `windows-sys` → `teka/Cargo.toml`. crates з `windows-link`/raw-dylib тепер можна (набір MSVC) |
| COM-інтерфейс | crate `windows` (фіча модуля в `teka/Cargo.toml`), приклади — `win::thumbnail`, `win::file_properties`, `shellmenu.rs` |
| Довгу операцію | фоновий потік як у `sizes.rs` / `thumbs.rs` / `run_op` |
| Налаштування, що зберігається | `config.rs` + `App::new` + `save_config` |
| Колір/шрифт | константи вгорі `app.rs`, `setup_style` |

## Збирання й перевірка
- `build.ps1` — реліз у `Teka.exe` (перезапускає відкриту копію).
- Тести: у `teka\` з env як у `build.ps1` — `cargo test` (win.rs, rename.rs, pane.rs, search.rs, sync.rs, dupes.rs, tools.rs, jobs.rs, archive.rs, system.rs, keys.rs, script.rs, ftp.rs). Мережеві перевірки FTP — `cargo test ftp -- --include-ignored` (ftp.gnu.org; запис — з `TEKA_FTP_LOCAL=ftp://test:pw@127.0.0.1:2121` і будь-яким локальним FTP-сервером).
- Ручна перевірка зі знімками: **знімати лише прямокутник вікна «Теки»** (не весь екран — там можуть бути особисті вікна користувача). Головне вікно шукати за класом `Window Class` (коли відкрите меню Windows, `MainWindowHandle` вказує на вікно меню `#32768`).
-  запустити, клавіші, `CopyFromScreen`. **SendKeys при українській розкладці шле латинські літери без фізичної клавіші** — для Ctrl+літера використовувати `keybd_event` з VK-кодом.

### Додано в 0.24
- `pane.rs`: `CmpSel`, `compare_select` (порівняння панелей), `builtin_aliases`, `resolve_alias` + тести `cmp_tests`.
- `app.rs`: `Action::CompareSelect/SelectEmptyDirs/TogglePower/ToggleDriveButtons/ToggleLink`; `App::toggle_cursor` (пробіл/Insert), `App::sync_linked` (поля `linked`, `link_prev`); псевдоніми — на початку `Action::GoPath`.
- `panel.rs`: `drive_bar` (кнопки дисків), `Cx.power/drive_buttons` («🔗» з 0.38 — у рядку меню).
- `settings.rs`: сторінка 18 «Псевдоніми тек» (`NavPrefs::aliases`); `power_select`, `drive_buttons` — на сторінці «Відображення».

### Додано в 0.25
- `tools.rs`: `STATUSES`, `status_glyph/status_name`; `model.rs`: `Entry.status`, `SortKey::Status`; `config.rs`: `Config.status_marks`; `app.rs`: `Action::SetStatus`, `apply_labels(…, marks, …)`; меню — `list::file_tools_menu`, `ctxmenu::status_items`; фільтри — `Field::Status`, `Test::Status`, `Item.status`; пошук — `SearchSpec.statuses`.
- `jobs.rs`: `JournalEntry` (дата, час, тривалість, подробиці, `csv()`), `submit_d`, `detail`, `set_log/log_path/append_csv`, `Jobs::body` (вкладка журналу) замість вікна; `JobsOut::Status`.
- `findpanel.rs`: `FindPanel.tab`, `FindCx.tabs` — вкладки нижньої панелі; `app.rs` `find_panel` малює журнал (`jobs.body`) і синхронізацію (`SyncWin::panel`); `App::sync_out`.
- `sync.rs`: `SyncWin.docked/table_h`, `body`, `panel`, `SyncOut::Dock`.
- `imaging.rs`: `transform_crop`, `save_fmt`, `save_rgba`; `win.rs`: `clipboard_set_image` (CF_DIB).
- `imgview.rs`: виділення (`sel`, `sel_drag`, `sel_mode`, `sel_px`), `rendered`, `copy`, `crop_save`, `note`; hex — `hex`, `load_doc`, `toggle_hex`; панель інструментів переноситься (`horizontal_wrapped`).
- `docview.rs`: `DocView::Hex`, `HexSrc`, `hex`, `hex_line`, `hex_read` (шматки по 64 КБ); двійкові файли без обробника → hex.

### Додано в 0.26
- `background.rs` — див. таблицю файлів. `app.rs`: поля `tray`, `desk`, `started_bg`, `hide_frames`, `welcome`; `apply_background` (трей/хук/автозапуск за `NavPrefs`), `finish_welcome`; у кінці `ui` — `take_shown` → `Visible(true)`, закриття при `tray` → `CancelClose` + `Visible(false)`.
- `config.rs`: `NavPrefs.background/autostart/desktop_dbl`, `Config.welcomed`. `settings.rs`: сторінка 5 «Система» — блок «Фоновий режим».
- `system.rs`: `remember_main`, `take_shown`, `bring_to_front` показує сховане вікно (AttachThreadInput), `pipe_name` з хешем шляху exe, повідомлення `--background` ігнорується; `reg_get/reg_delete_value` з назвою значення. `main.rs`: `--background`, повторний запуск без шляху → показати наявний примірник.
- Рецепт: нова дія з трею — пункт у `tray_menu` (номер команди) і обробка в `match cmd`.

### Додано в 0.27
- `filetypes.rs` — див. таблицю; `NavPrefs.file_types`, сторінка налаштувань 19 «Типи файлів» (`more_pages`); `App::apply` — гілка `Action::Open` з `filetypes::for_open`; підказка — `list::info_tip` (`Cx.file_types`).
- Вкладки: `NavPrefs.tabs_top` → `Cx.tabs_top` → `panel::pane_ui` (вкладки в `Panel::top`, рядок стану окремо внизу). Групи: `config::TabGroup`, `Config.tab_groups`, `App.tab_groups`; `Action::SaveTabGroup/OpenTabGroup/DeleteTabGroup`, `Dialog::TabGroupName`; меню — `panel::tab_groups_menu` (у контекстному меню вкладки, `Cx.tab_groups` — назви).
- Друк: `list::print_html` (HTML зі стовпцями вкладки через `cell_text`), `Action::PrintList` (файл `%TEMP%\teka-print.html` → `win::open`), команда `print` (Ctrl+P) у `keys::COMMANDS`, пункт у меню «Файл» (`app/chrome.rs`).
- Докачування: `ftp::part_name/part_path/resume_offset/finish_part/remote_size/get_file/put_file` (REST/APPE), `sftp::get_tree/put_tree` (seek у «.part»).
- `background::request_quit` — для `Action::Exit`.

### Додано в 0.28
- Власні стовпці: `evalcol.rs` (див. таблицю); `SortKey::Custom(id)` — `model.rs` (`title/width/right`, `sort_entries` кладе значення в `extra`, `group_of`), `list.rs` (`cell_text`, `cell`); категорія `columns::CAT_CUSTOM` («Власні») у `CATS`/`cat_keys` (у фільтрах пропускається); `NavPrefs.custom_cols`; сторінка налаштувань 20 (`more_pages`), `Action::SettingsPage(u8)`; у `list::columns_menus` — пункт «Налаштувати власні стовпці…».
- Кілька вікон: `app/wins.rs`; поля `App.wins/parked/cur_win/next_win/close_cur/ui_win`; `App::ui` = глобальні опитування → `window_body(root, ctx, main)` (клавіші, меню, панелі, `tool_windows`, дії) → переглядач фото → `secondary_windows`; `tool_windows` — діалоги, синхронізація, фільтри, налаштування, дублікати. `Action::NewWindow/CloseWindow`, команди `new_window` (Ctrl+N) і `close_window` у `keys::COMMANDS`, пункти в меню «Файл» (`app/chrome.rs`).

### Додано в 0.29
- Власні панелі: `userbars.rs`; `NavPrefs.user_bars`; `App::user_bars` (chrome.rs — Panel top/bottom/left або `egui::Window`), власні меню й «Панелі ▾ → Власні панелі» — у `menu_bar`; `Action::ToggleUserBar/UserItem`; сторінка налаштувань 21 (`more_pages`).
- Відновлення вікон: `Config.extra_windows`, `App::extra_windows` і `wins::restore` (app/wins.rs), `WinState::new`; `NavPrefs.restore_windows` (сторінка 4).
- Сценарії: `script::Step::{ForEach, Next, Item, SelectWhere, Rename}`, `script::expand_exprs`; у app.rs — `run_script` (розгортання циклу), `script_subst` ({item}, {item_name}, {=…}), `script_entry`, `script_cond` («=вираз»), поле `App.script_item`; `evalcol::Compiled::eval_blank`, `Val::truthy` — pub.

### Додано в 0.30
- Меню: `mii` у app/chrome.rs враховує `MENU_SCOPE/MENU_EDIT/MENU_HIDDEN` (thread_local), `take_menu_toggle`, `MENU_EDIT_LABEL`; `App.menu_edit`, `Action::ToggleMenuEdit`; застосування позначки — після `self.menu_bar(root)` в app.rs; `NavPrefs.menu_hidden`.
- Rhai: `rhaiscript.rs`; `App::run_rhai` (app.rs), гілка в `Action::RunCustom`; нові `script::Step::{SelectPaths, TransferPaths, RenamePath, Recycle, MkDir}` і `script::command_id`; довідка й приклад — settings.rs (сторінка власних кнопок).
- Декодери: `decoders.rs`; `imaging::IMAGE_EXT` (+psd, psb, tga…), `decode_file/decode_for`, `thumbs::worker`.

### Додано в 0.31
- Розділення `app.rs` на `app/{apply,load,find,input,scripting,events,ops,dialogs,frame}.rs` — код перенесено без змін (скрипт `split031.py`), методи — `pub(super)`.
- Порядок пунктів меню: `chrome.rs` — `MenuItem`, `MENU_STACK` (групи), `mflush` (малювання групи в порядку `MENU_ORDER`, у режимі редагування — ▲▼), `msep`, `msub`, `miie` (пункт з `enabled`), `order_items` (+ тест), `take_menu_reorder`, `take_menu_clicks`; `NavPrefs.menu_order`; `Action::ResetMenus`.
- Події: `app/events.rs`; `NavPrefs.events_on/ev_start/ev_enter`; поля `App.ev_started/ev_prev/ev_times`; `rhaiscript::Snapshot.event` і функція `event()`; сторінка налаштувань 22.
- Зовнішні декодери: `decoders::ExtDecoder`, `set_ext`, `ext_for`, `run_ext`, `run_ext_bytes`, `presets` (+ тест з `cmd copy`); `imaging::is_image/decode_file/decode_for`, `thumbs::worker`; `NavPrefs.ext_decoders`; сторінка налаштувань 23.

### Додано в 0.32
- `apply` розбито на `app/act_{nav,view,files,tools}.rs` (скрипт `split032.py`; гілки перенесено без змін, `return;` → `return None;`).
- Події: `NavPrefs.ev_select/ev_op`; `App.ev_sel` (відбиток виділення, час, чи спрацювало), `App.ev_ops` (завершені операції з `poll_ops`); `Jobs::poll` повертає `(помилки, [(назва, помилка, секунди)])`; `rhaiscript::Snapshot.data` і функція `event_data()`; `run_rhai_with(…, event, data)`.
- Контекстне меню: `ctxmenu::{KINDS, MORE, MenuTarget::kind, label_of, hide_key, customize, catalog}` (+ тест `customize_menu`); `NavPrefs.ctx_hidden` («вид/назва»), `NavPrefs.ctx_order` (вид → назви); сторінка налаштувань 24 («Список файлів → Контекстне меню»).
- `model::Entry::blank()` (раніше — у evalcol).

### Додано в 0.33
- `app/chrome.rs` → `chrome.rs` (панелі) + `menubar.rs` (рядок меню й механіка меню); `settings.rs` → `settings.rs` + `settings/basic.rs` + `settings/extra.rs` (скрипт `split033.py`, код без змін).
- Перенесення між групами: `menubar.rs` — `Grp` (група: пункти й стабільний ключ), `MenuItem.home`, `MENU_PLACE`, пули `MENU_POOL/MENU_POOL_PREV`, групи кадру `MENU_SEQ/MENU_SEQ_PREV` (зберігаються для кожного вікна в `MENU_FRAMES`), `neighbour` (+ тест `menu_neighbours`), `MenuMove`, `take_menu_move` (застосовується в `window_body`, frame.rs); `NavPrefs.menu_place`.
- Події: `NavPrefs.ev_tab/ev_new`; `App.ev_tab` (вікно, uid вкладки), `App.ev_new` (знімок вмісту теки з `poll_changes`); `tab_event`, `new_files_event`, `ev_guard` в app/events.rs.

### Додано в 0.34
- `app.rs` → `app.rs` + `app/{action,init,helpers,util}.rs` (скрипт `split034.py`, код без змін; `pub use action::*`, `pub use util::*`).
- Власні кнопки в контекстному меню: `CustomCmd.in_ctx` (system.rs), стовпець «Пр. клік» на сторінці власних кнопок; `ctxmenu::with_custom` (група перед «Ще «Теки»») — викликається в гілці `ContextMenu` (act_files.rs) для `Selection`/`Background`; `ctxmenu::catalog(kind, customs)`.
- Перенесення між меню: `menubar.rs` — `MENU_DRY`, `msub` будує закрите меню верхнього рівня в невидимому `Ui` (`UiBuilder::invisible`), `sub_body`; `neighbour` переходить через межі верхнього рівня (рівень 1) для груп рівня 2.

### Додано в 0.35
- WebDAV: `webdav.rs`; `ftp::Site.dav` (0/1 — http/2 — https), `ftp::SCHEMES` (ftp/sftp/dav/davs з типовими портами), `scheme_of`, `strip_scheme` (підписи вкладок, рядка шляху, адресної книги); диспетчер у `ftp::list/download/upload/delete/mkdir/rename`. Діалог підключення: `Dialog::FtpConnect.proto` (0 FTP, 1 SFTP, 2 dav, 3 davs).
- Власні кнопки в меню дерева/дисків: `Action::RunCustomOn(i, шлях)`, `ctxmenu::with_custom(…, on)`, `App.rhai_target` (вузол замість виділення в `run_rhai_with`); @сценарій — обгортка `Step::Item(шлях)` … `Step::Item("")`.
- Підменю: `menubar::msub` будує «насухо» будь-яке закрите меню/підменю (`MENU_DRY.replace`), `neighbour` — наступна група в порядку меню на будь-якому рівні.
- CI: `.github/workflows/ci.yml` (windows-latest: `cargo test --release --locked`, `build.ps1`, артефакт; ubuntu: реліз `vX.Y.Z`, якщо його ще немає, опис — «### Нове в X.Y» з DOCS.md). `build.ps1` бере версію з `teka/Cargo.toml` і поважає заданий `CARGO_TARGET_DIR`.

### Додано в 0.36
- WebDAV: без `INTERNET_FLAG_NO_AUTH` — WinINet сам відповідає на 401 (Basic/Digest/NTLM/Negotiate) з даними з `InternetConnectW`; `Conn.utf8_auth` — випереджальний Basic у UTF-8, якщо ім'я чи пароль не ASCII; `send_file` — `Content-Length` заголовком (файли > 4 ГБ) і повтор тіла на `ERROR_INTERNET_FORCE_RETRY`; `upload` спершу робить `stat` теки (вхід — на легкому запиті).
- `ftp::kind_label(url)` — тип сервера (дерево «Сервери», стовпець в адресній книзі). Меню «FTP» перейменовано на «Сервери» (`menubar.rs`; ключі груп — за пунктами, тож збережені налаштування меню не губляться). Кнопка «Nextcloud» — `dialogs.rs`, `Dialog::FtpConnect`.

### Додано в 0.37
- Хмари: `cloud.rs`; `ftp::Site.cloud` (1 gdrive, 2 onedrive, 3 dropbox), `ftp::SCHEMES` доповнено `gdrive/onedrive/dropbox` (порт 0; «хост» — назва облікового запису), `kind_label` — назви сервісів; диспетчер у `ftp::list/download/upload/delete/mkdir/rename`.
- Діалог підключення: `Dialog::FtpConnect.proto` 4–6 — хмари (поле «Обліковий запис», без пароля; гілка `proto >= 4` в `ops.rs`). `Dialog::CloudLogin { base }` — відкривається з `poll_ftp`, коли список хмари повертає `NEED_PASSWORD`; «Увійти через браузер» → `jobs.submit(cloud::login)`; після входу `cloud::take_logged_in()` у `poll_ftp` перечитує вкладки (перемальовування — `cloud::set_waker`).
- Налаштування: сторінка 25 «Запуск і навігація → Хмарні сховища» (`settings/extra.rs`), поля `NavPrefs.cloud_gdrive/cloud_gdrive_secret/cloud_onedrive/cloud_dropbox`; `cloud::set_ids` у `App::new` і після «Застосувати» (`frame.rs`). Прибирання хмари з адресної книги → `cloud::logout`.

### Додано в 0.37.1
- «Цей ПК»: `panel::drives_view` — `TableBuilder` + спільний `list::header_cell` (тепер `pub(crate)`, останній аргумент — меню заголовка: `header_menu` для тек, `drives_menu` для дисків). Стовпці — `SortKey::DriveFree/DriveUsed/FileSys` (+ `Size`, `Type`), текст — `drive_text`, сортування всередині групи типу диска — у `drives_view`. Формат — `App::drives_fmt` / `Config.drives_fmt` (`FolderFormat::drives()`): `ensure_loaded` ставить його вкладці «Цей ПК», `change_fmt` для «Цей ПК» пише туди, а не в `sticky`/формат теки.
- `panel::pane_ui`: анімація переходу стискає `max_rect` усередині панелі (не `translate`). Рядок шляху: зі «слідом» — `scroll_to_rect` від поточної частини замість `stick_to_right`.

### Додано в 0.38
- `teka/src/findex.rs` — власний індекс файлів. `Vol` (корінь, `recs: Vec<Rec>` — батько/назва/прапорці, `names`, `map` хеш (батько, назва малими) → запис; батько завжди має менший номер), `add/add_path/del_path/resolve/path_of`, `scan_into/build` (обхід), `candidates_in` (один прохід: стан «поза текою / видимий / у прихованій теці»), `apply_ops` + `ops_of/ops_for_new` (події notify → `Op::Add/Del`), `encode/decode` (файл `teka-index.dat`). Спільний стан — `STATE: RwLock<State>`, фоновий потік `worker` (читання файлу → стеження → обхід → цикл подій; покоління `GEN` зупиняє старий потік). Назовні: `apply_prefs/configure`, `enabled`, `status`, `candidates`, `rebuild`, `roots_of`, `fixed_drives`.
- `search.rs`: `SearchSpec.own_index`, `run_index` (кандидати з індексу → `metadata` → `accept`), `Matcher::excluded_deep`; `run` тепер отримує список тек (ті, яких немає в індексі).
- Налаштування: `NavPrefs.index_on/index_roots/index_refresh`, сторінка 26 у `settings/extra.rs` (`SettingsWin.index_new`); виклик `findex::apply_prefs` — `app/init.rs` (запуск) і `app/frame.rs` («Застосувати»). Стан індексу під панеллю пошуку — `findpanel.rs`.
- Поле пошуку рядка меню (`menubar.rs`, id `quick-search`, `App.quick_search/focus_quick`) замінило фільтр панелі: без фокуса показує `Tab::filter` активної вкладки, зміна → `Action::QuickFilter`, Enter → `Action::QuickSearch` (теки — `App::search_roots` у `app/find.rs`, спільна з нижньою панеллю), `Action::FocusFilter` ставить фокус у це поле. `Tab::filter/refilter` лишилися (сценарії `@filter`).
- `panel.rs` `nav_bar`: праворуч від рядка шляху — `pane_btn` (значки Lucide): `Action::ClosePane(pi)`, `SwapPanes`, `Navigate(1 - pi, loc)`. «Пов'язати панелі» — `toggle(…, "link", …)` у `menubar.rs` і пункт меню «Панелі»; `Cx.linked` прибрано.
- `FindPanel::relink` — «Шукати в» знову за активною панеллю (під час відкриття панелі й у `FindPanel::new`).
- Значки замість символів-емодзі (`menuicons.rs`): таблиця `GLYPHS` (символ на початку підпису → значок Lucide), `split`, `gbutton/gbutton_c/gbtn` (кнопка), `gtab` (вкладка-перемикач), `gmenu` (кнопка-меню), `glabel` (напис), `gimage` (сам малюнок), `icon_color`. Підпис у коді лишається «🔍 Шукати», а малюється значок. `nav_btn` (util.rs) і `tbtn` (chrome.rs) користуються цим самі. `Loc::title()` більше не має символів на початку — значок вкладки додає `tabs_bar` (panel.rs).
- Рядок меню праворуч (`menubar.rs`): `right_fit(ширина)` → `RightFit { toggles, search, collapsed }`; меню «Вигляд», «Тека», «Панелі» — замикання `m_view/m_folder/m_panes(ui, a)`, які малюються або кнопками рядка, або підменю в «»».
- Поділ панелей (`frame.rs` `panes`): не `egui::Panel`, а власний — частка в тимчасових даних egui (`pane-split`), `split_len(частка, довжина, мінімум)` дає розмір першої панелі; межа — `ui.interact` (перетягування, подвійний клік — навпіл); панелі малюються в `scope_builder(max_rect)` з власним кліпом.
- Значки тек (`icons.rs`): `special_dir(шлях, атрибути)` — тека з власним значком (атрибут «лише читання» або «системна», шлях «X:\…»); `for_entry_sized` бере для такої значок самого шляху, дерево — `Icons::for_dir` (атрибути читаються раз і кешуються в `special`).
- Відгук на натискання (0.39.1): `app/frame.rs` `press_fx` (викликається з `window_body`, якщо `nav.animations`) — натиснутий віджет зі знімка взаємодії egui (`ctx.interaction_snapshot`: `hovered` + `is_pointer_button_down_on`, для швидкого кліку — `clicked`), підсвітка на шарі `Order::Tooltip`; форма — `press_curve`.
- Переглядач (0.41): `App::imgviews: Vec<ImgView>` — кожен файл у своєму вікні (`ImgView::id` → `vid()`, `shows`, `focus`; відкриття — `Action::ViewImage` в `app/act_tools.rs`, обробка `ViewOut` — цикл в `app.rs`). Вигляд: `toolbar` — меню «Файл / Правка / Вигляд» (пункти `mi` через `menuicons::item`) і кнопки `tb` в одному рядку; усі дії — перелік `Cmd` → `ImgView::run`; далі `canvas`, `status`. Вікно створюється схованим і показується на 2-му кадрі (`frames`).
- Розігрів меню Windows (0.41): `shellmenu::warm_up(ctx)` (потік, з `App::new`) → `warm_ui(ctx)` (один раз у спокійному кадрі, з `App::ui`); типи файлів відкритої теки — `shellmenu::warm_types` (з `ensure_loaded` в `app/load.rs`, черга того ж потоку). Вимір — `cargo test menu_timing -- --ignored --nocapture` (свої файли — `TEKA_MENU_FILES=шлях;шлях`, `TEKA_MENU_WARM=1` — спершу у фоновому потоці).
- Розмір вікна переглядача (0.41): `ImgView::size_window` (з `canvas`) — вікно за розміром фото й масштабу; ключ `sized_for` (файл, поворот, масштаб) — підганяється один раз на зміну, ручна зміна розміру лишається. «Накриття» вікон на перші кадри — `win::cloak` (головне — `App::cloak_frames` в `app.rs`, переглядач — `ImgView::cloaked`).
- Запит «Так / Ні» (0.41): `Dialog::Confirm { title, text, danger, then: ConfirmThen }` (`app/action.rs`), малювання й відповідь — `App::confirm_dialog` (`app/dialogs.rs`); новий запит — варіант `ConfirmThen` + гілка там. `win::confirm` (вікно Windows) лишився тільки для `confirm()` у Rhai.
- Пункти вбудованих меню на власних панелях (0.42): елемент `m:ключ` (`userbars.rs`); `Action::UserItem` → `menubar::request_item(ключ)`; під час наступної побудови меню `miie` віддає дію пункту з цим ключем у `MENU_CLICKS` (`MenuItem.action` — `Option`). Не знайдено за цілу побудову — `missed_item` (повідомлення в рядку стану, `app/frame.rs`). Список пунктів для редактора — `app::menu_catalog()` (меню, ключ; збирається щокадру в `miie`, назва меню — `MENU_TOP` з `msub`).
- Збереження вкладок (0.42): `App::autosave_tabs` (app/init.rs) щокадру рахує відбиток вкладок головного вікна; зміна → `config_now().save_later()`, запис — `config::flush_due` (раз на секунду), при завершенні сеансу — `system::watch_end_session` (підклас головного вікна, `config::flush`). `save_config` = `config_now().save()`.
- Шляхи ззовні (0.42): `App::open_external` (app/load.rs) — вкладка з цією текою (активна панель першою) або нова; файл виділяється. «Показати в теці» — `shellwin.rs`: COM-об'єкт `ShellWin` (IWebBrowser2, IServiceProvider, IShellBrowser, IShellView) реєструється в IShellWindows для тек обох панелей (місце — PIDL у VARIANT, `register`: `RegisterPending` + `Register` + `OnNavigate`; при зміні теки панелі — `Revoke` і нова реєстрація; `Navigate/Navigate2/BrowseObject` → `ShellWin::go`; `sync` щокадру з app.rs, `revoke_all` на виході). Ланцюжок Windows 11: `HWND` → `Document` → `FolderView` (IShellFolderViewDual, IDispatch через бібліотеку типів shell32) → `QueryService(SID_SFolderView, IShellView)` → `SelectItem` → шлях у `inbox`.
- Заміна Провідника (0.42): `system::set_explorer_replacement` (теки й диски, команда `"exe" --from-shell "%1"`), аргумент `--from-shell` проходить `system::shell_arg` («E:\"» → «E:\»); `set_win_e` (окремо; поки «Тека» працює — ще й `background::WinEHook`: процес-помічник `Teka.exe --win-e-hook <pid>` з хуком клавіатури, `run_win_e_hook` у main.rs), `refresh_explorer_commands` у `App::new` (лише коли в реєстрі цей exe або неіснуючий — `should_refresh`). Винятки — `NavPrefs.explorer_except_on/explorer_except`, перевірка в `main.rs` до каналу: `path_excluded` → `shell_passthrough` (explorer.exe, захист від кола — `%TEMP%	eka-passthrough.txt`, 5 с). Сторінка — `settings.rs` (Система), дії — `SettingsOut::ExplorerReplace/WinE` у app/frame.rs.
- Поділ панелей (0.42): `App::split_h/split_v` (частка першої панелі), `Config.split_h/split_v`; малювання й перетягування — `app/frame.rs`, `split_len`.
- Мови (0.42): `teka/src/i18n.rs` — український текст у коді і є ключем; `t("…")` (переклад або сам текст), `tr!("Шаблон {} {name}", a, name)` (переклад + підстановки, аргументи — у порядку появи підстановок в українському шаблоні; `i18n::fmt`), `plural_word`, `is_uk`, `set(код)` (з `NavPrefs.lang`, порожній — `system_lang`). Переклади — `teka/assets/lang/{en,pl,de,es,fr}.txt` (пари `uk:`/`<код>:`, вшиті `include_str!`, перелік — `LANGS`). Порожній `NavPrefs.lang` — мова Windows (`system_lang`: `GetUserDefaultUILanguage`, без перекладу — `en`); установник теж ставить порожній. Множина — `plural_word(n, одна, кілька, багато)` → `plural_form` (uk/pl — три форми, fr — 0 і 1 однина, решта — лише 1). Десяткова кома — `decimal_comma()` (усі, крім en; `model::fmt_size`). Спільні помічники (`mi/mii/msub`, `menuicons::gbutton/gtab/gmenu/glabel/item/submenu`, `tbtn/tmenu/sel_menu/toggle`, `shellmenu` append, `App::status`) перекладають самі — їм передавати український текст. Тест `i18n::english_is_complete` шукає в коді `t("`/`tr!("` без перекладу. Статичні таблиці (`const [&str]` у випадних списках) перекладати під час показу: `selected_text(t(NAMES[i]))`, `selectable_value(…, t(n))` (0.43).
- Резервні копії (0.44): `teka/src/backups.rs` — `GROUPS` (група = ключі верхнього рівня teka.json + ключі `nav`; решта — `REST`), `extract`/`merge` (над `serde_json::Value`, тому копії старіших і новіших версій читаються без втрат), службовий об'єкт `"backup"` у копії (групи, опис, версія; старі копії без нього = усі групи), `save`, `list`/`info`, `restore`, `reset`/`reset_value`, `make_portable`. Вікно — `teka/src/backupwin.rs` (`BackupWin::ui` → `BackupOut`), обробка — `App::backup_window` (`app/frame.rs`): перед записом копії `save_config`, після відновлення/скидання — `after_restore`: `Config::load()` → `App::pending_cfg`, на початку наступного кадру (стан головного вікна) — `App::apply_config` (`app/init.rs`; вкладки — `panes_from`), без перезапуску (0.44.1). Тека копій — `settings::backup_dir()` (`NavPrefs.backup_dir` через `set_backup_dir`, порожньо — `default_backup_dir`). Нове поле налаштувань — додати його ключ у відповідну групу `GROUPS` (інакше воно потрапить в «Інші налаштування»). USB-диски — `win::is_usb` (BusType 7/12/13).
- Контекстне меню текстових полів (0.44.1): `teka/src/textmenu.rs` — одне на програму, без змін у самих полях. `frame` (після `window_body`) відкриває меню правим кліком у полі з фокусом (`TextEdit::load_state` + `ctx.read_response`), дії — події egui, які `inject` кладе у вхід наступного кадру (`App::raw_input_hook`); регістр — `Event::Cut`, команда `CopyText` забирається з виводу кадру, `change_case`, `Event::Paste`, повторне виділення. Поки меню відкрите — `SurrenderFocusOn::Never`. Буфер обміну полів — фіча eframe `clipboard`.
- Сценарії й кодування (0.44.3): `docview::RUN_EXT`/`runs_on_open` — такі файли подвійним кліком виконуються (гілка `Action::Open` у `act_nav.rs`), `docview::decode_text_cp` + `win::decode_cp` — .bat/.cmd читаються в OEM (866).
- Автозапуск (0.44.3): під час запуску й «Застосувати» без зміни налаштування — лише `background::refresh_autostart` (пише шлях, коли значення немає або його exe зник); `set_autostart` — лише коли налаштування справді перемкнули (`apply_background(…, prev_autostart)`).
- Перетягування ззовні (0.44.11, `app/frame.rs`): Windows під час OLE-перетягування не надсилає вікну рухів миші, тож `external_hover` (з `raw_input_hook`, лише головне вікно) додає `PointerMoved` з `GetCursorPos` (`cursor_in_window`), ставить `DragFiles { from: EXTERNAL }` і на відпусканні — `PointerButton` (released). Далі файли приймають ті самі цілі, що й внутрішнє перетягування (список, вкладки, дерево). Якщо ніхто не взяв — `external_drop` копіює в теку панелі під курсором. Другі вікна — лише запасний шлях.
- Виділення дисків (0.44.11, `panel.rs` `drives_view`): тло `drv-bg` (`ui.interact` click_and_drag) зареєстроване **до** таблиці — рядки з `Sense::click` лежать поверх, а перетягування з рядка теж дістається тлу (рамка). Рамка — `list::lasso_track` у екранних координатах + `hit_rects` рядків; Ctrl/Shift-клік — за `order` (видимі диски).
- Автозапуск (0.44.10, `background.rs`): завдання планувальника `Teka` (`task_create` — XML у UTF-16 через `schtasks /Create /XML`, вхід цього користувача, `LeastPrivilege`, пріоритет 4, без ліміту часу; `task_exe` читає `<Command>`; `task_delete`). Якщо завдання не створилось — значення `Run` (`set_run_value`). `refresh_autostart`: завдання іншої наявної копії не чіпає, своє значення Run переносить у завдання. Тести — лише назви `TekaTest*`.
- Смуга вкладок (0.44.9, `panel.rs` `tabs_bar`): вкладки в `ScrollArea::horizontal` шириною `strip_w`; зсув, активна вкладка, кількість і «не вміщуються» — у тимчасових даних egui (`tabs-scroll`), у даних — **ціль** зсуву, показаний зсув іде за нею `animate_value_with_time` (0,22 с) і задається `horizontal_scroll_offset`; коліщатко й кнопки змінюють ціль, вибрана вкладка, що змінилась, доводиться у видиму частину за своїм місцем (`active_x`). «««»/«»» — `tab_scroll_btn`, лише коли `tabs_w` ширша за смугу: клік гортає на 0,7 ширини, утримання ≥ 0,45 с відкриває `Popup::menu` через `open_memory`. Підпис — `tab_label`. Оновлення: стара версія — `update::free_old_path` («.old», «.old2»… якщо попередню не видалити).
- Виділення рамкою (0.44.8, `list.rs`): `Lasso` у тимчасових даних egui (`lasso_id(pi)`), початок — у координатах вмісту (`lasso_track`), вибір — `lasso_apply`, малювання — `lasso_paint`, прокрутка біля краю — `lasso_scroll`. Початок: `bg` (порожнє місце, `click_and_drag`) або рядок «Деталей» правіше за текст назви (`text_right`) → `Ev.lasso_press`. У «Деталях» верх рядків — `row_top` (сума висот), зсув екран/вміст — з першого видимого рядка (`y_off`); у сітці — `origin` у `show_viewport`.
- Перетягування назовні (0.44.8): `App::drag_out` (frame.rs) — `DragFiles` і курсор поза вікном (`dragout::cursor_outside`) → шляхи в `PENDING`, на наступному кадрі `dragout::start` (`SHCreateShellItemArrayFromIDLists` → `BHID_DataObject` → `SHDoDragDrop`, після нього — `WM_LBUTTONUP`, бо кнопку відпустили в модальному циклі). Інше вікно «Теки» приймає файли як звичайне перетягування ззовні (`external_drop`). Підказка під курсором — `drag_tooltip` (значки `icons.for_entry_sized`, мініатюри `thumbs.get`).
- Документ у переглядачі чи програмою Windows (0.44.8): `docview::open_in_teka` / `forced` (групи `DOC_GROUPS`, списки `NavPrefs.ext_teka/ext_windows` — важливіші за групи й діють для фото/архівів), сторінка 11 налаштувань.
- Канал одного примірника (0.44.8): назва `teka2-…` (`pipe_name`), повідомлення починається з `ACK` (0x06), сервер відповідає `ACK` + `FlushFileBuffers`; `send_to_running` — до 8 спроб `send_once` (без відповіді за 3 с — інший примірник каналу; помилка 5/231 — повтор), бо процес, що завис на виході, тримає канал. `--quit` старим версіям — `legacy_quit`. Шляхи ззовні: `poll_inbox` → головне вікно або `ext_paths` для `ui_win`, відкриває `take_ext_paths` у `window_body`.
- Канал одного примірника (0.44.7): `system::start_server` створює канал з `pipe_security()` (SDDL `pipe_sddl`: SYSTEM, адміністратори, SID користувача з `user_sid`; мітка `ME`), тож «Тека» з правами адміністратора приймає звичайні запуски; `send_to_running` викликає `AllowSetForegroundWindow`.
- FTP-назви (0.44.5): усі виклики WinINet для FTP — A-функції з байтами `ftp::to_srv` (UTF-8; частини шляху, прочитані зі старого сервера не в UTF-8, — їхні сирі байти з `RAW_NAMES`), назви з переліку — `from_srv` (UTF-8, інакше ANSI); після входу — `OPTS UTF8 ON`. Вивантаження — `FtpOpenFileA` + `InternetWriteFile` (не `FtpPutFileW`). Поле «Сервер» діалогу — `ftp::host_field` (схема, ім'я, порт, тека з повної адреси; `app/ops.rs`).
- Заголовок групи (0.44.5): `list::paint_group` (смуга `accent × 0.12`, назва, кількість) — «Деталі», плитки й «Цей ПК» (`panel.rs`). Кнопки заголовка дерева — значки Lucide (`app/frame.rs`, `copy-minus`, `x`).
- Журнал збоїв (0.44.4): `teka/src/crashlog.rs` — `install` (паніки: хук з повідомленням, місцем і кадрами `teka::`; винятки Windows: `SetUnhandledExceptionFilter` — код, адреса, модуль + зсув), `record` → `teka-crash.log` (до 256 КБ) і `teka-crash.new`, `take_new` (вікно під час запуску, `App::crash_report`), `read_all` («Довідка → Журнал збоїв», `Action::ShowCrashLog`). Вікно — `App::crash_ui` (`app/update.rs`). debug: `TEKA_CRASH_TEST=1` — паніка після запуску. Дерево: подвійний клік «⊟» → `Action::TreeCollapseAll` → `Tree::collapse_all` (прапорець `closing` на кадр: вузли, `group(…, closing, …)`, «Цей ПК»).
- Оновлення й вихід (0.44.4): `update::apply_async` (стан `Applying` → `Applied` → `system::restart`), `system::quit_now` (значок трею `background::remove_tray`, `shellwin::revoke_all`, TerminateProcess — лише з потоку вікна), `wait_pid` зупиняє попередній примірник після 15 с. «Адмін» завершує процес через `take_admin_started` у `App::ui`. Рушій — `main.rs` (`TEKA_RENDERER=dx12` → wgpu DX12, запасний OpenGL). Підпис — крок SignPath у `.github/workflows/ci.yml` (вмикається змінними репозиторію `SIGNPATH_*`).
- Перезапуск від імені адміністратора (0.44.3): `system::restart_as_admin` — `runas` у окремому потоці (`win::run_verb_owned` з вікном-власником), аргумент `--after=<pid>` (новий примірник чекає старий, `main.rs`), відмова — `take_admin_cancelled` (перевіряється в `App::ui`). Підкладка обробника перегляду — власний клас `preview::host_class` з тлом теми (`host_colors`), обробнику — `IPreviewHandlerVisuals::SetBackgroundColor/SetTextColor`.
- Значки хмарних тек і «кракозябри» (0.44.2): `win::cloud_icon_resource` (HKCU `Explorer\Desktop\NameSpace` → CLSID → `Instance\InitPropertyBag` `TargetFolderPath`/`TargetKnownFolder` → `DefaultIcon`), `win::icon_from_resource` (ExtractIconExW), використовує `Icons::real_sized`. `win::fix_mojibake` (назва → 1251 → UTF-8) — у `icons::shown_name`, лише для показу.
- Вікно «Властивості» (0.41): `teka/src/propwin.rs` — `PropWin::new(шлях, ctx)` (швидке — одразу; розмір на диску, програма, розміри зображення, мініатюра, обхід теки — у фоновому потоці `Slow`), `PropWin::ui` → `PropOut` (Close/Rename/Reveal/Attrs/Status), `size_text`, `grouped`, `is_blocked`/`unblock` (потік `Zone.Identifier`), `sha256`. Відкриття — `Action::Properties` (`app/act_files.rs`; диски — `win::properties`), малювання й обробка — `tool_windows` (`app/frame.rs`), стан — `App::props`. Атрибути — `tools::AttrPlan::bits` через чергу.
- Встановлення й видалення (0.40): `teka/src/install.rs` — `is_setup` (назва `TekaSetup*.exe` або `--install`), вікно установника `Setup` (`run_setup`: тека, «Огляд…» — `pick_folder`, ярлики, фоновий режим, автозапуск), `install_to` → `copy_files` (у Program Files — окремий запуск з правами адміністратора `--install-files`), `apply_options` (фоновий режим/автозапуск у teka.json), `run_uninstall` (`--uninstall`: `unregister`, `remove_data`, `removal_command`), `is_installed`, `default_dir`, `check_dir`. Тека даних — `config::data_dir()` / `data_dir_for(тека exe)`: поруч з exe або `%APPDATA%\Teka` для захищених тек (`system::protected_dir`). Права адміністратора — `system::run_elevated/start_elevated`; оновлення в Program Files — `update::apply_elevated` (`--apply-update`). Канал: «--quit» завершує запущену «Теку» (`system::start_server`). Реєстр — `system::reg_set/reg_set_dword/reg_delete_tree`. CI копіює `Teka.exe` у `TekaSetup.exe` і додає обидва в реліз.
- Оновлення (0.39): `teka/src/update.rs` — `check()` (GitHub `/releases/latest` у фоні), `parse_release`, `newer`, `download` → `Teka.exe.new`, `verify` (розмір, «MZ», SHA-256), `apply_at` (exe → `.old`, `.new` → exe), `cleanup` під час запуску; стан — `update::state()`. Вікно — `app/update.rs` `App::update_ui` (викликається з `tool_windows`), `Action::CheckUpdate`, `NavPrefs.update_check/update_skip`. HTTP — `cloud::http_get/http_download`. Перезапуск — `system::restart()` (`--after=pid`, `system::wait_pid` у `main`).
- Панель інструментів (`chrome.rs` `toolbar`): кнопки малює замикання `draw(ui, a, id)` — і на панелі, і в меню «»» (тоді `TB_OVER`: значок 16 px, `lbl` прибирає «▾», `tbtn` закриває меню). Ширини кнопок беруться з минулого кадру (тимчасові дані egui, ключ `tb-widths` + розмір панелі), `fit_count` рахує, скільки вміщується. Значки — Lucide (`menuicons::icon(назва, Tone)`), з 0.39.
- Значки стану й зірки: `tools::STATUSES` (назва значка Lucide, назва стану) + `STATUS_TONES`, `tools::status_icon`; малюють `list.rs` (клітинка «Стан», меню «Значок стану»), `filters.rs` (вибір стану), `ctxmenu::MI::Icon` → `shellmenu::icon_bitmap` (нативне меню), `viewer.rs` (зірки оцінки: `star-filled` / `star`). `menuicons::pixels(назва, колір, розмір)` — сирі пікселі значка для бітмапів Windows.
- Рецепт «нова кнопка зі значком»: `crate::menuicons::gbtn(ui, "🔍 Текст")`; нового символу немає в `GLYPHS` — додати пару й SVG у `assets/menuicons` (потім `gendata.py` → `menuicons_data.rs`); тест `glyphs_have_icons` ловить відсутній SVG.
- Рецепт «змінити, коли пошук бере індекс»: умова `indexed` у `SearchJob::start` (search.rs).

### Додано в 0.37.2
- Значки меню: `teka/src/menuicons.rs` — таблиця `MAP` (підпис пункту → значок Lucide і колір `Tone`), `icon()` (SVG → текстура через resvg, кеш на потік, колір з теми), `item()` — спільний вигляд пункту меню (значок, підпис без «☑/☐», підсвітка ввімкненого, «✓» якщо значка немає), `submenu()` — підменю зі значком. SVG — `teka/assets/menuicons/*.svg` (+ `LICENSE`), у програму вшиваються через згенерований `menuicons_data.rs`.
- Усі пункти egui-меню йдуть через `menuicons::item`: `app::mi` (util.rs) і `mii`/`miie`/`mflush` (menubar.rs); підменю — `msub` (значок лише всередині меню: `egui::containers::menu::is_in_menu`) і `menuicons::submenu` замість `ui.menu_button` у list.rs, panel.rs, chrome.rs.
- Рецепт «новий пункт меню»: додати рядок у `menuicons::MAP` (підпис без «…» і прапорця); якщо потрібного малюнка немає — покласти SVG з Lucide в `assets/menuicons` і перегенерувати `menuicons_data.rs` (список «назва → вміст <svg>», за абеткою).
- «Цей ПК»: `Frame` з лівим полем 6 px навколо таблиці дисків, рядки 22 px (групи 26).
