# Протокол и API-контракты 1С-Коннект Desktop (5.5.6)

Документ описывает сетевой протокол и API-контракты, реализуемые клиентом «Коннект-Р» для совместимости с серверами 1С-Коннект Desktop (версия протокола 5.5.6.2489).

---

## 1. Базовые URL и идентификация клиента

- **Router URL по умолчанию:** `https://router.1c-connect.com/`
- **Версия клиента:** `5.5.6.2489` (`appVersionName = "5.5.6"`, `appVersionCode = 2489`)
- **Тип приложения (`app_type`):** `1` (`AppType.WINDOWS`)
- **Режим (`mode`):** `"Work"`
- **Обязательные заголовки (при наличии токена):**
  - `Authorization: Bearer <token>`
  - `User-Agent: Connect V (WINDOWS amd64) 5.5.6.2489 Windows`
  - `X-App-Version: 5.5.6.2489`
  - `Content-Type: application/json`

---

## 2. Схема авторизации

### Шаг 1. Определение REST-сервера по логину (Router API)

- **Метод и путь:** `POST {router_url}v1/connect/`
- **Тело запроса (`ConnectRequest`):**
  ```json
  {
    "login": "user@example.com",
    "mode": "Work",
    "version": "5.5.6.2489"
  }
  ```
- **Ответ `200 OK` (`ConnectResponse`):**
  ```json
  {
    "rda": "https://...",
    "rest": "https://api-node.1c-connect.com/"
  }
  ```
- **Ошибки:**
  - `404 Not Found` — логин не найден (`WRONG_LOGIN`).

### Шаг 2. Вход по логину и MD5-хэшу пароля

- **Метод и путь:** `POST {rest_url}v1/auth/login/`
- **Важно:** пароль передаётся как **MD5-хэш в нижнем регистре (hex)** (`CommonUtilsKt.md5(password)`).
- **Тело запроса (`LoginRequest`):**
  ```json
  {
    "login": "user@example.com",
    "password": "<md5_hex_lowercase>",
    "app_type": 1,
    "device_name": "RustConnect Desktop 5.5.6.2489"
  }
  ```
- **Ответ `200 OK` (`LoginResponse`):**
  ```json
  {
    "agent_id": "uuid",
    "created_at": "2026-01-01T00:00:00Z",
    "deleted_at": null,
    "token": "<bearer_token>"
  }
  ```
- **Ошибки (`AuthRepository.login` + `parseRetryAfterSeconds`):**
  - `403 Forbidden` — неверный логин или пароль (`WRONG_PASSWORD`).
  - `405 Method Not Allowed` — превышен лимит активных сессий (`SESSION_LIMIT`).
  - `429 Too Many Requests` — временная блокировка после серии неудачных попыток (`TOO_MANY_ATTEMPTS`). Тело ответа (`AuthLimitTimeoutResponse`): `{"limit_timeout": <секунды>}`; учитывается только положительное число, иначе используется запасное значение `60` секунд.
  - Остальные коды (включая `401`) трактуются как общая ошибка входа (`ANOTHER`); `401` не означает «неверный пароль».

### Шаг 3. Получение параметров сессии и серверов

- **Метод и путь:** `POST {rest_url}v1/auth/session/`
- **Заголовки:** `Authorization: Bearer <token>`
- **Тело запроса (`AuthSessionRequest`):**
  ```json
  {
    "app_type": 1,
    "app_version": "5.5.6.2489",
    "device_name": "RustConnect Desktop",
    "use_proxy": false,
    "cpu_model": "x86_64",
    "ram_size": 8589934592,
    "audio_available": true,
    "video_available": false,
    "local_time": "2026-12-21T19:00:00.000000+05:00"
  }
  ```
- **Ответ `200 OK` (`AuthSessionResponse`):**
  - `session_id` — ID сессии
  - `time_gmt` — серверное время GMT
  - `white_ip` — внешний IP клиента
  - `user.agent` — профиль текущего пользователя (`id`, `login`, `name`, `surname`, `patronymic`, `email`, `avatar_small_url`, `xmpp_domain` и др.)
  - `servers` — списки эндпоинтов: `fs`, `log`, `noip`, `tunnel`, `media`, `xmpp` (`endpoints` + `password`), `vcs`, `rda`

