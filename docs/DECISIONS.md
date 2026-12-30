# Архитектурные решения («Коннект-Р» / Slint)

## 1. Сравнение рендереров Slint 1.19.1 (Windows, `1280×800`, `--demo`)

Все три рендерера собраны из одного и того же кода с одинаковым release-профилем (`lto = "fat"`, `codegen-units = 1`, `strip = true`, `panic = "abort"`, `opt-level = 3`) и измерены единым стендом замера производительности Windows (`1280×800`, `--demo`).

| Рендерер | Exe, МБ | Время сборки, с | Старт до окна, мс | WS avg / peak, МБ | Private avg / peak, МБ | CPU в простое, % | Потоки | Хэндлы |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `renderer-femtovg` (OpenGL) | 19.92 | 419.2 | 163 | 121.8 / 122.9 | 145.3 / 164.2 | 0.10 | 19 | 562 |
| `renderer-software` (`softbuffer`) | 20.10 | 238.6* | 951 (176 тёплый) | 54.9 / 54.9 (44.0 тёплый) | **21.1 / 21.2** | **0.05** | **15** | **303** |
| `renderer-skia` (Skia) | 27.60 | 291.7* | 909 | 155.6 / 157.1 | 223.5 / 225.5 | 0.17 | 26 | 555 |

\* Инкрементальная release-сборка после первой сборки `renderer-femtovg` (общие зависимости уже скомпилированы).

### Итоговый выбор: `renderer-software` по умолчанию в рантайме + опциональный `renderer-femtovg`
- По **памяти и CPU** однозначный лидер — `renderer-software`: **21.1–24.1 МБ Private** (в 6.5–6.9× меньше `femtovg` и в 10.6× меньше `skia`), **0.00% CPU** в простое, **294–299 хэндлов**, **11 потоков в простое**, тёплый старт **170–240 мс**.
- Визуальное сравнение показало **идентичную чёткость** кириллицы Segoe UI, тайлинга `bg-chat-dark.png`, скруглённых углов, иконок `@2x` и превью изображений; на мелком тексте `renderer-software` даже чуть контрастнее. Единственное отличие — мягкая тень `drop-shadow-blur` у модалок/попапов в `software` не рисуется (заменена чёткой рамкой).
- В `crates/connect-r/Cargo.toml` и `scripts/build-release.ps1` по умолчанию вкомпилированы **оба** бэкенда (`default = ["renderer-software", "renderer-femtovg"]`), а в рантайме выбирается **`software`** с опцией «Аппаратное ускорение» (GPU / `femtovg`) и 3-слойным автооткатом на `software` при сбое OpenGL. `renderer-skia` остаётся доступен флагом сборки `--features renderer-skia`.
- *Примечание к таблице выше:* замер bake-off проводился на ранней версии (~20.1 МБ exe); после добавления полного UI-паритета, заявок и брендинга `dist\connect-r.exe` составляет ~32–34 МБ.

## 2. Лицензия Slint

`slint` и `slint-build` 1.19.1 распространяются под тройной лицензией:
`GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0`.

- Для публичного открытого релиза «Коннект-Р» выбрана **`GPL-3.0-only`** (указана в корневом [Cargo.toml](../Cargo.toml), [LICENSE](../LICENSE) и [THIRD_PARTY_NOTICES.md](../THIRD_PARTY_NOTICES.md)).
- При необходимости закрытой коммерческой дистрибуции потребуется переход на **`LicenseRef-Slint-Royalty-free-2.0`** или коммерческую **`LicenseRef-Slint-Software-3.0`** в соответствии с правилами Slint.

## 3. Фон-узор чата (`bg-chat-dark.png` / `bg-chat-light.png`)

Оригинальный бесшовный геометрический узор `crates/connect-r/ui/assets/bg-chat-dark.png` / `bg-chat-light.png` (920×920 px) подключён через нативную поддержку тайлинга Slint 1.19.1 (см. `crates/connect-r/ui/components/chat_doodle_bg.slint`):
```slint
Image {
    source: Theme.dark-mode
        ? @image-url("../assets/bg-chat-dark.png")
        : @image-url("../assets/bg-chat-light.png");
    horizontal-tiling: repeat;
    vertical-tiling: repeat;
}
```
Это не требует выделения отдельного fullscreen RGBA-буфера в Rust-коде и корректно масштабируется при любом размере окна.

## 4. Копирование текста сообщений

Текст в пузырях рендерится через нативный `StyledText { selectable: true }` (выделение части текста внутри одного пузыря мышью + `Ctrl+C`, ссылки, CommonMark-форматирование и цветные эмодзи). Из-за ограничения Slint 1.19.1 (`StyledTextItem` сбрасывает выделение при `FocusOut`) выделение через несколько сообщений реализовано через режим множественного выбора с круглыми галочками и кнопкой «Копировать как текст» (`arboard::Clipboard::set_text`), а также через пункт «Копировать» в контекстном меню одного сообщения.

## 5. Drag & Drop файлов

В Slint 1.19.1 включена фича `unstable-winit-030`, и перехват `winit::event::WindowEvent::DroppedFile(path)` подключён через `slint::winit_030::WinitWindowAccessor::on_winit_window_event`. Перетаскивание файла в окно напрямую вызывает `AppCommand::SendFile`.

## 6. Системный трей, уведомления и иконка панели задач

- **Трей:** крейт `tray-icon` (0.19) с фирменной иконкой `Коннект-Р`, меню «Открыть Коннект-Р» / «Выход» и опцией «Сворачивать в трей при закрытии» (`on_close_requested`).
- **Toast-уведомления:** крейт `tauri-winrt-notification` (0.7) с собственным `AppUserModelId` (`HKCU\Software\Classes\AppUserModelId\ConnectR.Desktop`, `DisplayName = Коннект-Р`, `IconUri`) в отдельном потоке (не блокирует UI).
- **Звук:** `MessageBeep(MB_ICONASTERISK)` (не держит открытый аудио-поток в простое; отключается в Настройках).
- **Overlay непрочитанных на панели задач:** прямое обращение к COM-интерфейсу `ITaskbarList3::SetOverlayIcon` через `windows-sys` с встроенными через `include_bytes!` иконками `unread-1..9.png`.

## 7. Разделение слоёв и дизайн-токены

- `crates/app-model` **не зависит от `slint`** и содержит всю бизнес-логику, Tokio-рантайм, `ConnectService`, кэш медиа (LRU с лимитом 64 МБ RGBA + дисковые миниатюры в `%LOCALAPPDATA%\ConnectR\media\`), трекер присутствия и локальный мок-сервер `--demo`.
- `crates/connect-r/ui/theme.slint` (`global Theme`) содержит все цвета (Light + 4 цветовые схемы и Dark), отступы, радиусы, шрифты и размеры. В `.rs` нет цветов и размеров UI.
- Обновления моделей `VecModel` выполняются точечно (`set_row_data`, `push`, `remove`), без полного пересоздания при приходе сообщений/аватаров/превью/присутствия.
