# Прогресс реализации («Коннект-Р»)

> UI-клиент **«Коннект-Р»** на **Rust + Slint 1.19.1** (`renderer-software` по умолчанию + опциональный GPU `renderer-femtovg`). Все демо-проверки выполнялись на локальном мок-сервере `--demo` с плейсхолдерами и изолированной БД (`%LOCALAPPDATA%\ConnectR\demo.db`).

## Визуальное оформление и темы

### Двойная тема и цветовые схемы
- `crates/connect-r/ui/theme.slint`: `global Theme` с `dark-mode` и `light-scheme` (0..3), 0 хардкодных цветов вне `theme.slint`.
- Режимы: **Светлая** (4 цветовые схемы: Красная `#AC2226`, Зеленая `#30774B`, Синяя `#3E5F8A`, Серая `#3E4447`), **Тёмная** (фиксированная палитра), **Как в системе** (`HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize\AppsUseLightTheme`).
- Живое переключение без перезапуска, сохранение между запусками, флаги CLI `--theme light|dark` и `--scheme red|green|blue|gray`.
- Синхронизация светлого/тёмного системного заголовка окна Windows (`DWMWA_USE_IMMERSIVE_DARK_MODE = 20`).

### Ключевые улучшения UI и рендера
1. Режим выбора сообщений с круглыми галочками + «Копировать как текст» (автор, время, текст) + «Копировать» для одного сообщения.
2. Автоссылки `tel:` отключены, `mailto:` оставлены (`rich_text::tests::email_linkified_and_phone_not_linkified`).
3. 0 перерисовок в простое в обоих режимах: `software` — `frames: 0, fps: 0.0`; `gpu (femtovg)` — `frames: 0, fps: 0.0`.
4. Ширина пузырей по содержимому, имена клиентов вместо технических ID, перевод служебных префиксов заявок (`CHANGE:`, `STAGE:`, `STATUS:`, `ASSIGN:`, `PRIORITY:`, `CREATE:`, `CLOSE:`).
5. Полный набор эмодзи Unicode (912 эмодзи по 6 категориям + «Недавние») с 7 нижними вкладками.

### Защита от визуальных регрессий
- Быстрый профиль `--profile snap` (`.cargo-target\snap\connect-r.exe`).
- Headless software-тест снимков и геометрии [visual_snapshots.rs](../crates/connect-r/tests/visual_snapshots.rs) с одобренными эталонами в `crates/connect-r/tests/snapshots/` (`bubble_short_dark`, `bubble_long_dark`, `bubble_feed_dark`, `chat_list_dark`, `composer_dark`, `main_window_dark`, `main_window_light`, `media_bubbles_dark`, `ticket_card_and_system_pills_dark`, `ticket_card_and_system_pills_light`).

## Основные экраны — сводка готовности

| № | Пункт | Статус | Как проверено |
| --- | --- | --- | --- |
| 1 | Светлая (4 схемы) и тёмная темы, Segoe UI, DWM-заголовок | ✅ Готово | `main_window_{dark,light}.png`, `--demo` |
| 2 | Экран входа (Вход / Доступ по коду, ошибки, глазок, язык, настройки) | ✅ Готово | `controller_flow.rs` |
| 3 | Каркас окна (`NavRail` 56px, сплиттер, min `741×644`, тултип `z: 50`) | ✅ Готово | `main_window_{dark,light}.png` |
| 4 | Список чатов (Линии, Клиенты + карусель, Коллеги, поиск, фильтры, `+`, контекстное меню, создание группы) | ✅ Готово | `chat_list_dark.png`, `controller_flow.rs` |
| 5 | Чат (дудл-фон, оба типа пузырей слева с аватаром в конце серии, системные, файлы, картинки с/без подписи, встроенные карточки заявок) | ✅ Готово | `bubble_*_dark.png`, `main_window_{dark,light}.png`, `media_bubbles_dark.png` |
| 6 | Поле ввода (ответ, редактирование, пересылка, эмодзи, `@`-упоминания, режим выбора) | ✅ Готово | `composer_dark.png` |
| 7 | Боковые панели (профиль, группа с короной, файлы по месяцам, общие группы) | ✅ Готово | `--demo` |
| 8 | Заявки (таблица, фильтры, колонки, оверлей карточки с 3 вкладками и историей) | ✅ Готово | `ticket_card_and_system_pills_{dark,light}.png`, `controller_flow.rs` |
| 9 | Настройки (все 7 разделов, QR, проверка хостов, выход) | ✅ Готово | `controller_flow.rs`, `--demo` |
| 10 | Домашний экран (онлайн/переподключение) и Удалённый доступ (`Новый сеанс` disabled) | ✅ Готово | `--demo` |
| 11 | Трей (`init_tray` отложен на 150 мс), toast, overlay-бейдж панели задач, звук | ✅ Готово | `platform.rs`, `clippy -D warnings` |

