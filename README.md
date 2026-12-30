# Коннект-Р — нативный клиент 1С-Коннект Desktop на Rust + Slint

**Коннект-Р** (`connect-r.exe`) — независимый неофициальный быстрый и лёгкий десктопный клиент для 1С-Коннект (совместим с серверным протоколом 1С-Коннект Desktop 5.5.6), написанный на чистом **Rust + Slint 1.19.1** без Java/JVM, Electron и WebView в рантайме.

> **Лицензия:** `GPL-3.0-only` (см. [LICENSE](LICENSE) и [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)). Проект не аффилирован с 1С / Buhphone LLC; все товарные знаки принадлежат их правообладателям.  
> **Статус релиза:** открытая предрелизная версия (beta). Статус готовности и чеклист выпуска — в [docs/RELEASE_PLAN.md](docs/RELEASE_PLAN.md).

## Карта репозитория

Единый Cargo workspace в корне ([Cargo.toml](Cargo.toml)):

| Каталог / файл | Роль |
| --- | --- |
| [`crates/connect-sqlite3mc/`](crates/connect-sqlite3mc/Cargo.toml) | Статический C-мост `SQLite3MultipleCiphers` для чтения зашифрованной БД оригинала при импорте сессии |
| [`crates/connect-core/`](crates/connect-core/Cargo.toml) | **Ядро протокола**: REST API, XMPP over WebSocket (RFC 7395), SQLite WAL, FSApi-вложения, Service Desk (Заявки), импорт сессии оригинала |
| [`crates/app-model/`](crates/app-model/Cargo.toml) | **UI-агностичный контроллер**: Tokio-рантайм, команды/события, LRU-кэш медиа, трекер присутствия, встроенный `--demo` мок-сервер |
| [`crates/connect-slint-ui/`](crates/connect-slint-ui/Cargo.toml) | Отдельный крейт компиляции Slint UI (`crates/connect-r/ui/app.slint`) для ускорения инкрементальных сборок |
| [`crates/connect-r/`](crates/connect-r/Cargo.toml) | **Десктопный клиент `connect-r.exe`**: мост `app-model` ↔ Slint, UI-компоненты (`.slint`), системный трей, Toast-уведомления, панель задач, Drag&Drop, headless-тесты `visual_snapshots` |
| [`packaging/connect-r.iss`](packaging/connect-r.iss) | Установщик Inno Setup 6 для Windows (per-user по умолчанию, ярлыки с `AppUserModelID = ConnectR.Desktop`, RU/EN, опциональный автозапуск) |
| [`.github/workflows/`](.github/workflows/ci.yml) | GitHub Actions CI (`ci.yml`: тесты, `clippy`, `snap`, `--smoke-check`) и релизная сборка (`release.yml`: `-StaticCrt -Zip -Installer`) |
| [`scripts/`](scripts/build-release.ps1) | Скрипты сборки и упаковки (`build-release.ps1`), быстрого линкера (`enable-lld.ps1`) и безопасной очистки кэша (`clean-cache.ps1`) |
| [`LICENSE`](LICENSE) | Полный текст лицензии GNU General Public License v3.0 (`GPL-3.0-only`) |
| [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) | Уведомления о сторонних компонентах и товарных знаках |
| [`docs/PROTOCOL.md`](docs/PROTOCOL.md) | Каноническая спецификация REST/XMPP/FSApi/Service Desk протокола |
| [`docs/RELEASE_PLAN.md`](docs/RELEASE_PLAN.md) | Мастер-план предрелизной подготовки, аудита и чеклист выпуска |
| [`docs/PROGRESS.md`](docs/PROGRESS.md) | Прогресс реализации, проверки и замеры |
| [`docs/DECISIONS.md`](docs/DECISIONS.md) | Сравнение рендереров Slint, лицензирование и архитектурные решения |
| [`TASKS.md`](TASKS.md) | Бэклог оставшихся функций и техдолга (`P1`–`P4`) |
| [`SECURITY.md`](SECURITY.md) | Модель безопасности, хранение секретов и ограничения |
| [`CHANGELOG.md`](CHANGELOG.md) | История изменений |

## Требования

- Windows 10 / 11 (x64)
- Rust toolchain (`stable-x86_64-pc-windows-msvc`, проверено на `rustc 1.100.1`)
- Visual Studio Build Tools 2022 (MSVC linker; для ускорения линковки доступен портативный `lld-link` через `. .\scripts\enable-lld.ps1` и автоопределение в `scripts\build-release.ps1`)
- Опционально: Inno Setup 6 (`ISCC.exe`) — для локальной сборки установщика `-Installer`

## Быстрый старт: сборка, тесты и запуск

Общий каталог сборки настроен в `.cargo/config.toml` (`target-dir = ".cargo-target"`).

### Проверка тестов и линтера

```powershell
# (Опционально) Включить быстрый линкер lld-link в текущей сессии PowerShell
Set-ExecutionPolicy -Scope Process Bypass
. .\scripts\enable-lld.ps1

# Все тесты (connect-core + app-model + connect-r + visual_snapshots)
cargo test --workspace

# Проверка clippy без предупреждений
cargo clippy --workspace --all-targets -- -D warnings

# Быстрая сборка для визуальных проверок (.cargo-target\snap\connect-r.exe)
cargo build --profile snap -p connect-r
```

