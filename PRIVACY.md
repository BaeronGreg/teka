# Privacy policy · Політика приватності

*English below is the reference text; the Ukrainian translation follows.*

## English

Teka is a file manager that runs on your computer. It has **no telemetry, no analytics, no advertising and no accounts of its own**. It does not collect, store or send any information about you, your computer or your files to the project or to anyone else.

This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it. The network connections Teka makes:

- **Check for a new version** (on by default; can be turned off in the installer and in *Settings → Startup and navigation → Home, startup, tabs*). At startup Teka requests the description of the latest release from GitHub (`api.github.com`, `github.com`). The request contains nothing about you or your files; GitHub, like any web server, sees your IP address — see the [GitHub privacy statement](https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement). The new version is downloaded only when you click *Update*.
- **Servers you connect yourself** — FTP, SFTP, WebDAV: Teka connects only to the addresses you enter and sends them the login and files you choose. Passwords are not saved.
- **Cloud storage you connect yourself** — Google Drive, OneDrive, Dropbox: sign-in goes through the provider's own page (OAuth); Teka talks only to that provider's API, with the client ID you entered in the settings. The access key is kept only in memory; the refresh key is stored on your computer encrypted with Windows (DPAPI) in `teka-cloud.dat`. The privacy policy of that provider applies.
- **Network folders and drives** — computers in *Network*, `\\server\folder` addresses and network drives are opened by Windows itself. Signing in goes through the Windows window; Teka never sees the password.
- **Windows features** that Teka uses (thumbnails, preview handlers, the Windows context menu, shell extensions of other programs) run inside Teka and follow the policies of their own authors.
- **“Report a problem” and “Report on GitHub”** (only when you press them) open a form on GitHub in your browser. Its address contains the version of Teka and how it is installed (also whether it runs as administrator), the version of Windows and the language of Teka; from the crash log also the entry you chose. You see all of it in the form; it becomes a public issue only when you press “Create”.

If the program Everything is running, Teka asks it for file names on this computer; nothing goes over the network (can be turned off in *Settings → Startup and navigation → File index for search*).

**Other programs and assistants** (*Settings → Advanced → Other programs and assistants*, all options are off by default). If you turn them on, programs running under your Windows account can ask Teka which folders and files are open and selected; an assistant (MCP) can also list folders and search for files on your drives. It gets names, sizes and dates, not the contents. With a separate permission it can also ask for changes of files (create a folder, rename, copy, move, Recycle Bin); Teka asks you before each one unless you turn the question off. Teka sends nothing over the network, but the assistant may pass these names to the service it runs on; the privacy policy of that service applies.

Everything else — settings (`teka.json`), labels, the operation log (`teka-journal.csv`), the crash log (`teka-crash.log`; you can copy it into a GitHub issue yourself), caches and backups (they can be encrypted with a password; the one for automatic backups is kept encrypted by Windows in `teka-backup.key`) — is stored only on your computer, next to `Teka.exe` or in `%APPDATA%\Teka` for an installed copy. Uninstalling Teka can remove these files.

Questions: [GitHub issues](https://github.com/BaeronGreg/teka/issues).

## Українською

«Тека» — файловий менеджер, що працює на вашому комп'ютері. У ній **немає телеметрії, аналітики, реклами чи власних облікових записів**. Вона не збирає, не зберігає й не надсилає жодних даних про вас, ваш комп'ютер чи ваші файли ні проєкту, ні комусь іншому.

Мережеві з'єднання «Теки»:

- **Перевірка нової версії** (типово ввімкнено; вимикається в установнику й у «Налаштування → Запуск і навігація → Додому, запуск, вкладки»). Під час запуску «Тека» запитує в GitHub (`api.github.com`, `github.com`) опис останнього релізу. У запиті немає нічого про вас чи ваші файли; GitHub, як будь-який вебсервер, бачить вашу IP-адресу. Нова версія завантажується лише після натискання «Оновити».
- **Сервери, які ви підключаєте самі** — FTP, SFTP, WebDAV: лише адреси, які ви ввели, і лише файли, які ви вибрали. Паролі не зберігаються.
- **Хмарні сховища, які ви підключаєте самі** — Google Drive, OneDrive, Dropbox: вхід — на сторінці самого сервісу (OAuth), обмін — лише з цим сервісом. Ключ доступу — лише в пам'яті, ключ оновлення — на вашому комп'ютері, зашифрований Windows (DPAPI), у `teka-cloud.dat`.
- **Мережеві теки й диски** — комп'ютери в «Мережі», адреси `\\сервер\тека` і мережеві диски відкриває сама Windows. Вхід — у вікні Windows, пароля «Тека» не бачить.
- **Можливості Windows** (мініатюри, обробники перегляду, контекстне меню Windows, розширення інших програм) працюють усередині «Теки» за правилами своїх авторів.
- **«Повідомити про проблему» і «Повідомити на GitHub»** (лише коли ви їх натиснете) відкривають форму на GitHub у браузері. В адресі — версія «Теки» й спосіб встановлення (також чи запущено її від імені адміністратора), версія Windows і мова «Теки»; з журналу збоїв — ще й вибраний запис. Усе це видно у формі; публічним повідомленням воно стане, лише коли ви натиснете «Create».

Якщо запущено програму Everything, «Тека» питає в неї назви файлів у межах цього комп'ютера; у мережу нічого не йде (вимикається в «Налаштування → Запуск і навігація → Індекс файлів для пошуку»).

**Інші програми й помічники** («Налаштування → Додатково → Інші програми й помічники», усі дозволи типово вимкнено). Якщо їх увімкнути, програми, запущені від вашого імені у Windows, можуть спитати «Теку», які теки й файли відкрито та вибрано; помічник (MCP) може також переглядати теки й шукати файли на ваших дисках. Він отримує назви, розміри й дати, а не вміст. З окремим дозволом він може також просити змінити файли (створити теку, перейменувати, скопіювати, перемістити, викинути в Кошик); «Тека» питає вас перед кожною зміною, якщо ви не вимкнули запитання. «Тека» нічого в мережу не надсилає, але помічник може передати ці назви сервісу, на якому працює; діє політика приватності того сервісу.

Усе інше — налаштування (`teka.json`), мітки, журнал операцій (`teka-journal.csv`), журнал збоїв (`teka-crash.log`; скопіювати його в повідомлення на GitHub можна лише самостійно), кеші й резервні копії (їх можна зашифрувати паролем; пароль автоматичних копій зберігається зашифрованим засобами Windows у `teka-backup.key`) — лише на вашому комп'ютері: поруч з `Teka.exe` або в `%APPDATA%\Teka` для встановленої копії.
