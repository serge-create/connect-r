# TASKS: Нереализованный и заглушенный функционал (1С-Коннект Desktop → Rust)

Единый реестр нереализованного функционала, UI-заглушек и техдолга клиента «Коннект-Р» (`connect-core` + `connect-r`) для протокола 1С-Коннект Desktop 5.5.6.

> **Правила ведения файла:**
> - Брать задачи сверху вниз (приоритет `P0` → `P1` → `P2` → `P3` → `P4`) или по прямому указанию пользователя.
> - Отмечать `[x]` только после полной реализации и проверки (`cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, визуальная проверка скриншотов для правок UI).
> - Одна законченная задача (один экран / компонент / контракт) = один коммит.
> - Секреты, токены, пароли и персональные данные сюда не писать.

Срез обновлён по состоянию кода и документации на 2026-12-30. Сводный план предрелизной подготовки, гейты безопасности/лицензирования и чеклист выпуска ведутся в [docs/RELEASE_PLAN.md](docs/RELEASE_PLAN.md).

---

## P0 — Завершение текущих задач, техдолг `connect-core` и живая верификация

- [x] **P0.1** Завершить навигацию к источнику ответа/пересылки (`JumpToMessage`, `OpenReplySource`, `OpenForwardSource`, `NavigateToChat` в `crates/app-model/src/{commands,events,worker/}.rs`) + UI-связку в `crates/connect-r` и тесты *(исправлен баг `emit_active_feed(true)` при подгрузке старых страниц в `cmd_jump_to_message` и добавлен тест на прямой `JumpToMessage`)*.
- [x] **P0.2** Закрыть запросы расширений ядра в `connect-core` (`models.rs`, `service.rs`, `storage.rs`):
  - поля последнего сообщения в `ChatSummary`: `last_message_author_id`, `last_message_author_name`, `last_message_is_outgoing`, `last_message_read_time`, `last_read_message_id` (убран обход `refresh_last_messages_cache` через чтение кэша сообщений каждого чата при старте);
  - `member_count: Option<u32>` в `ChatSummary` (вычисляется из `ConferenceResponseV2.members` в `v2/list/contacts/` без `leave_time`; число участников конференции в списке и шапке);
  - `author_avatar_url: Option<String>` в `ChatMessage` + `agents.avatar_url` (реальные аватары авторов в групповых чатах);
  - сырой `<buhphone>` XML (`ChatMessage.raw_message`, `ChatSummary.last_message_type`, `ChatSummary.last_message_raw`) + таблица `support_lines` (`load_cached_agents`, `load_cached_support_lines`) для полного отказа от sidecar-кэша `system_meta.db`, зависимости `rusqlite` в `app-model` и лишних HTTP-запросов.
- [x] **P0.3** Вынести записи SQLite WAL в `connect-core` в `tokio::task::spawn_blocking`. *(Все `async fn` в `service.rs` и `dispatch_message` в `xmpp.rs` переведены на `spawn_blocking`, добавлен тест `test_concurrent_async_sqlite_writes_via_spawn_blocking_no_deadlock`.)*
- [x] **P0.4** Провести живую верификацию `ui-slint` и Шага 1 заявок на реальной учётной записи пользователя *(пройдено пользователем 2026-12-28; найденные при проверке 4 UI-бага исправлены, брендинг и Toast AUMID вынесены в `P1.9`)*:
  - вход (включая обработку HTTP 405 — лимит сессий);
  - живой XMPP-поток (присутствие, «печатает…», входящие сообщения, реакции, URL аватаров и превью);
  - раздел «Заявки» (очередь, фильтры, карточка, смена статуса/исполнителя, отправка сообщения, скачивание файла, «Перейти в чат»);
  - изменяющие действия — только в `CONNECT_TEST_CHAT` / `CONNECT_TEST_TICKET`.

---

## P1 — «Оживление» уже свёрстанного UI в `ui-slint` (убрать заглушки и демо-статику)

- [ ] **P1.1** «Создать видеозвонок» (VCS):
  - **Контракт протокола:** `GET v1/meeting/auth/` (`VCSTokenResponse { token }`), `servers.vcs` из `v1/auth/session/`. Локальный WebRTC не нужен — ссылка открывается в системном браузере (`open::that`).
  - **Что сделать:** сохранить `vcs` endpoint в `SessionState`, добавить метод в `connect-core/src/api.rs` + `service.rs`, разблокировать кнопки в `nav_rail.slint` и меню `+` (`main_screen.slint`).
- [ ] **P1.2** Закрепление / открепление чатов в списке:
  - **Контракт оригинала:** XMPP `PinOnChat` (`pinning`/`pin_chat`), `PinOffChat` (`pinning`/`unpin_chat`), `PinResortChat` + поле `pinned_position` в ответах `v2/list/contacts/`.
  - **Что сделать:** добавить энкодеры/хендлеры в `xmpp.rs`, сохранение `pinned_position` в SQLite и сортировку списка; подключить пункт «Закрепить чат» в `main_screen.slint` (сейчас только закрывает меню).
- [ ] **P1.3** Фильтры списков «Контакты» и «Клиенты»:
  - **Текущая заглушка:** в `main_screen.slint` `apply-clicked` не подключён у `ContactsFilterModal` и `ClientsFilterModal`; в `list_modals.slint` кнопка «ПРИМЕНИТЬ» в `ClientsFilterModal` лишь закрывает окно.
  - **Что сделать:** подключить обе модалки к фильтрации и сортировке в `app-model`.
- [x] **P1.4** Реальная диагностика подключения (`CheckHostsDialog`) *(выполнено 2026-12-30: модуль `crates/connect-core/src/diagnostics.rs` с параллельными HTTPS `GET` (порт 443, 5 с/15 с) и TCP-пробами (не-443, 5 с) по реальным эндпоинтам сессии `updates`/`router`/`download`/`rest`/`xmpp`/`fs`/`media`/`rda`/`vcs` без `sentry` с дедупликацией `(host, port)` и pre-login fallback; экспорт отчёта `net_diagnostic_yyyy-MM-dd_HH-mm-ss.log` через `rfd::FileDialog` с очисткой секретов/учётных данных из URL; общий диалог доступен с экрана входа и из Настроек, закрывается по `Escape`)*.
- [x] **P1.5** Активные устройства и реальный QR-код входа *(выполнено 2026-12-30: `GET v1/auth/login/` с `null_as_default`, `DELETE v1/auth/login/` для одного или всех других устройств с диалогом подтверждения, XMPP `KillToken` для живого обновления/выхода, `GET v1/auth/login/token/` с форматом `connect::<token>`, рендер настоящего сканируемого QR через крейт `qrcode` и автообновление по `expired_at` + мок-маршруты в `--demo`)*.
- [ ] **P1.6** Расширенный статус (`ExtendedStatusDialog`):
  - **Текущая заглушка:** `apply-clicked` не подключён в `main_screen.slint`, в `status_menu.slint` захардкожены «На совещании» и «Обед».
  - **Контракт оригинала:** XMPP `AddAdvancedPresence` (`agent`/`add_advanced_presence`: `uid`, `presence`, `description`, `valid_at`) и `RemoveAdvancedPresence`.
  - **Что сделать:** добавить энкодеры/хендлеры в `xmpp.rs`, подключить применение статуса и таймер автоотключения.
- [x] **P1.7** Сохранение и применение локальных настроек (`settings_screen.slint` + `settings.rs`) *(выполнено 2026-12-30: атомарное сохранение `ui_settings.json` v1 со всеми параметрами; автозапуск Windows `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\ConnectR` с `--withOsStarted` и запуск свёрнутым в трей; автосмена статуса «Нет на месте» по `GetLastInputInfo` / блокировке экрана `OpenInputDesktop` с сохранением ручного `Away`/`Dnd`/`Offline`; живой переключатель файлового логирования с ротацией 10 МБ и хранением 15 сессий; выбор папки загрузок + автоскачивание файлов чатов/заявок по типам и лимиту размера с защитой `is_dangerous_extension` и потоковой записью `.part`)*.
- [ ] **P1.8** Мелкие незавершённые контролы и дефекты UI:
  - ~~**Баг (на Главной показывается 50 заявок вместо своих активных):**~~ *(исправлено 2026-12-28: добавлен `ConnectService::sync_my_tickets` на `GET v1/list/ticket/my/?sort=update&limit=2147483647`, Главная переведена на отдельный список `home-tickets` и оригинальные 3 фильтра «Все заявки» / «Мои заявки» / «Заявки в работе» без пересечения с общей очередью раздела «Заявки»)*;
  - ~~**Баг (раздел «Коллеги» — неверная подпись и утечка «Линий»/«Клиентов» в список):**~~ *(исправлено 2026-12-28: подсказка в `NavRail` переименована на «Коллеги», `ChatFilterTab` и `chat_matches_section_and_filter` строго изолируют раздел `4` до `P2P | Conference | BusinessContact`, вкладка «Коллеги» показывает только `P2P`, «Другие» — только `BusinessContact`, счётчики непрочитанных разделены по разделам `Линии` / `Клиенты` / `Заявки` / `Коллеги`, в `--demo` добавлены `business_contacts`)*;
  - кнопка `▸` в меню быстрых реакций `main_screen.slint` (сейчас без `TouchArea`) — выбор любой реакции из всех эмодзи;
  - кликабельные «Забыли пароль?» и ссылки оферты / обработки ПДн на `login_screen.slint`;
  - диалог списка всех закреплённых сообщений (`PinnedMessageDialogFragment`);
  - мелкие визуальные полировки (контраст глифов hover-панели действий на тёмном фоне, контраст ссылок на исходящих синих пузырях, сброс текста поиска при переходе в другой чат по упоминанию).
- [x] **P1.9** Брендинг, иконки и аудит системной интеграции Windows (убрать «Windows PowerShell» и пустые иконки) *(выполнено 2026-12-28: бренд «Коннект-Р», иконка AB-1 в `.ico`/`app-icon.png`/`app-icon-32.png`, `winresource` в `build.rs`, собственный `AppUserModelId` `ConnectR.Desktop`, трей, окно, экран входа, «О приложении», аудит `@image-url` = 0 пропусков)*:
  - **Toast-уведомления Windows (`platform.rs:97-98`):** убрать `Toast::POWERSHELL_APP_ID`; зарегистрировать собственный `AppUserModelId` (`HKCU\Software\Classes\AppUserModelId\...` с `DisplayName` и `IconUri`) + `SetCurrentProcessExplicitAppUserModelID`, чтобы уведомления приходили от имени и с иконкой нашего приложения, а не от «Windows PowerShell»;
  - **Ресурсы `.exe` (`crates/connect-r/build.rs`):** вшить многоразмерную иконку `.ico` (16/24/32/48/64/128/256 px) и `VERSIONINFO` (`ProductName`, `FileDescription`, `FileVersion`) через `winresource` — иконка в Проводнике, Диспетчере задач, Панели задач и Alt+Tab;
  - **Иконка окна и трея (`app.slint`, `platform.rs:28-89`):** заменить процедурный кружок `make_brand_icon()` и tooltip `"1С-Коннект (Slint)"` на фирменную иконку и выбранное название бренда;
  - **Сквозной аудит отсутствующих иконок и технических строк:** проверить все экраны, модалки, кнопки, системные диалоги, экран входа и «О программе» на отсутствие иконок, заглушки и технические хвосты (`(Slint)`, `(Rust)`, `Windows PowerShell`).

---

## P2 — Полноценный функционал мессенджера, заявок и линий поддержки

- [x] **P2.1** Заявки — Шаг 2 (выполнено 2026-12-28):
  - `PUT v1/ticket/` (`create_ticket` с `additional_fields` + сохранение в SQLite), `GET v1/ticket/clients/` (`fetch_ticket_clients` → `Vec<CounterpartShortResponse>` для поиска контрагентов-заказчиков) и `POST v2/search/provided/line/users/` (`search_ticket_initiators` — локальные клиенты линии + облачный поиск агента-инициатора для `CreateTicketRequest.initiator_id`, как в оригинальном `TicketsFragment.createInitiatorsList`);
  - подключена кнопка `+` в таблице заявок `tickets_screen.slint`, реализована 2-колоночная форма создания `ticket_create_modal.slint` с каскадами (`Линия*` → `Заказчик*`/`Исполнитель*`, `Услуга*` → `Вид работ*`), дефолтами (`1С-Коннект`, `Стандартный`, `Новая`, текущий пользователь) и переводом `TicketErrorDataResponse` на русский; рабочее действие «Создать заявку» из шапки клиентского чата (`chat_header.slint`) и контекстного меню сообщения (`main_popups.slint`) с предзаполнением линии, заказчика и описания; попутно исправлена перепутанная привязка `Услуга*`/`Вид работ*` в `ticket_detail_left.slint` и `ticket_detail_dialogs.slint`;
  - загрузка файлов в заявку (`POST {fs_url}app/api/v1/check/` + multipart `POST {fs_url}app/api/v1/upload/ticket/` с прогрессом) и удаление (`ServiceRequestFileDeleted` по XMPP с подтверждением), вкладка «Файлы» (`rfd::FileDialog`, прогресс-бар, «Удалить»);
  - точечная догрузка справочников `v1/ticket/data/{channel,kind,status,type,cancel/status}/` и прямая обработка XMPP-событий справочников (`service-request-status/*`, `service-kind/*`, `service-request-type/*`, `service-kind-in-support-line-kind/*`, `service-request-type-in-service-kind/*`), полная поддержка в `--demo` и тесты.
- [ ] **P2.2** Реальные данные боковых панелей (`SidePanel`):
  - **Текущая заглушка:** `populate_static_demo_panels` в `bridge.rs` зашивает статичные `side_members`, `side_files`, `side_common_groups`, `mentions`.
  - **Контракт оригинала:** `GET v1/chat/{p2p,conference,line}/files/` (файлы чата с пагинацией по месяцам), `GET v2/conference/` (участники, роли админов и реальные кандидаты для `@`-упоминаний), `GET v1/agent/`, `GET v1/counterpart/`.
  - **Что сделать:** добавить методы в `connect-core`, подключить реальные файлы (с рабочим скачиванием/открытием), участников группы, профиль/компанию и общие группы.
- [ ] **P2.3** Управление конференциями (группами):
  - **Текущая заглушка:** кнопка подтверждения в `main.rs` показывает `"Группа создана (демо-режим)"`, «Выйти из группы» в `main_screen.slint` только закрывает меню.
  - **Контракт оригинала:** REST `PUT v2/conference/`, `PATCH v2/conference/`, `POST v2/conference/join/`; XMPP `ConferenceCreate`, `ConferenceAddMembers`, `ConferenceRemoveMembers`, `ConferenceExit`, `ConferenceNewName`, `ConferencePermission`, `ConferenceAvatarChange`, `ConferenceClose`.
- [ ] **P2.4** Серверный поиск:
  - подключить `GET v2/chat/{p2p,conference,line}/search/` для `ChatSearchPanel` (сейчас ищет только по локально загруженному кэшу);
  - подключить глобальный поиск `POST v2/search/{contacts,received/lines,provided/line,provided/line/users}/`.
- [ ] **P2.5** Работа агента на линиях поддержки — Обращения (NSS) и Главная страница:
  - **Текущая заглушка:** карточка «Обращения» в `home_screen.slint` статична (`"Здесь вы будете видеть открытые обращения"`).
  - **Контракт оригинала:** XMPP `NssGet`, `NssInvite`, `NssAppointed`, `NssAppointedFree`, `NssClose`, `NssQuality`, `NssRemoved`, `NssTimelimit`, `NssRerouteTimelimit`, `Rerouting*`; REST `GET v1/line/provided/user/reroute/`, внутренние комментарии (`GET v1/chat/line/comments`, XMPP `Comment*`), черновики специалиста (`PUT v1/line/specialist/draft/`), подсказки (`v1/chat/line/hints/*`).
- [ ] **P2.6** Чат-доработки и прямая обработка оставшихся XMPP-событий:
  - отправка реального массива `mentions` в REST/XMPP (сейчас везде передаётся `[]`);
  - редактирование комментариев/подписей к файлам (`P2PFileCommentEdit`, `ConferenceFileCommentEdit`, `SupportLineFileCommentEdit`);
  - прямая обработка `upload/*`, `conference/file_*`, `replica/bot` в `xmpp.rs` вместо грубого `NeedsRefresh`;
  - управление деловыми контактами (`GET v2/business_contact/`, XMPP `BusinessContact{Add,Accept,Cancel,Remove,Hide,Update}`);
  - запись и отправка голосовых сообщений (`cpal` + кодирование + `POST app/api/v1/upload/audio/` с `duration` и `signal`).
- [ ] **P2.7** Профиль пользователя:
  - редактирование профиля (`PATCH v1/profile/`);
  - проверка и смена пароля (`POST v1/profile/password/check/`, `PATCH v1/profile/password/`);
  - привязка и отвязка Портала 1С (`PUT`/`DELETE v1/profile/external-account/portal-1c/`).

---

## P3 — Безопасность, корпоративный вход, локализация и ОС

- [x] **P3.1** Безопасное хранение секретов сессии через системное хранилище ключей ОС *(выполнено 2026-12-30: абстракция `SecretStore` в `crates/connect-core/src/secrets.rs` на базе `keyring` v3 — Windows Credential Manager / macOS Keychain / Linux Secret Service; `password_md5` больше никогда не сохраняется на диске; `token` и `xmpp_password` хранятся в одной JSON-записи сервиса `"connect-r"`, колонки секретов в SQLite пишутся пустыми с прозрачной миграцией и затиранием старых БД при `load_saved_session`; `MemorySecretStore` для `--demo`, `--smoke-check`, `remember_me = false` и тестов)*.
- [ ] **P3.2** Настройки прокси (автоматически / ручной HTTP/SOCKS + учётные данные) в `AuthSettingsDialog` и `SettingsScreen`, проброс в `reqwest` и `tokio-tungstenite`.
- [ ] **P3.3** Корпоративная авторизация: `GET v1/auth/types/`, OIDC (`POST v1/auth/login/oidc/`), SPNEGO/Kerberos.
- [ ] **P3.4** Прочие платформенные функции:
  - глобальные хоткеи;
  - локализация интерфейса RU/EN (сейчас переключатель на `login_screen.slint` не меняет строки);
  - редкие экраны авторизации (`AnotherSession`, `SessionEnd`, `SessionLimit`, `OldVersion`).
- [ ] **P3.5** Система обновлений (GitHub Releases):
  - проверка новой версии по `GET https://api.github.com/repos/serge-create/connect-r/releases/latest` (сравнение SemVer `tag_name` с `CARGO_PKG_VERSION`, периодическая автопроверка с лимитом частоты и ручная кнопка в «О приложении» `settings_screen.slint`);
  - уведомление о доступном обновлении (ссылка на Release Notes / список изменений из ответа API и опция «Пропустить версию»);
  - безопасная загрузка установщика `connect-r-<ver>-win64-setup.exe` во временный каталог (`.part` + проверка `SHA-256` из `digest` в ответе GitHub API; в перспективе — проверка Authenticode или Ed25519-подписи), запуск установщика поверх текущей версии (`AppId` и `CloseApplications=yes` в `packaging/connect-r.iss` уже настроены) и корректное завершение текущего процесса;
  - обработка ошибок сети/rate-limit GitHub API, поддержка `--demo` (мок-ответ) и юнит-тесты парсинга SemVer / проверки хэша.

---

## P4 — Тяжёлые подсистемы (отдельные этапы)

- [ ] **P4.1** Удалённый доступ (RDA) и «Доступ по коду»:
  - **Протокол:** XMPP-сигналинг (`RdaGetQuery`, `RdaGetAnswer`, `RdaStartP2P`, 2FA TOTP, пароли), REST (`v1/rda/availability/`, `v1/rda/statistic/`, `POST v1/anonymous/` для доступа по коду) и бинарный протокол удалённого рабочего стола.
  - **Подход:** реализовать сигналинг и protobuf-обвязку (`prost`) на Rust, интегрировать открытый или совместимый транспорт удалённого рабочего стола; разблокировать `RemoteScreen`, настройки RDA и вкладку «Доступ по коду» на `login_screen.slint`.
- [ ] **P4.2** Голосовые звонки и аудиоконференции (VoIP):
  - **Протокол:** XMPP-сигналинг (`Voice*`, `Call*`), SIP (заголовки `X-Call-*`) и WebRTC (ICE/DTLS/SRTP/Opus, AEC/NS/AGC).
  - **Подход:** отдельный проект на связке SIP-клиента + `str0m`/`webrtc-rs` + `cpal` + AEC; включает выбор аудиоустройств в «Голосовой связи» и UI входящего/активного звонка.

---

## Известные ограничения Slint 1.19.1 (не баги, обходы зафиксированы)

- **Выделение текста мышью сразу через несколько пузырей (`T3`):** невозможно архитектурно (`StyledTextItem` сбрасывает выделение при `FocusOut`). Обход — режим выбора сообщений с круглыми галочками и «Копировать как текст».
- **Фоновая подсветка фрагмента в `StyledText` (`T5`, `T9`):** нет стиля `background-color` для отдельного слова. Обход — подсветка цветом текста для `@упоминаний` и совпадений поиска.
- **Нативная проверка орфографии внутри `TextInput`:** Slint не даёт API подчёркивания подстрок в редактируемом поле (переключатель в настройках нельзя реализовать «1-в-1» без внешнего виджета).
- **Карточка заявки (`#21`):** открывается модальным оверлеем внутри главного окна вместо отдельного OS-окна (во избежание блокировок winit multi-window).