### Шаг 4. Выход из аккаунта

- **Метод и путь:** `POST {rest_url}v1/auth/logout/`
- **Заголовки:** `Authorization: Bearer <token>`

### Обработка истёкшего токена

- При получении `401 Unauthorized` клиент сбрасывает текущий токен и при наличии сохранённых учётных данных (или по запросу пользователя) выполняет повторную авторизацию.
- Ошибки `5xx` ретраятся до 3 раз; `4xx` (`400..499`, включая `401`, `403`, `413`, `426`) не ретраятся. При `401` на синхронизации Rust-клиент один раз выполняет `resolve_route` + `POST v1/auth/login/` с сохранённым `password_md5`; если повторный вход отклонён (`403`/`405`/`429`) или учётные данные не сохранены, сохранённая сессия удаляется, а UI возвращается на экран входа с понятной ошибкой (вместо бесконечного polling с мёртвым токеном).

---

## 3. Список чатов и контактов

### 3.1. Коллеги, деловые контакты и конференции

- **Метод и путь:** `GET {rest_url}v2/list/contacts/`
- **Ответ `200 OK` (`ContactsListsResponseV2`):**
  ```json
  {
    "colleagues": [
      {
        "agent": { "id": "...", "name": "...", "surname": "...", "patronymic": "...", "login": "...", "avatar_small_url": "..." },
        "last_message": { "id": "...", "author_id": "...", "message": "...", "time": "...", "read_time": null, "state": "...", "type": 1 },
        "last_read_message_id": "...",
        "unread_count": 2,
        "pinned_position": null
      }
    ],
    "business_contacts": [ /* аналогично colleagues + my_state, their_state, hide_info */ ],
    "conferences": [
      {
        "id": "...",
        "name": "Общий чат",
        "avatar_small_url": "...",
        "members": [
          { "agent_id": "...", "join_time": "...", "leave_time": null, "permission_level": 1 }
        ],
        "last_message": { ... },
        "last_read_message_id": "...",
        "unread_count": 0,
        "pinned_position": null
      }
    ]
  }
  ```

### 3.2. Линии поддержки

- **Метод и путь:** `GET {rest_url}v2/list/lines/?period=30`
- **Ответ `200 OK` (`SupportLinesListResponseV2`):**
  - `received[]` — получаемые линии (`line.id`, `line.name`, `line.avatar_small_url`, `last_message`, `unread_count`, `pinned_position`)
  - `provided[]` — оказываемые линии (`line.id`, `line.name`, `users[]` с `ClientUserResponseV2`)

---

## 4. История сообщений

Все методы возвращают JSON-массив `MessageResponseV2[]`.

- **P2P-чат (коллега / деловой контакт):**
  `GET {rest_url}v2/chat/p2p/?id=<recipient_id>&date_start=<iso>&dir=<prev|next|around>&limit=<n>`
- **Конференция:**
  `GET {rest_url}v2/chat/conference/?id=<conference_id>&date_start=<iso>&dir=<prev|next|around>&limit=<n>`
- **Линия поддержки:**
  `GET {rest_url}v2/chat/line/?user_id=<user_id>&line_id=<line_id>&date_start=<iso>&dir=<prev|next|around>&limit=<n>`

Параметр `dir` (`QueryDirection`):
- `prev` — загрузить сообщения старее `date_start` (или последние сообщения, если `date_start` не задан).
- `next` — загрузить сообщения новее `date_start` (используется для догрузки новых сообщений).
- `around` — вокруг указанной даты.

