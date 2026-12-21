<div align="center">

<img src="docs/teka-icon.png" width="112" alt="Значок «Теки»">

# Тека

**Швидкий двопанельний файловий менеджер для Windows.**

Заміна Провідника: вкладки, розміри тек, архіви, що відкриваються як теки, і вбудований переглядач фото.<br>
Написана на Rust. Один файл, безкоштовна, з відкритим кодом, без облікового запису.

[![Версія](https://img.shields.io/github/v/release/BaeronGreg/teka?label=%D0%B2%D0%B5%D1%80%D1%81%D1%96%D1%8F&color=ffb900)](https://github.com/BaeronGreg/teka/releases/latest)
[![CI](https://github.com/BaeronGreg/teka/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/BaeronGreg/teka/actions/workflows/ci.yml)
[![Windows 10 | 11](https://img.shields.io/badge/Windows-10%20%7C%2011-0078d4)](#завантаження)
[![Rust + egui](https://img.shields.io/badge/Rust-egui-b7410e?logo=rust)](#збирання-з-коду)
[![Ліцензія: MIT](https://img.shields.io/badge/%D0%BB%D1%96%D1%86%D0%B5%D0%BD%D0%B7%D1%96%D1%8F-MIT-2ea44f)](LICENSE)

### [⬇ Завантажити установник](https://github.com/BaeronGreg/teka/releases/latest/download/TekaSetup.exe) · [Портативна версія](https://github.com/BaeronGreg/teka/releases/latest/download/Teka.exe)

[Можливості](#можливості-коротко) · [Довідник](DOCS.md) · [Плани](ROADMAP.md) · [Як долучитися](CONTRIBUTING.md) · [English](README.md)

[![Відеоогляд «Теки»](docs/teka-demo.webp)](docs/teka-demo.mp4)

<sub>Відеоогляд, інтерфейс англійською: дві панелі й розміри тек, переглядач фото, архіви, копіювання, стоси вкладок, теми. [MP4 у повній якості](docs/teka-demo.mp4)</sub>

</div>

Інтерфейс — **українською, англійською, польською, німецькою, іспанською й французькою**. Типово мова — як у Windows (для інших мов Windows — англійська); змінити: Налаштування → Інтерфейс → Мова й масштаб.

Портативний `Teka.exe` тримає налаштування в `teka.json` поруч із собою; установник — `TekaSetup.exe`. Інтерфейс побудовано на [egui](https://github.com/emilk/egui).

![«Тека»: мініатюри в лівій панелі, таблиця в правій](docs/teka-uk.png)

## Можливості (коротко)
- Дві панелі з вкладками, дерево тек, «Цей ПК» з групами дисків і смугами заповнення.
- Стовпці: властивості Windows, контрольні суми, групування й ручне сортування; мініатюри, плитки, список.
- Пошук у нижній панелі (умови І/АБО, бібліотека фільтрів, власний індекс файлів для миттєвого пошуку — вмикається в налаштуваннях), синхронізація тек, пошук дублікатів (MD5, зокрема в архівах).
- Кольорові мітки, значки стану, колекції, пакетне перейменування, атрибути й дати, посилання, розбиття файлів.
- Черга операцій з власним копіюванням (пауза, діалог заміни), журнал з Ctrl+Z і експортом у CSV.
- Архіви (ZIP, RAR, 7z, TAR — без сторонніх програм) як теки, FTP, SFTP і WebDAV (Nextcloud, NAS; вхід Basic/Digest/NTLM, файли понад 4 ГБ), хмарні сховища Google Drive, OneDrive і Dropbox (вхід у браузері; потрібен власний ідентифікатор клієнта).
- Переглядач фото (масштаб, поворот, обрізка, слайд-шоу), документів (обробники Windows), тексту, Markdown і hex.
- Меню Windows у контекстному меню, темна й світла теми, перепризначення клавіш, сценарії, заміна Провідника (за бажання).
- Фоновий режим зі значком у треї, запуск разом з Windows, подвійний клік по робочому столу.
- Типи файлів (своя програма й підказка), групи вкладок, друк списку, докачування FTP/SFTP.
- Власні стовпці з виразами, кілька вікон (Ctrl+N).
- Власні панелі інструментів і меню, сценарії з циклами й виразами.
- Сценарії мовою Rhai (і події: запуск, вхід у теку, виділення, вкладка, нові файли, завершення операції), редагування, порядок і перенесення пунктів вбудованих меню (і між меню) й контекстного меню, власні кнопки в контекстному меню (і в меню дерева та дисків).
- Мініатюри PSD і TGA, зовнішні декодери (ImageMagick, ffmpeg…).

Значки меню — з набору [Lucide](https://lucide.dev) (ліцензія ISC, текст — `teka/assets/menuicons/LICENSE`).

**Де що шукати — [GUIDE.md](GUIDE.md).** Повний опис — [DOCS.md](DOCS.md); плани — [ROADMAP.md](ROADMAP.md); карта коду — [STRUCTURE.md](STRUCTURE.md). Англійською: [DOCS.en.md](DOCS.en.md), [ROADMAP.en.md](ROADMAP.en.md), [STRUCTURE.en.md](STRUCTURE.en.md).

## У дії

Анімації записано з англійським інтерфейсом (українською все так само).

**Копіювання** — 10 000 дрібних файлів (39 МБ) з одного SSD на інший, «Тека» й Провідник Windows поруч (заміряно на одному ПК):

![Копіювання 10 000 дрібних файлів: «Тека» — 2,4 с, Провідник — 16,2 с](docs/teka-copy-race-uk.webp)

**Дві панелі** — виділити фото й перетягнути в іншу панель, щоб скопіювати:

![Виділення трьох фото й перетягування в іншу панель](docs/teka-panes.webp)

**Пошук** — панель пошуку шукає в теці активної панелі, зокрема всередині архівів:

![Пошук «png» у теці й усередині ZIP-архіву](docs/teka-search.webp)

**Переглядач фото** — відкривається подвійним кліком, стрілки — наступне фото:

![Вікно переглядача гортає фото](docs/teka-viewer.webp)

**Власні теми** — будь-який колір, власне фото під панелями файлів (одне на обидві або різні), збереження й обмін темами. Готові теми з картинками: [themes/](themes/) або `teka-themes.zip` у [релізі](https://github.com/BaeronGreg/teka/releases/latest). Натисніть, щоб відкрити відео:

[![Створення рожевої теми з фоновим фото в редакторі тем](docs/teka-themes.webp)](docs/teka-themes.mp4)

## Завантаження
Готові файли — у розділі **Releases** (збираються автоматично GitHub Actions після кожної нової версії в main):
- **`TekaSetup.exe`** — установник: вибір теки (типово `C:\Program Files\Teka`), ярлики в меню «Пуск» і на робочому столі, фоновий режим зі значком біля годинника; видалення — через «Параметри → Програми → Встановлені програми». Без вікна: `TekaSetup.exe --install --silent` (`--dir="тека"`, `--desktop`), `Teka.exe --uninstall --silent`.
- **`Teka.exe`** — портативна версія: покладіть файл у будь-яку теку й запустіть.

Потрібна Windows 10 1903 або новіша (x64). Файли релізів збирає GitHub Actions з цього репозиторію.

## Збирання з коду
1. [Rust](https://rustup.rs) (набір **MSVC**, версію задає `teka/rust-toolchain.toml`).
2. Visual Studio Build Tools 2022 з компонентами «C++» і «Windows SDK».
3. У PowerShell у корені репозиторію:
   ```powershell
   .\build.ps1
   ```
   Скрипт збирає release, кладе `Teka.exe` поруч і вшиває іконку та версію.
   Тести: `cargo test` у теці `teka`.

## Переклади
Текст у коді — українською, він же ключ перекладу. Переклади — `teka/assets/lang/<код>.txt`, пари рядків `uk:` / `en:`. Є `en`, `pl`, `de`, `es`, `fr`. Нова мова: скопіювати `en.txt`, замінити `en:` кодом мови, перекласти ці рядки, додати мову в `LANGS` і її код мови Windows у `system_lang` (`teka/src/i18n.rs`). Тест `languages_match_english` перевіряє, що в кожній мові є всі рядки й ті самі підстановки `{}`. Виправлення перекладів — вітаються.

## Політика підпису коду (Code signing policy)
Once approved: free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org).

Після схвалення: безкоштовний підпис коду — [SignPath.io](https://about.signpath.io), сертифікат — [SignPath Foundation](https://signpath.org). Файли релізів ще не підписані. Плануємо подати заявку до SignPath Foundation знову, коли проєкт підросте.
- Підписуються `Teka.exe` і `TekaSetup.exe` з [Releases](https://github.com/BaeronGreg/teka/releases). Їх збирає з цього репозиторію [GitHub Actions](.github/workflows/ci.yml); кожен запит на підпис підтверджується вручну.
- Автори й рецензенти змін: [BaeronGreg](https://github.com/BaeronGreg), [RainbowPlayer](https://github.com/RainbowPlayer)
- Затверджує підпис: [BaeronGreg](https://github.com/BaeronGreg)

## Приватність
Див. [PRIVACY.md](PRIVACY.md). Коротко: «Тека» не збирає даних про вас чи ваші файли й не має телеметрії. Без вашої дії вона лише перевіряє нову версію на GitHub — це можна вимкнути в установнику й у налаштуваннях.

## Підтримати
«Тека» безкоштовна. Якщо вона вам корисна, можна підтримати її розвиток:

[![Buy Me a Coffee](https://cdn.buymeacoffee.com/buttons/v2/default-yellow.png)](https://buymeacoffee.com/baeronsogif)

## Ліцензія
MIT — див. [LICENSE](LICENSE).