## Медиа, буфер обмена, drag&drop и контекстные меню

| № | Возможность | Статус | Где реализовано | Как проверено |
| --- | --- | --- | --- | --- |
| 1 | Превью картинок с сохранением пропорций (несколько в одном сообщении, LRU + дисковый кэш) | ✅ Готово | `app-model/src/media.rs`, `connect-r/src/bridge/` (`fit_preview_size`), `message_bubble.slint` (`image-fit: contain`) | `fit_preview_size_preserves_aspect_ratio`, `media_bubbles_dark.png` |
| 2 | Просмотр картинки (lightbox): открытие, Esc/клик вне, «Сохранить», «Открыть в системе» | ✅ Готово | `image_lightbox.slint`, `main.rs` (`on_open_viewer_in_system`, `on_save_viewer_image`) | `cargo clippy -D warnings` |
| 3 | Аудио и голосовые: Play / Pause / Stop, переключение между сообщениями, fallback «открыть в системе» | ✅ Готово | `app-model/src/worker/` (`AudioController`), `demo.rs` (валидный PCM WAV), `message_bubble.slint` | `audio_controller_falls_back_to_system_player_on_invalid_file` |
| 4 | Аватары с сервера (круглые, кэш в чатах, шапке и ленте сообщений) | ✅ Готово | `app-model/src/media.rs`, `bridge/` (`msg_avatar_urls` + `AvatarReady`), `message_bubble.slint` | `decode_avatar_and_preview_bounds` |
| 5 | Файлы: скачать, открыть, «Сохранить как…», «Показать в папке» | ✅ Готово | `commands.rs` (`ShowAttachmentInFolder`), `events.rs` (`FileReadyToReveal`), `platform.rs` (`explorer.exe /select,`) | `cargo test --workspace`, `clippy -D warnings` |
| 6 | Вставка картинки из буфера обмена в поле ввода и отправка | ✅ Готово | `composer.slint` (`paste-check() -> bool`), `main.rs` (`read_clipboard_image_png` → `SendImageBytes`) | `cargo test --workspace`, `clippy -D warnings` |
| 7 | Перетаскивание файлов в окно (drag&drop) | ✅ Готово | `main.rs` (`WindowEvent::DroppedFile` → `SendFile`) | `cargo clippy -D warnings` |
| 8 | Вырезать / Копировать / Вставить / Выделить всё в контекстном меню и по Ctrl+C/V/X/A (лат. и кир.) | ✅ Готово | `editable_text_input.slint`, `composer.slint`, `login_screen.slint`, `tickets_screen.slint` | `composer_dark.png`, `cargo test --workspace` |

### 18 функций `connect-core`