### Сборка, упаковка дистрибутива и очистка кэша

```powershell
# Автономная shipping-сборка (--profile dist, статический CRT без VCRUNTIME140.dll, portable ZIP, SHA256SUMS.txt)
powershell -ExecutionPolicy Bypass -File scripts\build-release.ps1 -Profile dist -StaticCrt -Zip

# Дополнительно собрать установщик Inno Setup 6 (требует ISCC.exe)
powershell -ExecutionPolicy Bypass -File scripts\build-release.ps1 -Profile dist -StaticCrt -Zip -Installer

# Упаковать уже собранный dist\connect-r.exe без повторной компиляции
powershell -ExecutionPolicy Bypass -File scripts\build-release.ps1 -PackageOnly -Zip

# Безопасная очистка старых артефактов сборки (сначала предпросмотр -DryRun; dist\ и lld-link сохраняются)
powershell -ExecutionPolicy Bypass -File scripts\clean-cache.ps1 -DryRun
```

### Запуск

```powershell
# Демо-режим (встроенный локальный HTTP мок-сервер, без выхода в сеть)
dist\connect-r.exe --demo

# Боевой режим (вход через форму, импорт сессии оригинала или переменные окружения)
dist\connect-r.exe

# Smoke-проверка инициализации БД и Tokio-рантайма без открытия окна
dist\connect-r.exe --smoke-check
```

Поддерживаемые параметры CLI и переменные окружения:
- `--demo` — запуск со встроенным мок-сервером и тестовыми данными.
- `--smoke-check` — headless-проверка открытия БД SQLite и инициализации рантайма.
- `--renderer software|gpu` (или `CONNECT_RENDERER`) — программный рендерер (по умолчанию, ~22–29 МБ Private RAM и 0% CPU в простое) либо OpenGL (`femtovg`) с автоматическим откатом на `software`.
- `--theme light|dark`, `--scheme red|green|blue|gray` — тема оформления и акцентная схема светлой темы.
- `--db <путь>` / `CONNECT_DB_PATH` — переопределить путь к базе SQLite.
- `--width <px>`, `--height <px>`, `--maximized` — стартовый размер/состояние окна.
- `CONNECT_DATA_DIR` — корневая папка данных приложения (по умолчанию `%LOCALAPPDATA%\ConnectR`).
- `CONNECT_MEDIA_DIR` — переопределить папку медиа и загрузок (по умолчанию `<data_dir>\media`).
- `CONNECT_BASE_URL` — адрес роутера (по умолчанию `https://router.1c-connect.com/`).
- `CONNECT_EMAIL`, `CONNECT_PASSWORD` — опциональное предзаполнение/автовход.
- `HTTPS_PROXY` / `HTTP_PROXY` — HTTP-прокси для REST-запросов (поддержка системного WinHTTP-прокси и прокси для XMPP запланирована в `P3.2`).

## Данные, логи и диагностика

- **База данных (SQLite WAL):** `%LOCALAPPDATA%\ConnectR\connect.db` (демо: `demo.db`).
- **Настройки интерфейса:** `%LOCALAPPDATA%\ConnectR\ui_settings.json`.
- **Кэш аватаров и миниатюр:** `%LOCALAPPDATA%\ConnectR\media\` (скачанные файлы по умолчанию сохраняются в `%USERPROFILE%\Downloads\1C-Connect` или выбранную в Настройках папку).
- **Логи и отчёты о сбоях:** `%LOCALAPPDATA%\ConnectR\logs\` (`YYYY-MM-DD HH-MM-SS.log`, `crash.log`; уровень логирования можно повысить переменной `RUST_LOG=debug`).

Если клиент не запускается или падает:
1. Для сборок без `-StaticCrt` проверьте, установлен ли Microsoft Visual C++ Redistributable 2015–2022 (x64) (`VCRUNTIME140.dll`); релизные сборки с `-StaticCrt` (в т.ч. из GitHub Releases) не требуют VC++ Redistributable.
2. Запустите с `--renderer software` (исключает проблемы видеодрайвера OpenGL/RDP).
3. Приложите последний файл из `%LOCALAPPDATA%\ConnectR\logs\` (предварительно убедившись, что в нём нет чувствительных данных).

## Документация

- [docs/RELEASE_PLAN.md](docs/RELEASE_PLAN.md) — сводный аудит, гейты релиза, дорожная карта и чеклист QA.
- [docs/PROTOCOL.md](docs/PROTOCOL.md) — контракты REST API, XMPP over WebSocket, FSApi и Service Desk.
- [docs/PROGRESS.md](docs/PROGRESS.md), [docs/DECISIONS.md](docs/DECISIONS.md), [docs/METRICS.md](docs/METRICS.md) — детали реализации, архитектуры и замеров.
- [SECURITY.md](SECURITY.md) — безопасность, хранение учётных данных и приватность.
- [CHANGELOG.md](CHANGELOG.md) — история изменений.
- [TASKS.md](TASKS.md) — список оставшихся задач (`P1`–`P4`).
- [LICENSE](LICENSE) и [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) — лицензия `GPL-3.0-only` и сторонние зависимости.
