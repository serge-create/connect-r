# Коннект-Р — лёгкий нативный клиент 1С-Коннект на Rust + Slint

[![CI](https://github.com/serge-create/connect-r/actions/workflows/ci.yml/badge.svg)](https://github.com/serge-create/connect-r/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/serge-create/connect-r?display_name=tag&label=release)](https://github.com/serge-create/connect-r/releases/latest)
[![License: GPL-3.0](https://img.shields.io/badge/license-GPL--3.0-blue.svg)](LICENSE)
[![Platform: Windows x64](https://img.shields.io/badge/platform-Windows%20x64-0078D6.svg)](https://github.com/serge-create/connect-r/releases/latest)

**Коннект-Р** (`connect-r.exe`) — неофициальный десктопный клиент **1С-Коннект** для Windows, написанный с нуля на **Rust** и **Slint 1.19.1**.

Проект вырос из простой практической задачи: получить быстрый рабочий клиент без JVM, Electron и WebView, который не держит сотни мегабайт в памяти и комфортно живёт на обычных офисных ПК, ноутбуках и терминальных серверах (RDP). Клиент открывается за доли секунды, занимает **~22–29 МБ оперативной памяти** и не грузит процессор в фоне (**0% CPU** в простое — см. [замеры](docs/METRICS.md)). Он совместим с серверным протоколом 1С-Коннект 5.5.6 и умеет подхватывать активную сессию из уже установленного официального клиента без повторного ввода пароля.

> **English summary:** **Connect-R** (`connect-r.exe`) is an unofficial native Windows client for 1C-Connect written in pure **Rust + Slint 1.19.1** without JVM, Electron, or WebView (~22–29 MB RAM, 0% idle CPU). Released under **GPL-3.0-only**; independent project not affiliated with 1C or Buhphone LLC.

<p align="center">
  <img src="docs/media/demo-overview.gif" alt="Обзор Коннект-Р: чаты, заявки Service Desk и переключение тем" width="960" />
</p>

| Чаты — тёмная тема | Чаты — светлая тема (зелёный акцент) |
| --- | --- |
| ![Чаты в тёмной теме](docs/media/chat-dark.png) | ![Чаты в светлой теме с зелёным акцентом](docs/media/chat-light.png) |
| **Заявки Service Desk — карточка (тёмная тема)** | **Очередь заявок — светлая тема (синий акцент)** |
| ![Карточка заявки Service Desk в тёмной теме](docs/media/tickets-dark.png) | ![Очередь заявок Service Desk в светлой теме](docs/media/tickets-light.png) |

*Снимки сделаны во встроенном демо-режиме на тестовых данных. Доступны тёмная, системная и светлая темы (четыре цветовые схемы: зелёная, красная, синяя и серая).*

## Скачать (v0.1.0 beta)

Готовые сборки для **Windows 10 / 11 (x64)**. Все зависимости уже вшиты в исполняемый файл — устанавливать Java или пакеты Visual C++ Redistributable не нужно:

- **[Скачать установщик `connect-r-0.1.0-win64-setup.exe` (~12 МБ)](https://github.com/serge-create/connect-r/releases/download/v0.1.0/connect-r-0.1.0-win64-setup.exe)** — *рекомендуется*. Ставится в профиль пользователя (`%LOCALAPPDATA%\Programs\ConnectR`) без прав администратора, создаёт ярлыки и регистрирует системные уведомления Windows.
- **[Скачать portable-архив `connect-r-0.1.0-win64-portable.zip` (~14,6 МБ)](https://github.com/serge-create/connect-r/releases/download/v0.1.0/connect-r-0.1.0-win64-portable.zip)** — просто распакуйте в удобную папку и запустите `connect-r.exe`.
- **[Релиз v0.1.0 на GitHub](https://github.com/serge-create/connect-r/releases/tag/v0.1.0)** — контрольные суммы `SHA-256` и описание выпуска.

> **Предупреждение SmartScreen:** сборки пока не подписаны коммерческим сертификатом Authenticode, поэтому при первом запуске Windows может показать защитное окно — нажмите **«Подробнее»** → **«Выполнить в любом случае»**.  
> **Посмотреть без входа в аккаунт:** запустите `connect-r.exe --demo` — клиент откроется на встроенном локальном тестовом сервере без выхода в интернет.

## Что уже работает и чего пока нет

Клиент находится в статусе открытой беты (`v0.1.0`). Для ежедневной переписки, обмена файлами и работы с заявками Service Desk он уже полностью пригоден. **Голосовых звонков и удалённого доступа к экрану (RDA) пока нет** — если вы принимаете звонки или подключаетесь к рабочему столу клиентов, держите официальный клиент рядом.

### Уже работает
- **Чаты и присутствие:** личные диалоги, групповые конференции, линии поддержки и деловые контакты в реальном времени (REST + XMPP over WebSocket), статусы сети и индикатор «печатает…».
- **Сообщения:** ответы, пересылка, редактирование и удаление, реакции, закреплённые сообщения, быстрый переход к цитируемому сообщению, поиск по загруженной истории.
- **Файлы и медиа:** отправка и потоковое скачивание файлов, автозагрузка по типам и размеру, превью картинок, встроенный плеер голосовых и аудиофайлов, перетаскивание мышью (Drag&Drop) и вставка из буфера обмена.
- **Service Desk (Заявки):** очереди и фильтры, просмотр и редактирование карточки, создание новых заявок (в том числе прямо из клиентского чата), комментарии, вложения и быстрый переход в чат с клиентом.
- **Вход и безопасность:** подхват сессии из установленного официального клиента 1С-Коннект, вход по QR-коду, хранение токенов в Диспетчере учётных данных Windows (`Windows Credential Manager`), список активных устройств и завершение чужих сеансов.
- **Интеграция с Windows:** системный трей, нативные всплывающие уведомления, автозапуск, автосмена статуса «Нет на месте» при простое или блокировке ПК, диагностика сетевых узлов. По умолчанию работает экономичный программный рендерер (отлично ведёт себя по RDP и без дискретной видеокарты), при желании можно включить аппаратный OpenGL (`femtovg`).

### Пока в разработке (подробный список — в [TASKS.md](TASKS.md))
- **Звонки и видеовстречи:** голосовые вызовы и аудиоконференции (VoIP / SIP + WebRTC), создание видеовстреч в браузере.
- **Удалённый доступ:** подключение к рабочему столу (RDA) и «Доступ по коду».
- **Работа оператора на линии:** карточка активных обращений на главной странице, перевод обращений и внутренние комментарии/черновики специалиста.
- **Корпоративная сеть и вход:** системный прокси Windows (WinHTTP / PAC) и прокси для XMPP-соединения *(сейчас переменные `HTTPS_PROXY` / `HTTP_PROXY` работают только для REST-запросов)*, единый вход OIDC / Kerberos, автообновление из GitHub Releases.
- **Доработки мессенджера:** закрепление чатов в списке, создание и администрирование групп, серверный поиск по всей истории, расширенный пользовательский статус и редактирование профиля.

> **Лицензия и статус:** проект распространяется на условиях `GPL-3.0-only` ([LICENSE](LICENSE), сторонние компоненты — [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)). Это независимая разработка, не связанная с фирмой «1С» и ООО «Бухфон» (Buhphone LLC); все товарные знаки принадлежат их правообладателям.

---

## Устройство репозитория

Весь код собран в единый Cargo workspace ([Cargo.toml](Cargo.toml)) с разделением сетевого ядра, бизнес-логики и графического слоя:

| Каталог / файл | Назначение |
| --- | --- |
| [`crates/connect-sqlite3mc/`](crates/connect-sqlite3mc/Cargo.toml) | Статический C-мост к `SQLite3MultipleCiphers` для чтения локальной базы официального клиента при импорте сессии |
| [`crates/connect-core/`](crates/connect-core/Cargo.toml) | Сетевое ядро и хранилище: REST API, XMPP over WebSocket (RFC 7395), локальный кэш SQLite WAL, файловый сервис, Service Desk, системное хранилище секретов |
| [`crates/app-model/`](crates/app-model/Cargo.toml) | Слой логики приложения (без зависимости от Slint): Tokio-рантайм, команды и события, LRU-кэш медиа, отслеживание присутствия и встроенный мок-сервер `--demo` |
| [`crates/connect-slint-ui/`](crates/connect-slint-ui/Cargo.toml) | Выделенный крейт компиляции `.slint`-разметки (`crates/connect-r/ui/app.slint`) — ускоряет повторную сборку при правках Rust-кода |
| [`crates/connect-r/`](crates/connect-r/Cargo.toml) | Исполняемый файл `connect-r.exe`: связка `app-model` ↔ Slint, интерфейс, трей, уведомления Windows, Drag&Drop и headless-тесты визуальных снимков (`visual_snapshots`) |
| [`packaging/connect-r.iss`](packaging/connect-r.iss) | Скрипт установщика Inno Setup 6 (`AppUserModelID = ConnectR.Desktop`, установка без прав администратора, RU/EN, опциональный автозапуск) |
| [`scripts/`](scripts/build-release.ps1) | PowerShell-скрипты релизной сборки и упаковки (`build-release.ps1`), подключения быстрого линкера (`enable-lld.ps1`) и очистки старых артефактов (`clean-cache.ps1`) |
| [`.github/workflows/`](.github/workflows/ci.yml) | Автоматические проверки CI (`ci.yml`: тесты, `clippy`, сборка `snap`, `--smoke-check`) и выпуск релизов (`release.yml`) |

## Сборка из исходников

### Что понадобится
- Windows 10 / 11 (x64)
- Rust (`stable-x86_64-pc-windows-msvc`, проверено на `rustc 1.100.1`)
- Visual Studio Build Tools 2022 (компонент C++ / MSVC linker)
- *Опционально:* Inno Setup 6 (`ISCC.exe`) — только если хотите локально собирать `setup.exe`

Артефакты компиляции складываются в `.cargo-target` (настроено в `.cargo/config.toml`).

### Быстрый старт для разработчика

```powershell
# (Опционально) Включить быстрый линкер lld-link в текущем окне PowerShell
Set-ExecutionPolicy -Scope Process Bypass
. .\scripts\enable-lld.ps1

# Запустить клиент из исходников в демо-режиме (локальный мок-сервер, без сети)
cargo run -p connect-r -- --demo

# Прогнать все тесты (включая headless-проверку UI-снимков) и линтер
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings

# Быстрая оптимизированная сборка для проверки интерфейса (.cargo-target\snap\connect-r.exe)
cargo build --profile snap -p connect-r
```

### Сборка релизного дистрибутива и установщика

```powershell
# Собрать автономный dist\connect-r.exe (профиль dist, статический CRT), portable ZIP и SHA256SUMS.txt
powershell -ExecutionPolicy Bypass -File scripts\build-release.ps1 -Profile dist -StaticCrt -Zip

# То же самое + установщик Inno Setup 6 (требуется установленный ISCC.exe)
powershell -ExecutionPolicy Bypass -File scripts\build-release.ps1 -Profile dist -StaticCrt -Zip -Installer

# Перепаковать уже собранный dist\connect-r.exe в ZIP без перекомпиляции
powershell -ExecutionPolicy Bypass -File scripts\build-release.ps1 -PackageOnly -Zip

# Посмотреть, сколько места освободит очистка старого кэша сборки (dist\ сохраняется)
powershell -ExecutionPolicy Bypass -File scripts\clean-cache.ps1 -DryRun
```

## Параметры запуска и переменные окружения

### Флаги командной строки
- `--demo` — автономный демо-режим со встроенным мок-сервером и тестовыми чатами/заявками.
- `--smoke-check` — быстрая проверка инициализации SQLite и Tokio-рантайма без открытия окна (используется в CI).
- `--renderer software|gpu` — выбор рендерера: программный `software` (по умолчанию) или OpenGL `gpu` (`femtovg`) с автоматическим откатом на `software` при ошибке драйвера.
- `--theme light|dark` и `--scheme green|red|blue|gray` — тема оформления и акцентный цвет светлой темы.
- `--db <путь>` — путь к файлу базы SQLite.
- `--width <px>`, `--height <px>`, `--maximized` — начальный размер или развёрнутое окно.
- `--withOsStarted` — флаг автозапуска Windows (запускает клиент свёрнутым в трей, если в Настройках включена соответствующая опция).

### Переменные окружения
- `CONNECT_DATA_DIR` — рабочая папка данных клиента (по умолчанию `%LOCALAPPDATA%\ConnectR`).
- `CONNECT_DB_PATH` — переопределить путь к базе данных SQLite.
- `CONNECT_MEDIA_DIR` — папка кэша медиафайлов (по умолчанию `<CONNECT_DATA_DIR>\media`).
- `CONNECT_RENDERER` — аналогично флагу `--renderer` (`software` или `gpu`).
- `CONNECT_BASE_URL` — адрес сервера-роутера (по умолчанию `https://router.1c-connect.com/`).
- `CONNECT_EMAIL`, `CONNECT_PASSWORD` — предзаполнение учётных данных для отладки и автотестов.
- `HTTPS_PROXY`, `HTTP_PROXY` — HTTP-прокси для REST-запросов.
- `RUST_LOG` — уровень подробности логов (например, `RUST_LOG=debug`).

## Где лежат данные и логи

По умолчанию клиент хранит всё в профиле пользователя и не требует прав администратора:

- **База сообщений и кэша (SQLite WAL):** `%LOCALAPPDATA%\ConnectR\connect.db` (в демо-режиме — `demo.db`).
- **Настройки интерфейса:** `%LOCALAPPDATA%\ConnectR\ui_settings.json`.
- **Токены сессии:** системный Диспетчер учётных данных Windows (сервис `connect-r`; в открытом виде в SQLite не хранятся).
- **Кэш аватаров и превью:** `%LOCALAPPDATA%\ConnectR\media\`.
- **Скачанные из чатов и заявок файлы:** `%USERPROFILE%\Downloads\1C-Connect` (папку можно поменять в Настройках).
- **Логи и отчёты о падениях:** `%LOCALAPPDATA%\ConnectR\logs\` (`YYYY-MM-DD HH-MM-SS.log` и `crash.log`).

### Если что-то пошло не так

1. **Проблемы с отрисовкой или чёрное окно (OpenGL / RDP):** если вы переключали рендерер на GPU в настройках или через `CONNECT_RENDERER=gpu`, запустите клиент принудительно в программном режиме: `connect-r.exe --renderer software`.
2. **Не запускается самостоятельная сборка на чистой Windows:** официальные релизы с GitHub собраны со статическим CRT и работают сразу, но для локальных dev-сборок (`cargo build`) на машине должен стоять пакет *Microsoft Visual C++ Redistributable 2015–2022 (x64)*.
3. **Сообщить об ошибке:** откройте issue и приложите свежий лог из `%LOCALAPPDATA%\ConnectR\logs\`. Пароли и токены в журнал не пишутся, но перед отправкой рекомендуем бегло просмотреть файл, чтобы не зацепить личную переписку при включённом `RUST_LOG=debug`.

## Документация

- [docs/PROTOCOL.md](docs/PROTOCOL.md) — описание серверного протокола (REST API, XMPP over WebSocket, обмен файлами, Service Desk).
- [docs/DECISIONS.md](docs/DECISIONS.md) — архитектурные решения, выбор лицензии и сравнение рендереров Slint.
- [docs/METRICS.md](docs/METRICS.md) — методика и результаты замеров памяти, времени старта и нагрузки на CPU.
- [docs/RELEASE_PLAN.md](docs/RELEASE_PLAN.md) и [docs/PROGRESS.md](docs/PROGRESS.md) — план подготовки релиза, чеклист проверок и журнал прогресса.
- [TASKS.md](TASKS.md) — актуальный бэклог нереализованных функций и известных мелочей.
- [SECURITY.md](SECURITY.md) — хранение учётных данных, сетевая безопасность и политика сообщения об уязвимостях.
- [CHANGELOG.md](CHANGELOG.md) — история изменений по версиям.
- [LICENSE](LICENSE) и [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) — текст лицензии `GPL-3.0-only` и уведомления о сторонних библиотеках.