| Функция | Где в `app-model` / UI | Тест / проверка |
| --- | --- | --- |
| `sync_pinned_messages` | `worker.rs` (`cmd_select_chat`, `cmd_toggle_pin`, `active_pinned_messages`), `demo.rs` | `controller_flow::syncs_pinned_messages_on_select_chat` (`b5378d3`) |
| `start_realtime_on` | Вызывается внутри `start_realtime` | `connect-core` |
| `load_cached_ticket_system_data` | `worker.rs` (`load_and_emit_ticket_system_data`, `cmd_init`, `cmd_load_tickets`) | `controller_flow::ticket_executors_edit_and_shadowing_flow` (`7e74e68`) |
| `status_by_id` | `state.rs` (`build_ticket_summary_vm`) | `state::tests::ticket_system_data_resolves_labels_and_durations` |
| `open_status_ids` | `worker.rs` (`cmd_load_tickets`) | `state::tests::ticket_system_data_resolves_labels_and_durations` |
| `closed_status_ids` | `worker.rs` (`cmd_load_tickets`) | `state::tests::ticket_system_data_resolves_labels_and_durations` |
| `all_active_status_ids` | `worker.rs` (`cmd_load_tickets`) | `state::tests::ticket_system_data_resolves_labels_and_durations` |
| `kind_by_id` | `state.rs` (`build_ticket_summary_vm`) | `state::tests::ticket_system_data_resolves_labels_and_durations` |
| `type_by_id` | `state.rs` (`build_ticket_summary_vm`) | `state::tests::ticket_system_data_resolves_labels_and_durations` |
| `channel_by_id` | `state.rs` (`build_ticket_summary_vm`) | `state::tests::ticket_system_data_resolves_labels_and_durations` |
| `format_duration_hhmm` | `state.rs` (`build_ticket_summary_vm`) + `tickets_screen.slint` | `state::tests::ticket_system_data_resolves_labels_and_durations` |
| `parse_duration_hhmm` | `state.rs` (`validate_duration_hhmm`, `TicketEditDraft::build_patch_request`) | `state::tests::ticket_system_data_resolves_labels_and_durations`, `ticket_executors_edit_and_shadowing_flow` |
| `fetch_ticket_executors` | `worker.rs` (`cmd_select_ticket`, `cmd_fetch_ticket_executors`) + выбор исполнителя в `tickets_screen.slint` | `controller_flow::ticket_executors_edit_and_shadowing_flow` (`6683074`) |
| `edit_ticket` | `worker.rs` (`cmd_save_ticket_edit`) + подтверждение сохранения в `tickets_screen.slint` | `controller_flow::ticket_executors_edit_and_shadowing_flow` (`6683074`) |
| `set_ticket_shadowing` | `worker.rs` (`cmd_set_ticket_shadowing`) + меню глаза и подтверждение в `tickets_screen.slint` | `controller_flow::ticket_executors_edit_and_shadowing_flow` (`6683074`) |
| `subscription_label_ru` | `state.rs` (`TicketSummaryVm`, `TicketDetailVm`), `worker.rs` (toast), шапка карточки в `tickets_screen.slint` | `controller_flow::ticket_executors_edit_and_shadowing_flow` (`6683074`) |
| `edit_ticket_message` | `worker.rs` (`cmd_edit_ticket_message`) + кнопка `Изм.` и баннер редактирования в `tickets_screen.slint` | `controller_flow::ticket_executors_edit_and_shadowing_flow` (`f0dd65e`) |
| `delete_ticket_message` | `worker.rs` (`cmd_delete_ticket_message`) + кнопка `Удал.` и подтверждение в `tickets_screen.slint` | `controller_flow::ticket_executors_edit_and_shadowing_flow` (`f0dd65e`) |

## Волна 1: Фундамент, UI-фиксы и брендинг `Коннект-Р` (`P0.1`–`P0.4`, `P1.9`, 2026-12-28)