Основные поля `MessageResponseV2`:
- `id` (string, UUID)
- `author_id` (string, UUID)
- `message` (string, текст)
- `time` (string, ISO-8601)
- `read_time` (nullable string, ISO-8601)
- `update_time` (nullable string)
- `state` (string)
- `type` (int): `1` (`TEXT`), `2` (`NOTIFICATION`), `3` (`REPORT`), `4` (`BOT`), `16` (`CONVERSATION_RECORD`), `70` (`FILE`)
- `file_info` (nullable object, вложения: `id`, `file_id`, `url`, `name`, `size`, `hash`, `preview_link`, `preview_sizes`, `audio_message`)
- `linked_message` (nullable object: `action` = `"reply"`/`"forward"`, `chat_type`, `chat_id`, `message`)
- `pinned` (nullable object: `at`, `by`, `for`)
- `reactions` (nullable map `agent_id -> { at, value }`, где `value` — Unicode-эмодзи)

### Закреплённые сообщения

- **P2P:** `GET {rest_url}v2/chat/p2p/pinned/?id=<peer_id>&dir=<prev|next>&limit=<n>`
- **Конференция:** `GET {rest_url}v2/chat/conference/pinned/?id=<conference_id>&dir=<prev|next>&limit=<n>`
- **Линия поддержки:** `GET {rest_url}v2/chat/line/pinned/?user_id=<user_id>&line_id=<line_id>&dir=<prev|next>&limit=<n>`

---

## 5. Отправка текстовых сообщений и отметка о прочтении

### Отправка текста

- **P2P:** `PUT {rest_url}v1/chat/p2p/send/text/`
  ```json
  {
    "id": "<recipient_id>",
    "message_id": "<client_uuid>",
    "text": "Привет!",
    "reply": { "to": "<msg_id>", "coord": "" },
    "forward": { "from_type": "p2p|group|line", "from_id": "<chat_id>", "message_id": "<msg_id>" }
  }
  ```
  (поля `reply` и `forward` опциональны и взаимоисключающие)
- **Конференция:** `PUT {rest_url}v1/chat/conference/send/text/`
  ```json
  { "id": "<conference_id>", "message_id": "<client_uuid>", "text": "Привет!" }
  ```
- **Линия поддержки:** `PUT {rest_url}v1/chat/line/send/text/`
  ```json
  { "line_id": "<line_id>", "user_id": "<user_id>", "message_id": "<client_uuid>", "text": "Привет!", "reply": ..., "forward": ... }
  ```

### Отметка о прочтении

- **P2P:** `PATCH {rest_url}v1/chat/p2p/read/` -> `{"id": "<recipient_id>", "message_id": "<msg_id>"}`
- **Конференция:** `PATCH {rest_url}v1/chat/conference/read/` -> `{"id": "<conference_id>", "message_id": "<msg_id>"}`
- **Линия поддержки:** `PATCH {rest_url}v1/chat/line/read/` -> `{"line_id": "<line_id>", "user_id": "<user_id>", "message_id": "<msg_id>"}`

---

## 6. Доставка событий в реальном времени (XMPP over WebSocket, RFC 7395)

Реализовано в `connect-core/src/xmpp.rs` и интегрировано в `ConnectService` и `connect-app` (REST polling сохранён как fallback).

### 6.1. Подключение и URL

- Параметры приходят из `POST {rest_url}v1/auth/session/`:
  - `servers.xmpp.endpoints[]` (`host`, `port`, `url`, `protocol`, `secure`);
  - `servers.xmpp.password`;
  - `user.agent.xmpp_domain`, `user.agent.agent_type`, `user.agent.counterpart.id`, `user.agent.counterpart_owner.id`;
  - `session_id`.
- `xmpp_ws_url(servers)` выбирает первый endpoint с непустым `host` и не-`TCP` протоколом:
  - `WS` -> `wss`/`ws`;
  - `HTTP` -> `https`/`http`;
  - `TCP` пропускается;
  - `port` в URL не добавляется (как в оригинале `XmppService.connectAndLogin`).
- WebSocket-заголовок: `Sec-WebSocket-Protocol: xmpp`.
- JID: `<agent_id>@<xmpp_domain>`, ресурс: `desktop-<session_id>`.

### 6.2. Framing (RFC 7395), SASL DIGEST-MD5, Bind и AuthInfo

