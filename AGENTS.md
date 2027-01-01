# AGENTS.md — Руководство для разработчиков и ИИ-агентов (Коннект-Р)

**Коннект-Р** (`connect-r.exe`) — нативный клиент 1С-Коннект для Windows (x64) на чистом **Rust + Slint 1.19.1** под лицензией `GPL-3.0-only`.

---

## 1. Базовые правила

1. **Только Rust + Slint в рантайме.** Никаких Java/JVM, Electron, WebView, Node.js или Python в итоговом приложении (Rust-крейты с C-зависимостями допустимы).
2. **Никаких `todo!()`, `unimplemented!()` и скрытых заглушек** в рабочем коде. Нереализованные пункты UI должны быть явно помечены/отключены, а не имитировать успех.
3. **Только ASCII-пути в репозитории и сборке.** Новые файлы, крейты и временные каталоги создавайте только по ASCII-путям. При этом `connect-r.exe` в рантайме обязан корректно работать с `%LOCALAPPDATA%\ConnectR` в профилях Windows с кириллицей.
4. **Не тестируйте изменяющие действия на реальных рабочих чатах и заявках.** Отправку, правку, удаление, реакции, файлы и создание/редактирование заявок проверяйте во встроенном `--demo` режиме или в выделенных тестовых чатах/заявках. Учитывайте серверный лимит активных сессий (HTTP 405).
5. **Никаких секретов и персональных данных в Git.** Не коммитьте `*.db`, `*.log`, токены, пароли, дампы переписок, `dist/`, `.cargo-target/` и реальные ФИО/e-mail/телефоны в тестах или скриншотах.

---

## 2. Архитектура workspace и разделение слоёв

Единый Cargo workspace в корне (`Cargo.toml`, общий кэш сборки `.cargo-target` настроен в `.cargo/config.toml`):

| Крейт / каталог | Ответственность |
| --- | --- |
| `crates/connect-sqlite3mc/` | Статический C-мост `SQLite3MultipleCiphers` для чтения локальной БД официального клиента при импорте сессии |
| `crates/connect-core/` | Протокол и хранилище (без UI): REST (`api.rs`), XMPP over WebSocket RFC 7395 (`xmpp/`), SQLite WAL (`storage/`), сервисы и Service Desk (`service/`, `tickets.rs`), системное хранилище секретов (`secrets.rs`), диагностика хостов (`diagnostics.rs`), импорт сессии (`import_session.rs`) |
| `crates/app-model/` | Бизнес-логика (без зависимостей от `slint` и `rusqlite`): Tokio-рантайм, команды/события (`commands.rs`, `events.rs`, `state/`, `worker/`), LRU-кэш медиа (`media.rs`, лимит 64 МБ RGBA), присутствие (`presence.rs`), автономный `--demo` мок-сервер (`demo.rs`) |
| `crates/connect-slint-ui/` | Выделенный крейт компиляции `crates/connect-r/ui/app.slint` — ускоряет инкрементальные сборки при правках Rust-кода |
| `crates/connect-r/` | Бинарник `connect-r.exe`: связка `app-model` ↔ Slint (`bridge/`, `callbacks/`), разметка (`ui/theme.slint`, `ui/components/`, `ui/screens/`), интеграция с Windows (`platform.rs`), настройки (`settings.rs`), CLI/рендереры (`cli_backend.rs`), звук (`rodio`), headless-тесты (`tests/visual_snapshots.rs`) |
| `packaging/connect-r.iss` | Скрипт установщика Inno Setup 6 (установка в профиль пользователя, ярлыки с `AppUserModelID = ConnectR.Desktop`, RU/EN) |
| `scripts/` | `build-release.ps1` (сборка/ZIP/инсталлятор/SHA-256), `enable-lld.ps1` (быстрый линкер `lld-link`), `clean-cache.ps1` |

### Границы слоёв
- `connect-core` — никакого UI; все записи в SQLite WAL из `async fn` выполнять через `tokio::task::spawn_blocking`.
- `app-model` — не тянуть `slint` и `rusqlite`; всё взаимодействие с `connect-r` идёт через `AppCommand` / `AppEvent`.
- `connect-r` — никакой блокирующей работы в UI-потоке; обновления UI только через `slint::Weak::upgrade_in_event_loop` / `invoke_from_event_loop`.
- Все цвета, отступы, радиусы и шрифты — только в `crates/connect-r/ui/theme.slint` (`global Theme`), без захардкоженных цветов и размеров UI в `.rs`.

---

## 3. Ключевые технические решения и безопасность