- **`P0.1` (`44ceff8`, доработка `abe1431`):** навигация к источнику ответа/пересылки и из поиска (`JumpToMessage`, `OpenReplySource`, `OpenForwardSource`, `NavigateToChat`) проверена; исправлен баг `emit_active_feed(true)` в `cmd_jump_to_message` при подгрузке ранних страниц, добавлен тест прямого `JumpToMessage` в `controller_flow.rs`.
- **`P0.2`:** закрыты все запросы расширений ядра `connect-core` (`ChatSummary` метаданные последнего сообщения и `member_count`, `ChatMessage.author_avatar_url`/`raw_message`, `agents.avatar_url`, таблица `support_lines`). Полностью удалены sidecar-БД `system_meta.db`, зависимость `rusqlite` из `app-model` и повторные HTTP-вызовы `fetch_contacts`/`fetch_support_lines`/`fetch_chat_history`.
- **`P0.3` (`7caced6`):** записи SQLite WAL в `connect-core` (`service.rs` и `xmpp.rs::dispatch_message`) вынесены в `tokio::task::spawn_blocking`.
- **`P0.4` (пройдено пользователем на живом аккаунте 2026-12-28):** живой вход, XMPP, список чатов без `system_meta.db` и Заявки Шаг 1 подтверждены; по итогам проверки сразу исправлены 4 UI-бага (`4ac5a4e`):
  - клик по карточке заявки в чате открывает оверлей поверх чата (без увода на страницу «Заявки»);
  - добавлены отступы и `min-width: 280px` для пузырей с картинкой и подписью (`media_bubbles_dark.png` обновлён);
  - добавлены хоткеи `Ctrl+F` (`Ctrl+А`) и `Ctrl+L` (`Ctrl+Д`);
  - вынесен единый `EditableTextInput` с ПКМ-меню и `Ctrl+A/C/V/X` (лат. + кир.) для всех полей ввода.
- **`P1.9` (`86ece30`):** внедрён брендинг **`Коннект-Р`** + иконка **AB-1** (многоразмерный `app-icon.ico` + `VERSIONINFO` в `build.rs`, `app-icon.png` в окне/экране входа/«О приложении», `app-icon-32.png` в трее), убран `Toast::POWERSHELL_APP_ID` в пользу собственного `HKCU\Software\Classes\AppUserModelId\ConnectR.Desktop` (`DisplayName = Коннект-Р`), починен поиск главного окна по PID (`EnumWindows`) для бейджа непрочитанных и DWM-заголовка, аудит `@image-url` = 0 пропусков.

## Волна 1.5: Исправление багов живой проверки (`Главная` + раздел `Коллеги`, 2026-12-28)

- **Задача 1 (`9472fb6`) — Главная показывает только свои активные заявки:**
  - Подтверждён контракт: Главная вызывает `GET v1/list/ticket/my/?sort=update&limit=2147483647` **без** параметра `iam`, фильтрует заявки на клиенте (незавершённые `status.type != FINISHED && != CANCELLED` или с непрочитанными/важными событиями по подписке) и делит их по `executor.id == current_user_id` на «Заявки в работе» (`OPEN`) и «Мои заявки» (`MY`).
  - Добавлен `ConnectService::sync_my_tickets` (с 401-реавторизацией и сохранением через `spawn_blocking`) + тест `test_sync_my_tickets_query_and_401_reauth`.
  - В `app-model` и `connect-slint` список заявок Главной (`home-tickets` / `LoadHomeTickets` / `HomeTicketsUpdated`) отделён от общей очереди раздела «Заявки», выпадающий фильтр переведён на оригинальные пункты «Все заявки», «Мои заявки», «Заявки в работе», в `--demo` добавлено разделение `/v1/list/ticket/` и `/v1/list/ticket/my/`.
- **Задача 2 (`0c2422b`) — Раздел «Коллеги», 4 вкладки и бейджи непрочитанных:**
  - Подсказка кнопки в `NavRail` исправлена на **`Коллеги`** (вместо «Контакты»).
  - `ChatFilterTab` и `chat_matches_section_and_filter` строго ограничивают раздел `4` чатами из `v2/list/contacts/`: `Все` (`P2P | Conference | BusinessContact`, без `SupportLineReceived`/`SupportLineProvided`), `Группы` (`Conference`), `Коллеги` (только `P2P`), `Другие` (только `BusinessContact`).
  - Счётчики непрочитанных разделены по разделам (`Линии`, `Клиенты`, `Заявки`, `Коллеги` в `NavRail`, общая сумма для бейджа панели задач Windows). В `--demo` добавлены деловые контакты (`business_contacts`).