1. После открытия WebSocket клиент отправляет `<open xmlns="urn:ietf:params:xml:ns:xmpp-framing" to="<xmpp_domain>" version="1.0"/>`.
2. Парсер `parse_stanza_frame` оборачивает кадр в `<__frame xmlns:stream="http://etherx.jabber.org/streams">...</__frame>`, благодаря чему корректно разбираются несколько top-level элементов в одном кадре и незакрытый `<stream:stream>`. Бинарные кадры игнорируются.
3. При получении `<stream:features>` с `DIGEST-MD5` клиент отправляет `<auth xmlns="urn:ietf:params:xml:ns:xmpp-sasl" mechanism="DIGEST-MD5"/>`.
4. На `<challenge>` (base64) вычисляется ответ по RFC 2831 (`digest-uri="xmpp/<domain>"`, `nc=00000001`, `qop=auth`); на повторный `<challenge>` с `rspauth` отправляется пустой `<response xmlns="urn:ietf:params:xml:ns:xmpp-sasl"/>`.
5. На `<success/>` клиент немедленно отправляет второе `<open .../>`.
6. После повторных `<stream:features>` выполняются `bind` (`desktop-<session_id>`) и при наличии feature — `session` IQ.
7. Отправляется `AuthInfo` (`<message>` самому себе на полный JID с `<buhphone xmlns="jabber:client" type="info" subtype="auth">`, поля `session_id`, `agent_id`, `agent_type`, `partner_id`, `organization_id`, `agent_version`, `app_type=1`).
8. Ожидается ответ `<buhphone type="session" subtype="ok|old|limit">`. При `limit` XMPP останавливается и отправляется `SessionClosed::SessionLimit`.
9. После успешного `AuthInfo` отправляется `<presence type="available" id="...">` с `<x xmlns="jabber:client" value="1" .../>`.

### 6.3. Ping, ошибки и реконнект

- XEP-0199 ping каждые 45 с (`<iq type="get" id="ping-..." to="<domain>"><ping xmlns="urn:xmpp:ping"/></iq>`), таймаут 60 с. На входящий `<iq type="get"><ping/></iq>` клиент отвечает `<iq type="result"/>`.
- `<stream:error><conflict/>...</stream:error>`: `"User removed"` -> `UserRemoved`, `"Flood detected"` -> `FloodDetected`, иначе `ConnectionConflict` (авто-реконнект прекращается).
- `<failure>` SASL -> `AuthFailed` (остановка без бесконечного ретрая).
- `p2pchat/need_logout`, `kill/need_logout`, `kill/session`, `kill/token` -> `NeedLogout` (остановка и возврат на экран входа).
- При обычном разрыве выполняется реконнект с backoff `1, 2, 5, 10, 30` с. При `logout` и переавторизации старая задача останавливается (`watch` + `abort`).

### 6.4. Входящие и исходящие станзы, статусы присутствия и fallback

- `replica/p2pchat` -> сохранение в SQLite (`messages`, `chats`, `unread_count`) + `RealtimeEvent::Message`.
- `replica/p2pchatecho` -> обновление статуса + `RealtimeEvent::MessageEcho` и завершение ожидания подтверждения исходящей P2P-отправки.
- `p2pchat/replica_edit` / `p2pchat/replica_remove` -> обновление (`is_edited = 1`) / удаление в SQLite + `MessageUpdated`/`MessageRemoved`.
- `read/p2pchat` -> обновление `read_time`/`state`/`unread_count` + `ReadReceipt`.
- `replica/conference`, `conference/replica_edit`, `conference/replica_remove`, `conference/read` -> прямая обработка и обновление `conf:<conference_id>` в SQLite без `NeedsRefresh`.
- `replica/userchat`, `service/replica_edit`, `service/replica_remove`, `read/service` -> прямая обработка и обновление `line_rec:<service_id>:<user_id>` / `line_prov:<service_id>:<user_id>` в SQLite без `NeedsRefresh`.
- `pinning/pin_message`, `pinning/unpin_message` -> закрепление/открепление в SQLite (`00000000-0000-0000-0000-000000000000` снимает все) + `PinChanged`.
- `reaction/add`, `reaction/remove` -> добавление/удаление Unicode-реакций в SQLite + `ReactionChanged`.
- `replica/typing` -> индикатор набора в активном чате.
- **Исходящая отправка P2P:** при активном XMPP сообщение отправляется через `replica/p2pchat` (с опциональными `reply_to` / `forward_*`, тег получателя `<recepient_id>`) с ожиданием `p2pchatecho` по `<uid>` (таймаут 5 с); при отсутствии XMPP или таймауте выполняется автоматический fallback на `PUT v1/chat/p2p/send/text/`.
- **Редактирование/удаление/закрепление/реакции (только XMPP):**
  - `edit`/`remove` (`p2pchat`/`conference`/`service`): `timestamp` в **секундах** (`<message type="error">` означает истечение окна редактирования/удаления).
  - `pinning`/`reaction`: `timestamp` в **миллисекундах**, поле `<type>` в lowercase (`p2p`, `group`, `line`).
