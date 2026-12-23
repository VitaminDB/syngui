# Платформенные службы: выбор фото/видео, «Поделиться», открыть файл

Модуль `syngui::platform` — системные диалоги, которые нельзя нарисовать
виджетами: выбор медиа из галереи, отправка текста/файла в другое приложение
и открытие файла во внешнем просмотрщике (например, для печати PNG/PDF).

```rust
use syngui::platform::{self, MediaKind, PickedFile};

// Выбор: не блокирует, колбэк приходит в UI-потоке — сигналы трогать можно.
platform::pick_media(MediaKind::Image, move |r: Result<Option<PickedFile>, String>| match r {
    Ok(Some(f)) => photo.set(Some(f.path)),   // f.name, f.mime тоже есть
    Ok(None) => {}                            // пользователь отменил
    Err(e) => error.set(e),
});

platform::share_text("Борщ", &recipe_text)?;
platform::share_file(Path::new("/…/borsch.png"), "image/png", "Борщ")?; // mime "" — по расширению
platform::open_path(Path::new("/…/card.pdf"))?;
```

`platform::has_native_share()` — есть ли настоящее «Поделиться» (Android) или
`share_*` копирует в буфер обмена (Linux): по нему приложение выбирает подпись
кнопки и текст подтверждения («Скопировано»).

## Android