## Волна 2А: Заявки — Шаг 2 (`P2.1`, 2026-12-28)

- **`connect-core` (`46f6057`):**
  - `PUT v1/ticket/` (`create_ticket` с `additional_fields` + сохранение в SQLite), `GET v1/ticket/clients/` (`fetch_ticket_clients` → `Vec<CounterpartShortResponse>`), `POST v2/search/provided/line/users/` (`search_ticket_initiators` — локальные клиенты линии + облачный поиск агента-инициатора для `CreateTicketRequest.initiator_id`), точечная догрузка справочников `v1/ticket/data/{channel,kind,status,type,cancel/status}/`.
  - Загрузка файлов заявки (`POST {fs_url}app/api/v1/check/` + multipart `POST {fs_url}app/api/v1/upload/ticket/` с прогрессом → `ticket_files`), удаление файла через XMPP `ServiceRequestFileDeleted`.
  - Прямая обработка входящих XMPP-событий справочников (`service-request-status/*`, `service-kind/*`, `service-request-type/*`, `service-kind-in-support-line-kind/*`, `service-request-type-in-service-kind/*`, поддержка повторяющихся `<next_statuses>`).
- **`app-model` + `--demo` (`ccbd79c`):**
  - Черновик `TicketCreateDraft` с каскадной валидацией и дефолтами (`1С-Коннект`, `Стандартный`, `Новая`, текущий пользователь), поиск заказчиков, предзаполнение формы из клиентского чата / сообщения, загрузка (с прогрессом) и удаление файлов заявки, мок-маршруты в `demo.rs` (исправлен формат `servers.fs.host` для `--demo`), 3 новых E2E-теста в `controller_flow.rs`.
- **`connect-slint` (`d862496`):**
  - Подключена кнопка `+` над таблицей заявок (`tickets_screen.slint`), добавлена 2-колоночная модалка `ticket_create_modal.slint` с каскадами (`Линия*` → `Заказчик*`/`Исполнитель*`, `Услуга*` → `Вид работ*`), поиском заказчика и выводом ошибок сервера на русском.
  - Действие «Создать заявку» в шапке клиентского чата (`chat_header.slint`) и в контекстном меню сообщения (`main_popups.slint`) с предзаполнением линии, заказчика и описания.
  - Вкладка «Файлы» в карточке заявки (`ticket_detail_left.slint`, `ticket_detail_dialogs.slint`): «Прикрепить файл» (`rfd::FileDialog`) + прогресс-бар, «Удалить» с диалогом подтверждения; попутно исправлена перепутанная привязка `Услуга*`/`Вид работ*` в карточке заявки.
- **Пост-ревью исправления Волны 2А (`3b3c4a3`..`63eee11`, 2026-12-28 — 2026-12-29):**
  - `3b3c4a3`: убрано пустое пространство под футером в модалках создания и просмотра заявки.
  - `8dbd1d0`, `6120a2a` (`connect-core`): выровнены `additional_fields` в XMPP-событиях заявок, составной PK и перезапись в SQLite (`ticket_files.local_path` в разрезе `ticket_id`), парсер HTTP 413 (код 7), фильтрация `ZERO_UUID` и сохранение переходов статусов при `status/add`.
  - `124e992`, `30eacaf` (`app-model`): формат дедлайна `dd.MM.yyyy HH:mm±HH:MM`, фильтрация оказываемых линий, строгие каскады, сортировка начального статуса по рангу типа, очистка устаревших списков линий, обработка sentinel-дат и события `TicketCreateFailed`.
  - `b9ff65a`, `63eee11` (`connect-slint`): сброс исполнителя при смене линии, блокировка каскадов «Услуга»/«Вид работ», скрытие кнопки создания и пункта контекстного меню без `access_to_service_desk`, закрытие под-пикера по `Escape`, пустые состояния списков и обработка `TicketCreateFailed`.