- **Онлайн-статусы (`XmppStatus`):** `0`=`OFFLINE`, `1`=`ONLINE`, `2`=`CALL`, `3`=`DND`, `4`=`AWAY`, `5`=`REROUTE`, `6`=`BUSY`, `-1`=`CONNECTING`, `-2`=`CLOUD`. Учитывается несколько XMPP-ресурсов на одного агента с приоритетом `CALL > ONLINE > DND > BUSY > AWAY > REROUTE > CLOUD > OFFLINE`.
- **Polling fallback:** при активном XMPP — список 60 с / активный чат 20 с; без XMPP — список 15 с / активный чат 5 с.

---

## 7. Файлы и вложения (FSApi)

Контракты восстановлены из `ApiService.FSApi`, `ConnectApiService.downloadFileByFileId/downloadFileByUrl`, `DownloadFileWork`, `UploadFileWork`, `UploadBinaryWork`, `UploadImageWork`, `UploadRequestBuilder`, `CheckFileUploadedRequest`, `BaseRequest`, `DownloadFileRequestData`, `AuthInteractor.initApiClientsFromDatabase` и `EndpointEntity.getScheme`.

### 7.1. Базовый URL файлового сервера

- Источник: `POST {rest_url}v1/auth/session/` -> `servers.fs[]` (`EndpointEntity`: `host`, `url`, `protocol`, `secure`, `port`).
- Берётся **первый** элемент `servers.fs` с непустым `host` (наивысший приоритет).
- Схема: `protocol` `HTTP` -> `secure ? "https" : "http"`; `WS` -> `secure ? "wss" : "ws"`; `TCP` не используется (пропускается).
- Итоговый base: `"{scheme}://{host}{url}"`, в Rust-клиенте добавляется завершающий `/`. Поле `port` оригинал в этом URL не подставляет.
- Если список пуст или содержит только `TCP`, FS-операции недоступны (`ConnectError::FilesUnavailable`), остальной клиент продолжает работать.

### 7.2. Заголовки

Все запросы к FS используют `Authorization: Bearer <token>`, `User-Agent: Connect V (WINDOWS amd64) 5.5.6.2489 Windows` и `X-App-Version: 5.5.6.2489`:
- upload-клиент оригинала добавляет токен через `UploadInterceptor`;
- download-клиент (включая `GET` по прямому URL) — через `ApiInterceptor`.

### 7.3. Проверка наличия файла на сервере (check)

- **Метод и путь:** `POST {fs_base}app/api/v1/check/`
- **Content-Type:** `application/json`
- **Тело (`CheckFileUploadedRequest`):**
  ```json
  {
    "id": "<message_uuid>",
    "name": "report.pdf",
    "hash": "<md5_hex_lowercase>",
    "file_type": "binary",
    "type": "colleague",
    "to": "<recipient_id>",
    "line_id": "<line_id, только для line>",
    "comment": "<необязательно>",
    "duration": null,
    "signal": null,
    "mentions": []
  }
  ```
  - `file_type`: `image` | `binary` | `audio` (в Rust MVP: `image` для png/jpg/jpeg/gif/webp/bmp/ico/tif/tiff, иначе `binary`; аудио пока не выделяется).
  - `type`: `colleague` | `conference` | `line` (`ContactType.toString()` в нижнем регистре).
  - `line_id` (поле `supportLineID`) включается только для линий поддержки; `null`-поля Gson опускает.
  - `mentions` — JSON-массив упоминаний (в MVP всегда `[]`).
