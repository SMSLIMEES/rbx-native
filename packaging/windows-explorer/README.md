# RobloxExplorer для Windows 11

Тот же RobloxExplorer, что и на Android, — проводник Explorer, свойства
объектов, вставка/перемещение/удаление объектов и редактор скриптов Luau для
`.rbxl`, `.rbxm`, `.rbxlx` и `.rbxmx`, а также отдельные скрипты `.lua` и `.luau`, — в окне Windows.

## Как запустить

1. Скачайте `RobloxExplorer.exe` со страницы релиза
   [explorer-windows-latest](https://github.com/SMSLIMEES/rbx-native/releases/tag/explorer-windows-latest).
2. Запустите его. Установка не нужна; нужен WebView2, который уже есть в
   Windows 11 (на Windows 10 его ставит Edge).
3. SmartScreen может предупредить о неизвестном издателе (exe не подписан):
   «Подробнее» → «Выполнить в любом случае».

Файл можно открыть кнопкой «Выбрать файл», перетащить в окно или открыть
через «Открыть с помощью» → RobloxExplorer. Сохранение пишет файл на место,
«Сохранить копию…» открывает обычный диалог Windows.

## Окно

Открытый файл показан в три колонки: слева проводник Explorer, посередине
скрипты во вкладках, справа «Свойства» выделенного объекта (их можно сразу
менять). Границы колонок двигаются мышью.

- Щелчок по объекту выделяет его. Если это скрипт — он открывается во
  вкладке посередине (вкладок может быть сколько угодно); если нет —
  посередине грустный смайлик «Это не скрипт».
- Двойной щелчок по имени — переименовать прямо в дереве (Enter — готово,
  Esc — отмена). Двойной щелчок по строке — развернуть/свернуть.
- Объект можно схватить мышью и перетащить на другой — он переедет внутрь.
- В редакторе нет панели символов, как на телефоне. Подсказки появляются
  списком у курсора: ↑/↓ — выбрать, Tab — вставить, Esc — скрыть,
  Ctrl+Пробел — показать.

Горячие клавиши: Ctrl+O — открыть, Ctrl+S — сохранить, Ctrl+Z / Ctrl+Y —
отменить/повторить, Delete — удалить объект, F2 — переименовать, Ctrl+D —
дублировать, Ctrl+C / Ctrl+X / Ctrl+V — копировать/вырезать/вставить,
Ctrl+I — вставить объект, Ctrl+M — переместить, Ctrl+F — найти в скрипте,
Ctrl+W — закрыть вкладку (или средняя кнопка мыши), Ctrl+Tab /
Ctrl+PageDown / Ctrl+PageUp — следующая/предыдущая вкладка.

Если сделать окно узким (меньше 900 точек), оно переходит на телефонный вид.

Вход в аккаунт Roblox пока есть только в версии для Android.

Настройки (язык, тема, цвета) хранятся в
`%LOCALAPPDATA%\RobloxExplorer\WebView2`, список недавних файлов — в
`%APPDATA%\RobloxExplorer\recents.json`.

## Как это устроено

`src/main.rs` — окно [tao](https://github.com/tauri-apps/tao) с WebView2
через [wry](https://github.com/tauri-apps/wry). В exe встроены страница
`crates/rbx_explorer/web` и её wasm-модуль; страница общается с окном через
тот же объект `window.Android`, что и в приложении для Android, поэтому
отдельного кода под Windows в ней нет.

Сборка (на Windows, с MSVC):

```
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version <версия wasm-bindgen из Cargo.lock> --locked
bash scripts/build-explorer.sh
cd packaging/windows-explorer
cargo build --release
```

Готовый файл — `packaging/windows-explorer/target/release/RobloxExplorer.exe`.
CI собирает его в `.github/workflows/windows-explorer.yml`.