- **Рендереры Slint 1.19.1:** в бинарник по умолчанию вкомпилированы `renderer-software` (дефолт: ~22–29 МБ Private RAM, ~170 мс старт, 0% CPU в простое, стабилен по RDP) и `renderer-femtovg` (опциональный OpenGL с автооткатом на `software`).
- **Секреты сессии:** `token` и `xmpp_password` хранятся в системном хранилище ключей ОС (`SecretStore` / `keyring`, сервис `"connect-r"`). `password_md5` никогда не сохраняется на диске. Для `--demo`, `--smoke-check`, `remember_me = false` и тестов используется `MemorySecretStore`.
- **Файлы и сеть:** вложения качаются потоково в `.part` с атомарным `rename` (лимит 100 МиБ), с проверкой имён/путей на path traversal, symlink/reparse-point и защитой от прямого запуска опасных расширений. URL проверяются на допустимые схемы (`https`/`wss`). Локальные каталоги и БД защищаются Windows DACL.
- **Звук и уведомления:** системный трей + нативные Toast-уведомления с `AppUserModelID = ConnectR.Desktop`; звук уведомлений синтезируется через `rodio` (без постоянной загрузки аудио-потока).
- **Данные в рантайме:** `%LOCALAPPDATA%\ConnectR\` (`connect.db`, `ui_settings.json`, `media\`, `logs\`); переопределяется переменными `CONNECT_DATA_DIR`, `CONNECT_DB_PATH`, `CONNECT_MEDIA_DIR`.

---

## 4. Команды разработки, проверок и сборки

```powershell
# (Опционально) Включить быстрый линкер lld-link в текущей сессии PowerShell
Set-ExecutionPolicy -Scope Process Bypass
. .\scripts\enable-lld.ps1

# Запуск из исходников в автономном демо-режиме (без сети)
cargo run -p connect-r -- --demo

# Тесты и линтер всего workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings

# Headless-тесты визуальных снимков и геометрии
cargo test -p connect-r --test visual_snapshots

# Быстрая сборка для визуальной проверки правок .slint (.cargo-target\snap\connect-r.exe)
cargo build --profile snap -p connect-r

# Релизная сборка (+crt-static, portable ZIP, установщик Inno Setup 6, SHA256SUMS.txt)
powershell -ExecutionPolicy Bypass -File scripts\build-release.ps1 -Profile dist -StaticCrt -Zip -Installer

# Smoke-проверка БД и Tokio-рантайма без открытия окна
dist\connect-r.exe --smoke-check
```

Профили сборки в `Cargo.toml`: `dev`/`test` (быстрая пересборка), `snap` (пиксельно идентичен релизу без LTO для визуальных проверок), `release` (быстрый оптимизированный билд без LTO), `dist` (`lto = "fat"`, `codegen-units = 1`, `strip = true` — финальная поставка).

---

## 5. Известные особенности Slint и визуальный контроль

### Грабли layout-движка Slint (`cargo check` их не ловит)
- `max-width` у элемента внутри `HorizontalLayout { alignment: start; }` без явного `preferred-width` схлопывает элемент в узкую полоску. Для пузыря «по содержимому» задавайте `preferred-width` от текста + отступов через `min(..., лимит)`, `max-width` = лимит, `horizontal-stretch: 0`, а рядом ставьте распорку `Rectangle { horizontal-stretch: 1; }`.
- `alignment: center | start | end` у `HorizontalLayout`/`VerticalLayout` отключает растяжение детей (`stretch: 1` перестаёт работать). Растягиваемые поля (например, поиск) кладите в layout без `alignment`, центрируя распорками.
- Не создавайте цикл «ширина пузыря от текста, а высота текста от ширины пузыря»: ограничивайте ширину текста сверху явным максимумом при `wrap: word-wrap`.

### Гейт перед коммитом правок `.slint`
1. Делайте правки по одному экрану или компоненту за шаг.
2. Соберите `cargo build --profile snap -p connect-r` и прогоните `cargo test -p connect-r --test visual_snapshots`.
3. Обязательно проверьте глазами затронутый экран в `--demo` (в светлой и тёмной темах) на отсутствие схлопнутых пузырей, наложений текста и пустых списков.
4. Эталонные PNG в `crates/connect-r/tests/snapshots/` (`UPDATE_SNAPSHOTS=1`) обновляйте только после визуальной проверки новых снимков.

---

## 6. Дорожная карта (открытые направления)

- **Сеть и корпоративный вход:** системный прокси Windows (WinHTTP / PAC) и прокси для XMPP WebSocket; корпоративная авторизация OIDC / SPNEGO Kerberos; автообновление из GitHub Releases.
- **Мессенджер:** закрепление чатов, расширенный пользовательский статус, фильтры списков контактов и клиентов, реальные данные боковых панелей (файлы/участники/профиль/общие группы), создание и администрирование конференций, серверный и глобальный поиск, редактирование профиля и смена пароля.
- **Линии поддержки:** карточка открытых обращений на главной странице, переадресация, внутренние комментарии и черновики специалиста.
- **Голос, видео и удалённый доступ:** ссылка на видеовстречу в браузере, голосовые звонки и аудиоконференции (VoIP / SIP + WebRTC), удалённый доступ к рабочему столу (RDA) и «Доступ по коду».

---

## 7. Git и стиль коммитов

- Используйте Conventional Commits (`feat(...)`, `fix(...)`, `docs(...)`, `refactor(...)`, `chore(...)`).
- Коммитьте только после прохождения `cargo test --workspace` и `cargo clippy --workspace --all-targets -- -D warnings`.
- Не делайте `git push` без явной просьбы, не используйте `--force` и деструктивные сбросы чужой истории.