- **Ответ:**
  - `200 OK` + JSON `UploadResponse` — файл уже есть, multipart-загрузка не нужна; используются полученные `file`/`url`/`size`.
  - `404 Not Found` (или пустое тело) — файла нет, выполняется загрузка.
  - `401 Unauthorized` — токен истёк.

### 7.4. Загрузка файла (multipart)

- **Метод и путь:** `POST {fs_base}app/api/v1/upload/{file_type}/`, где `{file_type}` = `binary` | `image` | `audio`.
- **Content-Type:** `multipart/form-data` (строится `UploadRequestBuilder.build` + `UploadFileWork`):
  - `id` — UUID сообщения;
  - `to` — ID получателя: `agent_id` для `colleague`, ID конференции для `conference`, `ownerUserID` для `line`;
  - `md5` — MD5-хэш файла в hex (нижний регистр);
  - `name` — имя файла;
  - `type` — `colleague` | `conference` | `line`;
  - `auto_done` — строка `"false"`;
  - `mentions` — JSON-массив, в MVP `"[]"`;
  - `line_id` — только для `line` (если не пуст);
  - `comment` — только если комментарий не пуст;
  - часть `data` — содержимое файла с `filename=<имя файла>`.
- **Ответ `200 OK` (`UploadResponse`):**
  ```json
  {
    "id": "<file_transfer_id>",
    "url": "https://<fs_host>/.../file",
    "size": 12345,
    "file": "<file_id>"
  }
  ```
  - `UploadImageResponse` дополнительно содержит `preview_hash`, `preview_url`, `preview_hi_url`, `preview_hi_sizes` (MVP их не использует).
  - `413 Payload Too Large` — файл слишком большой (`ConnectError::FileTooLarge`).
  - `401` — токен истёк (клиент переавторизуется и повторяет).
- `id` сообщения генерируется клиентом (UUID) и используется как ключ кэша; отдельный вызов создания сообщения после `/upload/*` не требуется.

### 7.5. Скачивание вложения

Приоритет в Rust-клиенте: **сначала по `file_id` (`POST files.php`)**, при ошибке или отсутствии `fs_url` — fallback по прямому `file_url` (`GET`). Заголовок `Authorization: Bearer <token>` прикрепляется только если origin (`scheme`, `host`, `port`) целевого URL совпадает с `fs_url` или `rest_url`.

- **По ID файла (`SourceType.FILE_ID`, приоритет):**
  `POST {fs_base}files.php`
  - **Content-Type:** `application/x-www-form-urlencoded`
  - **Поле формы:** `request` = JSON-конверт `BaseRequest<DownloadFileRequestData>` (Gson):
    ```
    request={"Type":"DownloadFile","Data":{"File":"<file_id>"}}
    ```
    (`BaseRequest`: `@SerializedName("Type")`, `@SerializedName("Data")`; `DownloadFileRequestData` — поле `File` без переименования, поэтому с большой буквы).
  - **Ответ `200 OK`:** сырые байты файла.
- **По прямому URL (`SourceType.URL`, fallback):**
  `GET <file_url>` (абсолютный `http(s)` URL; относительный разрешается относительно `fs_base`). Bearer-токен отправляется только для того же origin, что `fs_url` или `rest_url`. Тело ответа — сырые байты файла.
- `401` — токен истёк; `413` при загрузке — слишком большой файл.

### 7.6. Кэш вложений в SQLite