## Этап 0: Предрелизный рефакторинг и гигиена (2026-12-29)

- **Пользовательские пути и логирование:** все пути рантайма переведены на `connect_core::default_data_dir()` / `default_db_path()` (`%LOCALAPPDATA%\ConnectR`); подключён ротируемый файловый лог `logs\connect-r.log` и `std::panic::set_hook` → `logs\crash.log`.
- **Устранение демо-утечек в боевом режиме:** `populate_static_demo_panels`, `SidePanel`, `RemoteScreen`, `CheckHostsDialog`, `QrCodeDialog` и `mention:`-ссылки строго изолированы за `--demo`; в `SettingsScreen` привязаны реальные данные пользователя, `CARGO_PKG_VERSION` и бренд «Коннект-Р».
- **Исправления функционала и системной интеграции:** `AppCommand::ForwardMessagesTo` (множественная пересылка нескольким получателям), `AppCommand::OpenTicketClientChat` (переход к чату конкретной заявки), `on_ticket_send_reply` по `selected_ticket_id`, учёт `popup_notifications` для Toast; встроенный Windows-манифест (`assets/connect-r.manifest`: `PerMonitorV2`, `asInvoker`, `Common-Controls` v6, Win7–11, `longPathAware`) и полные `VERSIONINFO` (`CompanyName`, `LegalCopyright`); обновлён `scripts/build-release.ps1` (относительные пути, `-Profile dist` по умолчанию, pre-flight `test`/`clippy`, `SHA256SUMS.txt`).
- **Структурный рефакторинг и консолидация workspace (`319586b`..`4de8323`):** разнесены монолиты `app-model/src/state.rs` → `state/{mod,chats,messages,tickets}.rs` и `connect-r/src/bridge.rs` → `bridge/{mod,events,models,helpers}.rs`; удалены устаревшие `ui-qt6/` и `connect-app` (архивный тег `archive/pre-slint-only-2026-12-29`); создан единый корневой Cargo workspace (`connect-sqlite3mc`, `connect-core`, `app-model`, `connect-slint-ui`, `connect-r`).

## Проверки и метрики

- `cargo test --workspace` — 100% PASS (включая `connect-core`, `app-model`, `controller_flow`, `connect-r` и headless `visual_snapshots`)
- `cargo clippy --workspace --all-targets -- -D warnings` — **0 предупреждений**
- `cargo test -p connect-r --test visual_snapshots` — **OK** (`headless_snapshots_and_geometry`)
- `scripts\build-release.ps1 -Profile dist` (`dist\connect-r.exe`) — **OK**, подтверждены встроенные ресурсы `RT_MANIFEST` (ID 1) и `VERSIONINFO` (`ProductName = Коннект-Р`, `OriginalFilename = connect-r.exe`, `CompanyName`, `LegalCopyright`, `FileVersion = 0.1.0`) и `dist\SHA256SUMS.txt`
- Сводный предрелизный аудит и план выпуска зафиксированы в [RELEASE_PLAN.md](RELEASE_PLAN.md).

| Метка | `startup_ms` | `ws_avg_mb` | `private_avg_mb` | `private_peak_mb` | `cpu_avg_pct` | Idle repaints (SW / GPU) |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| `before_parity` | 172 | 49.3 | 24.4 | 25.3 | 0.40% | — |
| `after_p0` | 1094 (cold) | 49.6 | 24.3 | 24.4 | 0.13% | 0 / 0 |
| `after_parity` | 173 | 47.1 | 22.2 | 22.4 | 0.03% | 0 / 0 |
| **`after_wave1`** | **240** | **49.1** | **23.7** | **23.8** | **0.02%** | **0 (`fps: 0.0`)** |