| Функция | Как сделано |
|---|---|
| `pick_media` | `MediaStore.ACTION_PICK_IMAGES` (системный фото-пикер; Android 13+ или 11–12 с SDK extension ≥ 2), иначе `ACTION_GET_CONTENT`. Результат (content://) копируется в `cacheDir/syngui-picked/`, `path` — эта копия. |
| `share_text` | `ACTION_SEND` `text/plain` + `Intent.createChooser` |
| `share_file` | `ACTION_SEND` с `EXTRA_STREAM` + chooser, URI — через FileProvider |
| `open_path` | `ACTION_VIEW` с типом по расширению |

**Фото HEIC/HEIF/AVIF** (по умолчанию так снимают Samsung и Pixel)
перекодируются в JPEG (с применённым поворотом): такой файл примут любые
приложения при `share_file` и сборки на ПК без фичи `heif`. Показ от этого не
зависит — `Image` открывает HEIC/AVIF из любого источника сам (на Android —
системным `ImageDecoder`, см. [09-rendering.md](09-rendering.md#форматы)).
JPEG, в том числе с EXIF-поворотом, и видео копируются как есть.

Копия в кэше может быть удалена системой — приложение переносит файл к себе
(`internal_data_path`) и удаляет копию.

Результат активити берётся через `ActivityResultRegistry` самой GameActivity
(она `AppCompatActivity`), поэтому отдельной Activity в манифесте не нужно.
Java-часть (там же `decodeRgba` — декодер HEIF/AVIF для `ImageStore`) —
`syngui/src/app/android/SynGuiPlatformHandler.java` в DEX
фреймворка (`scripts/build-android-dex.sh`).

### Манифест приложения: FileProvider

Чтобы отдать свой файл другому приложению (`share_file`, `open_path`),
нужен content://-URI. Добавьте провайдер (authority строго
`<пакет>.syngui.files`):

```xml
<provider
    android:name="androidx.core.content.FileProvider"
    android:authorities="${applicationId}.syngui.files"
    android:exported="false"
    android:grantUriPermissions="true">
    <meta-data
        android:name="android.support.FILE_PROVIDER_PATHS"
        android:resource="@xml/syngui_file_paths" />
</provider>
```

`res/xml/syngui_file_paths.xml`:

```xml
<paths>
    <files-path name="files" path="." />
    <cache-path name="cache" path="." />
    <external-files-path name="external_files" path="." />
    <external-cache-path name="external_cache" path="." />
</paths>
```

`androidx.core` приходит с `androidx.appcompat`. Без провайдера (или для файла
вне этих каталогов) файл копируется в общую папку `Download` через MediaStore и
отдаётся оттуда — работает, но оставляет копию у пользователя.

Galaxy Fold при складывании меняет размер и плотность экрана — в `configChanges`
активности стоит указать
`orientation|screenSize|smallestScreenSize|screenLayout|density|uiMode|…`,
иначе Activity пересоздаётся (в том числе пока открыт пикер). Образец —
`syncook/android/app/src/main/AndroidManifest.xml`.

### Установка APK (самообновление)

```rust
syngui::platform::install_package(&apk_path, |r| match r {
    Ok(syngui::platform::InstallOutcome::Installed) => {}   // при обновлении себя не приходит
    Ok(syngui::platform::InstallOutcome::Cancelled) => {}   // отказ в окне подтверждения
    Ok(syngui::platform::InstallOutcome::NotAllowed) => {}  // не разрешили «неизвестные источники»
    Err(e) => log::warn!("{e}"),
});
```

Сессия `PackageInstaller`: APK копируется в сессию в фоновом потоке, итог
приходит широковещательным интентом (приёмник регистрируется на время
установки, `RECEIVER_NOT_EXPORTED`), окно подтверждения запускается из
`STATUS_PENDING_USER_ACTION`. В манифесте нужно
`android.permission.REQUEST_INSTALL_PACKAGES` (syngui-cli:
`permissions = ["REQUEST_INSTALL_PACKAGES"]`), иначе — `Err` с этим текстом.
Если приложению ещё не разрешено ставить пакеты, открываются настройки
`ACTION_MANAGE_UNKNOWN_APP_SOURCES`; после возврата установка продолжается
сама. FileProvider не нужен. APK должен быть подписан тем же ключом, что и
установленное приложение. Колбэк — в UI-потоке. На остальных платформах —
`Err`.

## Linux (KDE, synshell, прочие)

| Функция | Как сделано |
|---|---|
| `pick_media` | портал `org.freedesktop.portal.FileChooser.OpenFile` с MIME-фильтрами (фича `portal`); нет портала — `kdialog` (в KDE) или `zenity` |
| `share_text` | текст в буфер обмена (`Ok` = скопировано) |
| `share_file` | файл в буфер обмена (`text/uri-list` — вставляется в мессенджер или файловый менеджер как файл) + показ в файловом менеджере (`org.freedesktop.FileManager1.ShowItems`, иначе `xdg-open` каталога) |
| `open_path` | `xdg-open`; во flatpak (или без `xdg-open`) — портал `OpenURI.OpenFile` |

В synshell `FileChooser` портала реализует Проводник оболочки (`synfiles
--choose`), в KDE — xdg-desktop-portal-kde. Фича:

```toml
syngui = { …, features = ["portal", "clipboard"] }
```

## Системные уведомления

```rust
use syngui::platform::notify::{Notice, Notifier, Urgency};
let notifier = Notifier::new("Имя программы").desktop_entry("имя-desktop-файла");
notifier.show(
    Notice::new("метка", "Заголовок", "Текст").urgency(Urgency::Critical).silent(true),
    || open_page(),          // щелчок по уведомлению, UI-поток
);
notifier.withdraw("метка");  // убрать, если ещё видно
```

Уведомление с той же меткой заменяет прежнее. `silent` — без системного звука.

| Система | Чем | Особенности |
|---|---|---|
| Linux | `org.freedesktop.Notifications`, фича `notify` | критическое не гаснет само |
| Windows | `Shell_NotifyIconW`, фича `notify` | пока уведомление видно, в области уведомлений есть значок программы |
| Android | канал с высокой важностью, фича не нужна | разрешение `POST_NOTIFICATIONS` запрашивается при первом уведомлении; щелчок открывает программу, обработчик не вызывается |
| Остальные | — | `notify::supported()` — `false`, вызовы ничего не делают |

Проба: `cargo run -p syngui --example notify_probe --features notify`.

## Остальные платформы

`Err("не поддерживается")` (у `pick_media` — в колбэке), без паники.

## Проверка

`cargo run -p syngui --example platform_probe --features portal -- pick image`
открывает системный диалог и печатает результат (`Ok(None)` — отмена); также
`share-text ТЕКСТ`, `share-file ПУТЬ`, `open ПУТЬ`.

## Системные панели, ссылки, масштаб

```rust
// Шапка и навигационная панель в цвет темы; light_icons — светлые значки (тёмный фон).
syngui::platform::set_system_bars(Color::from_srgb(0x1E, 0x1A, 0x16, 1.0), true)?;
// Ссылка в подходящем приложении: https://wa.me/… откроет WhatsApp, иначе браузер.
syngui::platform::open_url("https://wa.me/77001234567")?;
// Масштаб интерфейса поверх системного (0.25–3.0), применяется следующим кадром.
syngui::scale::set_ui_scale(1.15);
```

- **`set_system_bars(color, light_icons)`** — вызывать в любой момент и из
  любого потока (например, при смене темы). На Android окно рисуется под
  панелями (edge-to-edge с Android 15), полосы под статус-баром и
  навигационной панелью заливает сам syngui цветом `color`; на Android 11–14
  дополнительно ставятся `setStatusBarColor`/`setNavigationBarColor`. Значки
  обеих панелей — через `WindowInsetsController` на UI-потоке активити.
  Выбор переживает уход в фон и главнее автоматического переключения значков
  по теме. На прочих платформах — `Ok(())` без действий; `system_bars()`
  возвращает заданное.
- **`open_url(url)`** — на Android `ACTION_VIEW` (фича `links` не нужна;
  `syngui::open_url` на Android тоже идёт сюда, так что ссылки MarkdownView
  работают). На ПК — `syngui::open_url` (фича `links`, webbrowser).
- **Масштаб** — `AppBuilder::ui_scale(k)` при старте и
  `syngui::scale::set_ui_scale(k)` в рантайме: раскладка пересчитывается на
  лету, на Android тоже. Значение приложение сохраняет само.