- В таблице `messages` хранятся колонки `file_id`, `file_name`, `file_url`, `file_size`, `local_path`, а также `is_edited`, `is_pinned`, `reply_to_id`, `reply_preview`, `forward_from`, `reactions_json`, `preview_url`, `audio_duration` (миграции `ensure_column` для существующих БД).
- В таблице `chats` добавлена колонка `xmpp_domain` (миграция `ensure_column`).
- При отправке вложения (`send_file_with_progress`) используется `msg_type = 70` (`ChatMessageType.FILE`); при отображении поддерживается обратная совместимость (`70 || 2 || file_name.is_some()`).
- Прогресс upload/download работает через потоковый `Body::wrap_stream` (чанки 64 KiB) и `resp.chunk().await` с `ProgressCallback`.
- `local_path` заполняется при отправке (исходный путь выбранного файла) и после скачивания (путь сохранённого файла); скачанные файлы сохраняются в `%LOCALAPPDATA%\ConnectR\media\attachments\<chat>\<message>\<имя_файла>` (или в выбранную в настройках папку загрузок).
- Кэш аватаров (`avatar_small_url`) и превью изображений (`preview_url`/`preview_link`) хранится в `%LOCALAPPDATA%\ConnectR\media\{avatars,previews}` (переопределяется `CONNECT_MEDIA_DIR`).
- В UI сообщение с вложением показывает имя, размер, прогресс-бар, inline-превью изображений (с открытием lightbox по клику), аудиоплеер (`rodio` с fallback на `open::that`) и кнопки «Скачать» / «Открыть» / «Папка».

---

## 8. Тикеты (Service Desk)

Контракты REST и XMPP для очереди заявок, карточки заявки, истории, комментариев, подписок и вложений:

### 8.1. Доступ и `owner_id`
- Флаг доступа к Service Desk приходит в `v1/auth/session/` как `user.access_to_service_desk` (`bool`).
- `owner_id` для справочников своей компании равен `user.agent.counterpart.id` (`SessionState.organization_id`); для уже существующего тикета используется `ticket.owner_id`.

### 8.2. REST-эндпоинты
Все запросы используют `Authorization: Bearer <token>`:
- **Справочники:**
  - `GET v1/ticket/data/?owner_id=<id>` → `{ channels, kinds, statuses, types, unread_tickets }`
  - `GET v1/ticket/data/channel/?id=<id>`
  - `GET v1/ticket/data/kind/?id=<id>`
  - `GET v1/ticket/data/status/?id=<id>&owner_id=<owner_id>`
  - `GET v1/ticket/data/type/?id=<id>`
  - `GET v1/ticket/data/cancel/status/?owner_id=<owner_id>`
- **Списки:**
  - `GET v1/list/ticket/?status_ids=...&line_id=...&user_id=...&kind_id=...&type_id=...&executor_id=...&counterpart_initiator_id=...&date_start=...&date_end=...&priority=...&limit=...&sort=<creation|update>&exclude=...&is_subscribed=...&q=...&subscription_type=...`
  - `GET v1/list/ticket/my/?iam=<opt>&sort=<creation|update>&limit=<opt>` — используется на Главной: клиент вызывает этот эндпоинт без параметра `iam`, с `sort = "update"`, `limit = 2147483647` (`Integer.MAX_VALUE`), после чего применяет клиентскую фильтрацию:
    - в список Главной попадают заявки, у которых статус не `FINISHED` и не `CANCELLED`, **либо** есть непрочитанные/важные события по подписке (`subscription_type == "full"` → `unread_count > 0 || has_important_events`; `messages`/`none`/`null` → `has_important_events`);
    - классификация по фильтру `TicketType`: если `executor.id == current_user_id` → `OPEN` («Заявки в работе»), иначе → `MY` («Мои заявки»); «Все заявки» (`ALL`) показывает обе категории.
  - `GET v1/list/ticket/line/?line_id=...&date_start=...&date_end=...&limit=...&exclude=...&q=...`
- **Карточка и изменение:**
  - `GET v1/ticket/?id=<ticket_id>` → `TicketFullResponse` (включая `fields`, `history`, `files`, `author`, `result`, `transaction_id`).
  - `PUT v1/ticket/` (`CreateTicketRequest` с `additional_fields`) → `{ id, number, transaction_id }`.
  - `PATCH v1/ticket/` (`EditTicketRequest`: обязательны `id` и актуальный `transaction_id`, остальные поля — частичный патч) → `{ id, transaction_id }`.
  - `GET v1/ticket/executors/?line_id=<opt>` → `Vec<AgentShortResponse>`.
  - `GET v1/ticket/clients/?q=<query>&line_id=<opt>` → `Vec<CounterpartShortResponse>` (поиск контрагентов-заказчиков для фильтра `counterpart_initiator_id`).
  - `POST v2/search/provided/line/users/` (`ClientUsersSearchRequest { q, exclude, after, line_id, limit }`) → `ClientUsersSearchResponseV2` — используется в `TicketsFragment.createInitiatorsList` вместе с локальными клиентами линии для выбора агента-заказчика `CreateTicketRequest.initiator_id` (UUID агента, не контрагента).
- **Файлы тикетов (`FSApi`):**
  - `POST {fs_url}app/api/v1/check/` (`file_type="binary"`, `type="line"`, `request_id=<ticket_id>`)
  - `POST {fs_url}app/api/v1/upload/ticket/` (multipart: `id`, `md5`, `name`, `request_id`, `data`) → `UploadTicketFileResponse`
  - `GET {fs_url}app/api/v1/download/ticket/{fileId}` (потоковое скачивание)

### 8.3. Перечисления и переходы статусов
- `TicketPriority`: `LOW`, `STANDARD`, `HIGH`, `UNKNOWN`.
- `TicketStatusEntity.Type`: `NEW`, `WORK`, `SUSPENDED`, `VALIDATION`, `CONFIRMED`, `REJECTED`, `FINISHED`, `CANCELLED`, `UNKNOWN`.
- Разрешённые следующие статусы: `status.next_statuses` (для специалиста) и `status.next_statuses_for_receiver` (для инициатора/клиента).
- `TicketHistoryItemType`: `CHANNEL`, `SERVICE_KIND`, `SERVICE_REQUEST_TYPE`, `EXECUTOR`, `STAGE`, `DURATION`, `PRIORITY`, `TEXT`, `FILE`, `MESSAGE` (комментарии переписки).
- `TicketHistoryTextField` (для `TEXT`): `DESCRIPTION`, `RESULT`, `SUMMARY`, `DEADLINE`, `FIELD1`..`FIELD5`.
- `TicketSubscriptionType`: `full`, `messages`, `none`.

### 8.4. XMPP-станзы тикетов
Все исходящие станзы по тикетам отправляются на **собственный bare JID** (`to="<self_agent_id>@<xmpp_domain>" type="chat"`):
- `("replica", "ticket")` — отправка/приём комментария (`uid`, `author_id`, `ticket_id`, `<body>`).
- `("service-request", "replica_edit")` — редактирование комментария (`uid`, `author_id`, `ticket_id`, `<body>`).
- `("service-request", "replica_remove")` — удаление комментария (`uid`, `author_id`, `ticket_id`).
- `("read", "service-request")` — отметка прочтения (`receiver_id`, `ticket_id`, `at` в `yyyy-MM-dd'T'HH:mm:ss.SSSSSSZZ`).
- `("shadowing", "service-request")` — подписка/наблюдение (`author_id`, `ticket_id`, `is_enabled`, `subscription_type`).
- `("service-request", "add")` / `("service-request", "update")` — входящие события создания/обновления тикета (`service_request_id`, `transaction_id`, `number`, `status_id`, `executor_id`, `field1..field5`, и др.).
- `("service-request-file", "add")` / `"deleted"` / `"expire"` — события файлов тикета (`uid`, `service_request_id`, `transaction_id`, `file_name`, `filesize`, `file_url`; исходящее удаление `ServiceRequestFileDeleted` отправляет `uid`, `service_request_id`, `author_id`, `transaction_id`).
- `("service-request-status", ...)` / `("service-kind", ...)` / `("service-request-type", ...)` и связки `("service-kind-in-support-line-kind", ...)` / `("service-request-type-in-service-kind", ...)` — обновления справочников заявок (повторяющиеся элементы `<next_statuses>` собираются в список).
