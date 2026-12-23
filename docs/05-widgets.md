# Widget Catalog

All widgets follow the builder pattern: `Widget::new(args).method(value).method(value)`.

## Buttons

### Button

```rust
Button::new("Click me")
    .style(ButtonStyle::Primary)     // Primary | Secondary | Text | Danger
    .primary()                        // Shorthand for style(Primary)
    .secondary()                      // Shorthand
    .text_style()                     // Shorthand
    .danger()                         // Shorthand
    .disabled(true)                   // Disable interaction
    .width(120.0)                     // Fixed width
    .height(40.0)                     // Fixed height
    .active_index(signal, idx)        // Bind :selected state to signal
    .on_click(|| { ... })             // Click callback
    .on_click_at(|pos: Point| { ... }) // Click with position
```

### SegmentedButton

```rust
SegmentedButton::new(vec!["Day", "Week", "Month"])
    .selected(0)                      // Initially selected index
    .disabled(false)
    .on_change(|idx| { ... })         // Segment change callback
```

### ToolButton

```rust
ToolButton::new("\u{e88a}")          // Material Icon glyph
    .tooltip("Home")                  // Hover tooltip
    .text("Home")                     // Optional text label
    .active(true)                     // Highlighted state
    .disabled(false)
    .size(24.0)                       // Icon size
    .on_click(|| { ... })
```

### OptionButton

```rust
OptionButton::new("Toggle Option")
    .icon("\u{e88a}")
    .pressed_state(Arc::new(Mutex::new(false)))
    .disabled(false)
    .on_toggle(|pressed: bool| { ... })
```

## Input

### TextField

```rust
TextField::new()
    .text("initial value")
    .placeholder("Enter text...")
    .disabled(false)
    .read_only(false)                 // Can navigate but not edit
    .width(200.0)
    .prefix_icon("\u{e8b6}")          // Left icon
    .suffix_icon("\u{e5cd}")          // Right icon
    .prefix(widget)                   // Arbitrary left widget
    .suffix(widget)                   // Arbitrary right widget
    .on_change(|text: &str| { ... })
    .on_submit(|text: &str| { ... }) // Enter key
    .autofocus(true)                  // Grab keyboard focus on mount
    .clipboard_hint(true)             // Clipboard chip on focus (tap inserts);
                                      // also via MSS `clipboard-hint: on`
```

Right-clicking the field opens a context menu — Cut / Copy / Paste / Select
all, wired to the same operations as Ctrl+X/C/V/A. Cut and Copy are greyed out
without a selection, a read-only field shows only Copy and Select all, and an
`obscure` (password) field never offers to copy its contents. A right click
outside the selection moves the caret first, so Paste lands where you clicked.

### MultilineTextEdit

Multi-line text editing with the same API as TextField, including the
right-click Cut / Copy / Paste / Select all menu.

### Checkbox

```rust
Checkbox::new()
    .with_checked(true)
    .label("Accept terms")
    .disabled(false)
    .on_change(|checked: bool| { ... })
```

### RadioButton / RadioGroup

```rust
let group = RadioGroup::new("size").selected("medium");

Column::new()
    .child(RadioButton::new("small", &group).label("Small"))
    .child(RadioButton::new("medium", &group).label("Medium"))
    .child(RadioButton::new("large", &group).label("Large"))
```

### OptionGroup

Группа взаимоисключающих вариантов одним элементом: обработчик выбора, пояснение второй строкой,
метка справа, выключенные варианты; стрелки/Home/End с клавиатуры. `selected` — свойство: новое
значение от родителя принимается, иначе группа помнит выбор пользователя сама.

```rust
OptionGroup::new(vec![
    OptionItem::new("pacman", "pacman").description("extra/zig 0.14.1").badge("рекомендуется"),
    OptionItem::new("download", "Скачать").description("ziglang.org"),
    OptionItem::new("off", "Недоступно").disabled(true),
])
.selected("pacman")
.horizontal()            // по умолчанию — столбиком
.on_change(|value: &str| { ... })
```

### Toggle (Switch)

```rust
Toggle::new()
    .on(false)
    .disabled(false)
    .on_change(|is_on: bool| { ... })
```

### Slider

```rust
Slider::new()
    .value(50.0)
    .range(0.0, 100.0)
    .step(1.0)
    .disabled(false)
    .width(200.0)
    .on_change(|value: f32| { ... })
```

### SpinBox

```rust
SpinBox::new()
    .value(10.0)
    .range(0.0, 100.0)
    .step(1.0)
    .decimal_places(0)
    .disabled(false)
    .width(100.0)
    .on_change(|value: f64| { ... })
```

### Dropdown

```rust
Dropdown::new()
    .item(DropdownItem { value: "a".into(), label: "Option A".into(), icon: None, disabled: false })
    .items(vec![...])
    .selected("a")
    .placeholder("Select...")
    .disabled(false)
    .width(200.0)
    .max_height(300.0)               // Popup max height
    .leading_icon("\u{e164}")
    .on_change(|value: &str| { ... })
```

### Combobox

Text field + dropdown combination with partial text matching. Same API pattern as Dropdown.

### Multiselect

Multiple selection from a list of checkboxes.

### Autocomplete

Text field with suggestion popup. Provides autocomplete as user types.

### DatePicker

```rust
DatePicker::new()                       // плейсхолдер и формат — из локали
    .today()                            // или .selected(Date::new(2026, 8, 20))
    .min_date(Date::today())
    .on_change(|date: Option<Date>| { ... })
```

Попап рисуется той же панелью, что и `Calendar`: русская локаль по умолчанию,
быстрый выбор месяца/года по клику на заголовок, обведённая сегодняшняя дата.

### TimePicker

```rust
TimePicker::new()
    .value(Time::new(14, 30))
    .on_change(|time: Time| { ... })
```

### ColorPicker

Color selection interface.

## Visual

### Text

```rust
Text::new("Hello world")
    .font_size(16.0)
    .bold()
    .color(Color::BLACK)
    .class("heading")
```

### Icon

```rust
Icon::new("\u{e88a}")                // Material Icons glyph
    .size(IconSize::Medium)           // Small(16) | Medium(24) | Large(32)
    .small()                          // Shorthand
    .custom_size(48.0)
    .color(Color::BLUE)
```

### Badge

```rust
Badge::new("3")                      // Text badge
Badge::dot()                         // Dot indicator (no text)
    .color(Color::RED)
    .text_color(Color::WHITE)
    .size(BadgeSize::Medium)          // Small(16) | Medium(20) | Large(24)
    .border_color(Color::WHITE)
    .border_width(2.0)
```

### Avatar

```rust
Avatar::new()
    .text("JD")                       // 1-2 character initials
    .size(40.0)                       // Diameter
    .color(Color::BLUE)               // Background
    .text_color(Color::WHITE)
```

### Card

```rust
Card::new()
    .elevation(4.0)                   // Shadow depth (0-24)
    .border_radius(12.0)
    .padding(16.0)
    .color(Color::WHITE)
    .child(content)
```

### Chip

Compact selectable tag/pill widget with optional close button.

### Image

```rust
Image::new("path/to/image.png")
    .fit(ImageFit::Cover)             // Cover | Contain | Fill | None
    .width(200.0)
    .height(150.0)
```

Источник — файл (`Image::new`), байты (`from_bytes`), URL (`from_url`, фича
`image-network`) или RGBA. Форматы — PNG, JPEG (с EXIF-поворотом), GIF, WebP,
BMP, ICO; SVG — фича `svg`; HEIC/HEIF и AVIF с камер телефонов — фича `heif`
на ПК, на Android без фичи (см. [09-rendering.md](09-rendering.md#форматы)).

### Divider

```rust
Divider::horizontal()
Divider::vertical()
```

### ProgressBar

```rust
ProgressBar::new()
    .value(0.65)                      // 0.0 to 1.0
```

### CircularProgress

Animated circular loading spinner.

### RichText

```rust
RichText::new(vec![
    TextSpan::new("Hello ").color(Color::BLACK),
    TextSpan::new("world").color(Color::BLUE).bold(),
])
```

### Calendar

Сетка месяца с выбором даты. Без `.selected(...)` открывается на текущем месяце
с выделенной сегодняшней датой.

```rust
Calendar::new()
    .show_week_numbers(true)            // колонка номеров недель (ISO-8601)
    .on_select(|date: Date| { ... })

Calendar::new().locale(CalendarLocale::english())   // язык конкретного виджета
set_default_locale(CalendarLocale::german());       // язык всего приложения
```

Локали: `russian()` (по умолчанию), `english()`, `german()`, `french()`,
`spanish()`; `CalendarLocale::from_id("ru_RU.UTF-8")` и `detect()` — по
переменным окружения. Локаль задаёт названия месяцев и дней, первый день
недели, выходные и формат даты (`format_date`, `format_long`).

Клик по названию месяца или по году в заголовке открывает быстрый выбор
(сетка 12 месяцев / страница из 12 лет), стрелки листают месяц, год или
страницу лет — по текущему режиму.

**MSS** (общие для `Calendar` и `DatePicker`): `background`, `color`,
`border-color`, `accent-color`, `font-size` и переменные `--cal-panel-bg`,
`--cal-panel-border`, `--cal-muted-color`, `--cal-outside-color`,
`--cal-weekend-color`, `--cal-today-color`, `--cal-selected-color`,
`--cal-hover-bg`, `--cal-disabled-color`, `--cal-cell-size`, `--cal-radius`,
`--cal-font-size`, `--cal-day-shape`.

- `font-family` — шрифт всего текста панели (шапка, дни недели, числа, номера недель);
  `font-weight` — насыщенность чисел и подписей, выбранный день и «сегодня» — на 200 жирнее
  (не меньше 600).
- `--cal-day-shape: circle | rounded | square` — форма выделения дня (выбранный, рамка
  «сегодня», наведение): круг, скругление ~¼ ячейки, квадрат.
- `--cal-outside-color: transparent` прячет дни соседних месяцев целиком: ни числа, ни
  наведения, ни выбора.
- `.fit(true)` / `.fill_width(true)` подбирают ячейку под место (до 160 px). Шапка, строка дней
  недели и стрелки растут с ячейкой крупнее обычной (36 px); без явного размера шрифта
  (`--cal-font-size` или свой `font-size`) числа растут тоже (~0.36 ячейки, не мельче 13).
  Снимки: `cargo run -p syngui --features image --example calendar_shot -- каталог`.

### Accordion

Collapsible content sections.

### Canvas (2D Drawing)

```rust
Canvas::new(|ctx: &mut CanvasContext, elapsed: Duration| {
    ctx.fill_rect(Rect::new(Point::new(0.0, 0.0), Size::new(100.0, 50.0)), Color::RED);
    ctx.draw_line(Point::new(0.0, 0.0), Point::new(100.0, 100.0), Color::BLACK, 2.0);
    ctx.fill_circle(Point::new(50.0, 50.0), 20.0, Color::BLUE);
    ctx.stroke_circle(Point::new(50.0, 50.0), 30.0, Color::GREEN, 1.0);
    ctx.draw_polyline(&[p1, p2, p3], Color::BLACK, 1.0);
    ctx.fill_polygon(&[p1, p2, p3], Color::YELLOW);
    ctx.draw_rect(rect, Color::BLACK, 1.0);
    ctx.draw_arc(center, radius, start_angle, end_angle, color, width);
    ctx.draw_bezier(p0, p1, p2, p3, color, width);
})
.size(400.0, 300.0)
.animated(true)                       // Continuous redraw
```

Свои цвета рисунка — переменными в правиле: `.scheme { --supply: var(--error); }`, в коде
`ctx.var_color("--supply")` (то же в `Diagram`).

Текст и пунктир: `ctx.fill_text("45 %", x, y, w, h, CanvasText::new(12.0).weight(600))` — одна строка
цветом `set_color`, по центру прямоугольника (`.align(TextAlign::LEFT)` — от левого края);
`ctx.stroke_dashed(&points, 6.0, 4.0)` — рисунок не прерывается на углах.

### Diagram

Поле с узлами, портами и связями: мнемосхемы, схемы процессов, редакторы графов. Координаты
целые, в клетках. Связи прокладываются сами под прямыми углами в обход узлов.

```rust
PanZoomViewport::new().pan(pan).zoom(zoom).fit(fit)
    .on_background_click(move |_, _| selected.set(vec![]))
    .child(
        Diagram::new(DiagramCell::new(96, 54), nodes, links)
            .cell(10.0)                       // сторона клетки при масштабе 1
            .editable(true)                   // false — только выбор и двойной щелчок
            .selected(selected.get())
            .placing(None)                    // Some(размер) — установка узла щелчком
            .paint_node(|ctx, node| { … })    // начало координат — угол узла
            .paint_link(|ctx, link| { … })    // link.points — углы трассы
            .on_edit(move |edit| { … }),
    )
```

- Документ виджет не меняет: `DiagramEdit` (`Select`, `Move`, `Resize`, `Connect`, `Bend`, `Delete`,
  `Place`, `Drop`, `Open`) применяет приложение. При `Move` точки изгиба связей двигает
  `shift_diagram_links`.
- `DiagramNode::solid(false)` — связи идут сквозь узел (подпись); `.back(true)` — рамка зоны: лежит
  под связями и берётся только за край; `.resizable(true)` — размер меняется за угол.
- Мышь: щелчок, Shift/Ctrl+щелчок, Shift с пустого места — рамка, от порта — новая связь, отрезок
  связи сдвигается поперёк себя. Стрелки — на клетку (с Shift — на пять), Delete, Esc.
- Цвета: `color`, `background-color`, `accent-color` (выбор, порты, направляющие).

`PanZoomViewport`: один палец двигает, два масштабируют. `.fit(сигнал)` держит содержимое вписанным,
пока его не сдвинули рукой; `true` вписывает снова.

### UndoHistory

Отмена и повтор для любого документа: `UndoHistory::new(doc)`, `push(next)`, `undo()`, `redo()`,
`current()`, `can_undo()`. `push_merged(key, next)` складывает подряд идущие правки одной серии (ползунок,
набор текста) в один шаг.

### MapView (feature: `map`)

Geographic map with tile rendering and markers.

```rust
MapView::new()
    .center(53.2144, 63.6246)
    .zoom(12)
    .tile_cache_arc(cache)
    .markers(vec![
        MapMarker::new(53.21, 63.62).id(7).color(color).size(12.0).label("Школа"),
    ])
    .on_marker_click(|id| { /* id from MapMarker::id */ })
    .on_viewport_change(|vp| { /* center, zoom, size */ })
    .animate_to(53.2, 63.6, 17)           // fly once: pass only on explicit request
```

A press that moves less than a few pixels counts as a click: the topmost
marker with an `id` under the pointer is reported (hit radius is the marker
radius, at least 10 px for small markers); markers without an `id` are not
clickable and the cursor turns into a pointer only over clickable ones.
`MapView { filter: … }` from MSS (e.g. a dark theme's `invert`) applies to
tiles only — markers keep their exact colors.

`on_tap(|lat, lng|)` reports a click past the markers, `on_pointer_move`
the geo point under the idle cursor (status-bar coordinates, hover
highlights, an editor's rubber band), `on_double_tap` takes the double
click instead of zooming in, and `idle_cursor(CursorIcon::Crosshair)`
replaces the grab hand in drawing modes.

Overlays stacked above the map follow it through `viewport(vp)` from
`on_viewport_change` and are transparent to input: `HeatOverlay`
(interpolated field), `BuildingOverlay` (filled footprints),
`MarkerOverlay` (markers above a fill) and `PipeOverlay` — utility
networks: `PipeShape` polylines with a per-vertex colour gradient along the
line (`stroke_path_gradient` under the hood), outline, glow, dashes, a
sideways `offset` for twin pipes and an animated `flow` of running dashes;
`PipeNodeShape` glyphs (circle, square, diamond, ring, hexagon) with
collision-free labels and a pulsing halo. Widths follow the zoom through
`ref_zoom` / `zoom_exponent` / `width_range`; hit-testing for the map's
`on_tap` is done with `nearest_pipe` / `nearest_node`.

`MapEditOverlay` adds draggable `EditHandle`s and helper `EditPath`s: it
takes input only over a handle (`hit_test`), so the map keeps panning
elsewhere; `on_press` / `on_drag` / `on_release(id, lat, lng, moved)` drive
vertex editing, `on_secondary` opens a context menu, and a finger drags a
handle like the mouse (`drags_with_touch`).

### MarkdownView (feature: `markdown`)

Renders markdown content with code highlighting, inline images and clickable links.

```rust
MarkdownView::new(source)                 // impl Into<String>
    .max_width(720.0)
    .with_copy_code(true)                 // copy button on code blocks
    .with_syntax_highlight(true)          // needs feature `markdown-syntax`
    .selectable(true)
    .base_url("/home/u/docs")             // resolve relative img/link paths
    .on_link_click(|url| { /* … */ })     // overrides default open_url
```

`base_url` resolves relative `![](img/a.png)` and `[text](page.md)` references
against a base directory or `http(s)`/`file://` prefix. Absolute URLs (`http://`,
`data:`, `file://`), absolute filesystem paths and in-document `#anchors` pass
through untouched; relative refs under a local base load as files, under an
`http(s)` base join into an absolute URL. Without `base_url` behaviour is
unchanged.

### VideoView (feature: `ffmpeg`)

Renders frames from an ffmpeg-backed `VideoPlayer` (file/stream playback).

```rust
VideoView::new(player)                // Arc<Mutex<VideoPlayer>>
    .fit(ImageFit::Contain)           // Contain | Cover | Fill | None
    .position_signal(pos_sig)         // RwSignal<f32>, seconds (output)
```

### FramesView (feature: `ffmpeg`)

In-memory frame-sequence player: `Vec<Arc<VideoFrame>>` + fps, no file or
decoder. One GPU texture per instance (frames swapped via `update_rgba`).
Click toggles play/pause. Used for generated video previews (LTX nodes).

```rust
FramesView::new(frames, 24.0)         // Arc<Vec<Arc<VideoFrame>>>, fps
    .fit(ImageFit::Contain)
    .autoplay(false)
    .loop_playback(true)
    .playing_signal(play_sig)         // RwSignal<bool>, bidirectional
    .position_signal(pos_sig)         // RwSignal<f32>, seconds; external
                                      // write while paused = seek
```

### Lottie

Vector animation player for Lottie (bodymovin JSON), implemented from scratch
in `syngui::lottie` (own JSON parser, keyframe interpolation, scanline
rasterizer with exact coverage, layer compositing) — no third-party crates.
Supported: shape/solid/null/precomp/image layers, text layers from embedded
glyphs (bodymovin "Glyphs" export; `chars`), parenting, masks and track
mattes, time remap, blend modes, fills and strokes (solid and linear/radial
gradients, dashes), trim paths, repeater, rounded corners, polystar, merge
paths (boolean ops on coverage; strokes follow the outline of the result,
extracted by marching squares),
offset paths / zig zag (sharp and smooth) / pucker & bloat / twist modifiers,
layer effects Fill, Tint, Tritone, Pro Levels, Drop Shadow, Gaussian Blur,
Radial Wipe, Stroke (along masks), Invert, motion blur (CC Force Motion
Blur, Cartoon Moblur — the layer is sampled across the shutter); effects
wrapped as `ty: 5` are recognized by match name; and layer styles Drop/Inner Shadow,
Outer/Inner Glow, Stroke, Color Overlay. Text layers support text animators
(range selectors by characters/words/lines with all selector shapes, ease and
smoothness; per-letter position, anchor, scale, rotation, skew, opacity,
fill/stroke color, hue/saturation/brightness, stroke width and tracking) and
text on a mask path (margins, perpendicular, force alignment, reverse). Mask
expansion is supported. 3D layers (`ddd`: X/Y/Z rotation, orientation, z of
position/anchor/scale) use 4×4 matrices with orthographic projection, or the
composition's camera layer (true perspective: the layer renders with an
affine approximation and is warped by the exact homography of its plane). Text without embedded
glyphs falls back to system fonts through the framework's text stack
(font-kit + swash outlines; native only — skipped on wasm/Android), matching
family and weight with a generic fallback. After Effects expressions run
in syngui's own interpreter of the bodymovin JavaScript subset (functions,
`if`/`switch`/loops, `try`/`catch`, vector arithmetic): `wiggle`,
`loopOut`/`loopIn` (cycle/pingpong/offset/continue), `key`/`nearestKey`/
`numKeys`, `valueAtTime`/`velocityAtTime`, `clamp`/`linear`/`ease`,
`random`/`seedRandom`, `Math`, and references through `thisComp.layer(..)`,
`comp(..)`, `content(..)`, `transform`, `effect(..)(..)`, `mask(..)`,
`toComp`/`fromComp`, `sourceRectAtTime`, composition markers,
`text.sourceText`, `posterizeTime`, `smooth`; text layers accept a
`sourceText` expression. A failing
expression keeps the keyframed value. Image assets (embedded
base64 or files next to the JSON) decode when feature `image` is on. The
dotLottie container (.lottie — a ZIP read by syngui's own inflate) loads via
the same constructors (v1 `animations/`+`images/` and v2 `a/`+`i/` layouts);
the default animation (`activeAnimationId` / `initial.animation`, else the
first) plays, image assets come out of the archive, and the manifest's speed,
loop, direction, bounce mode and autoplay become the widget defaults (builder
methods override them). Pick another animation with
`Lottie::from_file_animation(path, id)` / `from_bytes_animation(bytes, id)`;
list ids with `Composition::dotlottie_manifest(bytes)`.

Frames are rasterized on the CPU at the physical size of the fit rectangle
(crisp on HiDPI) in a small dedicated background thread pool (not the shared
rayon pool used by layout) and uploaded into one GPU texture per instance; a
finished frame appears on the next tick, and no new frame is queued while one
is still rendering. On wasm frames render synchronously. Small animations
(all frames at the current size fit in 24 MB) are rasterized once: frames go
into a process-wide cache shared by every instance of the same composition
(96 MB budget, least recently shown frames are evicted). By default
only whole animation frames are rendered; `.subframe(true)` renders
fractional frames on every tick.

```rust
Lottie::from_file("anim.json")        // or from_str / from_bytes / new(Arc<Composition>)
    .fit(ImageFit::Contain)
    .autoplay(true)                   // default
    .repeat(true)                     // default; false → stops on the last frame
    .speed(1.0)                       // negative plays backwards
    .bounce(true)                     // ping-pong; without repeat: there and back once
    .segment(0.0, 60.0)               // frames; or .marker("intro")
    .playing_signal(play_sig)         // RwSignal<bool>, bidirectional
    .progress_signal(prog_sig)        // RwSignal<f32> 0..1; external write while paused = seek
    .on_complete(|| ..)               // non-repeat end
    .on_marker(|name| ..)             // playback crossed a marker frame
    .style("width", 160.0_f32)        // natural size = composition size
```

Headless rendering without the widget:

```rust
let comp = syngui::lottie::Composition::from_str(json)?;
let mut r = syngui::lottie::Renderer::new();
let rgba: Vec<u8> = r.render_rgba8(&comp, frame, 256, 256); // straight alpha, sRGB
```

## Containers

### DecoratedBox

```rust
DecoratedBox::new(Color::WHITE)
DecoratedBox::styled()                // All from MSS
DecoratedBox::card()                  // White, rounded, shadow

    .background(Color::WHITE)
    .radius(8.0)                      // Uniform corner radius
    .corner_radius([8.0, 8.0, 0.0, 0.0]) // [TL, TR, BR, BL]
    .with_border(1.0, Color::GRAY)
    .border_left(2.0, Color::BLUE)    // Per-side borders
    .with_shadow(Color::BLACK.with_alpha(0.2), 8.0, 0.0, 2.0)
    .width(300.0)
    .height(200.0)
    .padding(16.0)
    .clip(true)                       // Clip children to bounds
    .child(content)
```

### Container

```rust
Container::new()
    .width(200.0)
    .height(100.0)
    .background(Color::BLUE)
    .padding(8.0)
    .shadow(shadow)
    .child(content)
```

### Animated (Transforms & Opacity)

```rust
Animated::new(widget)
    .translate_x(Animation::tween(Easing::EaseOutCubic).from(0.0).to(100.0).duration_ms(300))
    .translate_y(animation)
    .scale(animation)
    .scale_x(animation)
    .scale_y(animation)
    .rotate(animation)                // Degrees
    .opacity(animation)               // 0.0–1.0
    .repeat(true)                     // Infinite loop
    .repeat_mode(RepeatMode::PingPong(3))
    .origin(TransformOrigin::Center)  // TopLeft | Center | Custom(x, y)
```

3D-повороты: `.rotate_x(anim)`, `.rotate_y(anim)`, `.translate_z(anim)`,
`.perspective(px)`, `.backface_visible(bool)` — см. [17-3d-particles-fisheye.md](17-3d-particles-fisheye.md).

### ScaleBox / Fisheye

```rust
ScaleBox::new(icon).scale(1.5)          // место в раскладке растёт вместе с рисунком
Fisheye::new().zoom(1.8).range(3.0).overflow(true).children(icons)  // увеличение под указателем, как в доке macOS
```

### ParticleEmitter

```rust
ParticleEmitter::new().preset(ParticlePreset::Sparkle).hover_rate(16.0).child(icon)
ParticleEmitter::new().preset(ParticlePreset::Stars).burst(30).burst_token(n)
```

Пресеты, формы и MSS-свойства `particle-*` — [17-3d-particles-fisheye.md](17-3d-particles-fisheye.md).

### AnimatedSize

```rust
AnimatedSize::new(widget)
    .duration_ms(300)
    .easing(Easing::EaseOutCubic)
    .clip(true)
    .axis(AnimationAxis::Both)        // Width | Height | Both
    .spring(420.0, 40.0)              // пружина: перенацеливание без рывка; MSS: transition: size …
```

### SignalBox

Бокс с размером из сигнала: смена сигнала (шаг пальца, анимация) — только раскладка,
содержимое не перестраивается; ребёнок получает ровно этот размер, лишнее обрезается.

```rust
let h = use_signal(210.0f32);
SignalBox::new().height(h).child(timeline)      // .width(w), .clip(false)
```

### Detents (остановки: плеер, нижняя панель, шторка)

Значение со сколькими угодно остановками. Палец ведёт его 1:1, отпущенное доезжает
плавно: рывок — к следующей остановке по ходу, иначе к ближайшей, но сдвиг больше
22 % пути до соседней (`threshold`) — уже к ней. Все `Detents` одного сигнала делят
доводку (кнопка и палец не тянут в разные стороны). Раскладку по значению делает
приложение (обычно через `SignalBox`).

```rust
let pos = use_signal(0.0f32);                   // −1 свёрнута, 0 обычная, 1 развёрнута
Detents::new(pos)
    .gesture(PanAxis::Vertical, || vec![-1.0, 0.0, 1.0],
             // единиц значения на пиксель (значение, шаг): «−» — растёт, когда палец идёт вверх;
             // участки разной длины на экране — разный масштаб
             move |v, step| if v > 0.0 || (v == 0.0 && step < 0.0) { -1.0 / span_up() } else { -1.0 / span_down() })
    .enabled(move || !zooming.get_untracked())
    .on_settle(|stop| ..)
    .child(handle);
Detents::new(pos).animate_to(1.0, px_per_unit);  // с кнопки
pick_stop(&stops, start, cur, velocity, flick, 0.22) // само правило — отдельно
```

### Presence / AnimatedSwitcher / AnimatedPosition

Перетекания (см. [07-animation.md](07-animation.md#перетекания-material-3-expressive)):

```rust
Presence::new(visible, card).enter(Motion::fade().slide(0.0, -12.0)).exit(Motion::fade())
    .collapse(AnimationAxis::Height).on_exit_complete(|| ..)
Presence::signal(open_signal, || Box::new(card()))     // содержимое строится один раз
AnimatedSwitcher::new(key, || Box::new(page())).slide(24.0, 0.0).size_spring(Some((420.0, 40.0)))
AnimatedPosition::new(row)                              // FLIP-сдвиг при смене места в раскладке
```

### Carousel

```rust
Carousel::new()
    .child(page1)
    .child(page2)
    .child(page3)
    .current_page(0)
    .auto_play(true)
    .auto_play_interval_ms(5000)
    .show_indicators(true)
    .on_page_change(|idx| { ... })
```

### ShowIf (Conditional)

```rust
let (tab, set_tab) = create_signal(0usize);

Column::new()
    .child(ShowIf::new(0, tab).child(page_a))
    .child(ShowIf::new(1, tab).child(page_b))
```

### GestureDetector

Transparent gesture handling wrapper:

```rust
GestureDetector::new()
    .on_click(|| { ... })
    .on_click_at(|pos| { ... })
    .on_double_click(|| { ... })
    .on_hover_change(|hovered: bool| { ... })
    .on_mouse_down(|pos| { ... })
    .on_mouse_up(|pos| { ... })
    .cursor(CursorIcon::Pointer)
    .child(content)
```

### Page (Scrollable)

```rust
Page::new()
    .vertical()                       // ScrollDirection
    .horizontal()
    .both()
    .scrollbar_policy(ScrollbarPolicy::Auto) // Auto | Always | Never
    .scrollbar_width(8.0)
    .padding(EdgeInsets::all(24.0))
    .scroll_to(ScrollTarget::Top)     // Top | Bottom | Offset(f32)
    .child(content)
```

### ScrollView

Lower-level scrollable container:

```rust
ScrollView::new()
    .direction(ScrollDirection::Vertical)
    .follow_end(true)                 // feed mode: start at the bottom, keep the
                                      // bottom in view while content grows
    .child(content)
```

`follow_end` is for feeds (chat, logs): the first layout scrolls to the
bottom, and every content growth (streaming text, new items) keeps the
bottom in view — until the user scrolls up (wheel, keys, thumb drag, touch);
from then on new content does not move the viewport, and once the user
reaches the bottom again the view sticks again. To reset on a content
switch (a different chat), rebuild the `ScrollView` — a fresh element
starts stuck to the bottom.

Programmatic scrolling goes through `Named` elements: `scroll_to_named(name)`
glides the nearest scroll so the element lands at its start (anchors, A–Z
index), `reveal_named(name)` moves every scroll above the element — nested
ones too, e.g. a horizontal shelf inside a vertical page — just enough to show
it whole with a small margin, and leaves a visible element alone (keyboard and
gamepad navigation over grids and shelves). Both run after the next layout.

```rust
Named::new(format!("tile-{i}"), tile)   // in the tree
reveal_named(format!("tile-{sel}"));     // after the selection moved
```

`on_scroll(|offset, max| …)` reports every user scroll (wheel, touch, thumb,
keys, coasting) with the current offset and the scroll limit (`content −
viewport`), both in pixels — the hook for infinite lists: when
`offset.y >= max.y - margin`, fetch the next page.

## Navigation

### TopAppBar

```rust
TopAppBar::new("App Title")
    .elevation(3.0)
    .height(56.0)
    .bg_color(Color::WHITE)
    .fg_color(Color::BLACK)
    .title_font_size(20.0)
    .shadow_color(Color::BLACK.with_alpha(0.1))
    .gap(8.0)
    .leading(back_button)             // Left widget
    .action(toggle)                   // Right widgets
    .action(badge)
```

### Toolbar

```rust
Toolbar::new()
    .with_title("Section Title")
    .height(48.0)
    .child(tool_button1)
    .child(tool_button2)
```

### Sidebar

```rust
Sidebar::new()
    .width(220.0)
    .header(logo_widget)
    .footer(version_widget)
    .section("Main")                  // Section header
    .item("Dashboard")               // Items
    .item_with_icon("Settings", "\u{e8b8}")
    .selected_signal(signal, set_signal)
    .on_select(|idx| { ... })
    .theme(dark_signal)               // Dark mode signal
    .item_height(40.0)
    .item_radius(8.0)
    .class("my-sidebar")
```

### TabBar / Tab / TabView

```rust
// Low-level: TabBar + Tab
let state: TabState = Arc::new(Mutex::new(0));

TabBar::new()
    .position(TabPosition::Top)       // Top | Bottom | Left | Right
    .tab(Tab::new("Tab 1", 0, state.clone()))
    .tab(Tab::new("Tab 2", 1, state.clone())
        .icon("\u{e88a}")
        .closable()
        .on_close(|| { ... })
    )

// High-level: TabView (tabs + content)
TabView::new()
    .tab("Tab 1", vec![Box::new(content1)])
    .tab_with_icon("Tab 2", "\u{e88a}", vec![Box::new(content2)])
```

### Router / RouterView

```rust
let router = Arc::new(Mutex::new(Router::new(
    vec!["home".into(), "settings".into()],
    "home",
)));

// Navigation
router.lock().unwrap().navigate("settings");
router.lock().unwrap().back();
router.lock().unwrap().forward();

// View
RouterView::new(router)
    .route("home", || Box::new(home_page()))
    .route("settings", || Box::new(settings_page()))
```

### Breadcrumb

```rust
Breadcrumb::new()
    .item("Home")
    .item("Products")
    .item("Details")
    .separator(" > ")
    .on_click(|idx| { ... })
```

### Pagination

```rust
Pagination::new()
    // ... page navigation controls
```

## Overlay

### Dialog

```rust
Dialog::new("Confirm Delete")
    .body("Are you sure?")
    .is_open(open_signal)
    .width(400.0)
    .action(DialogAction::new("Cancel", || { ... }))
    .action(DialogAction::new("Delete", || { ... }).primary())
    .on_close(|| { ... })
```

### Portal (Generic Overlay)

```rust
Portal::new()
    .is_open(open_signal)
    .modal(true)
    .backdrop(true)
    .backdrop_color(Color::BLACK.with_alpha(0.5))
    .width(500.0)
    .anchor(PortalAnchor::Center)     // Center | BottomEnd | TopEnd | BottomStart
    .on_close(|| { ... })
    .child(popup_content)
```

### FloatingWindow

Draggable floating window overlay. The window is never larger than the
viewport and is kept reachable: its position is clamped so the title bar
stays on screen. If the title bar is unreachable anyway, dragging falls back
to the window body.

### PopupMenu / MenuItem

```rust
PopupMenu::new()
    .item(MenuItem::new("Cut").shortcut("Ctrl+X"))
    .item(MenuItem::new("Copy").shortcut("Ctrl+C"))
    .item(MenuItem::separator())
    .item(MenuItem::new("Paste").shortcut("Ctrl+V"))
```

### ContextMenu

Right-click context menu.

### Draggable / DropArea

```rust
Draggable::new("task", task_id.to_string())
    .label("Move task")
    .on_drag_start(|bounds| { ... })
    .child(drag_content)

DropArea::new()
    .accept_types(vec!["task".into()])
    .on_drag_over(|info: DropInfo| { ... })   // hover with position and area size
    .on_drop(|data: DragData| { ... })
    .child(drop_target_content)
```

Nested drop areas are fine: the deepest one under the cursor gets the
event, the outer only if the inner ignores it (see `08-events.md`).

## Data

### ListView

```rust
// Static list
ListView::new(vec![
    ListItem::new("Item 1").secondary("Subtitle").icon("\u{e88a}"),
    ListItem::new("Item 2").trailing("$10"),
])
.item_height(48.0)
.selection_mode(SelectionMode::Single) // None | Single | Multiple
.selected(vec![0])
.on_select(|indices| { ... })

// Virtual scrolling (large lists)
ListView::virtual_new(10_000, |index| {
    ListItem::new(&format!("Item {index}"))
})
.item_height(48.0)
.buffer_size(5)                       // Items buffered outside viewport
.scroll_to(row, generation)           // Reveal a row once per generation
```

`scroll_to(index, generation)` scrolls the minimum needed to show the whole
row: a row below the viewport lands at the bottom edge, above — at the top, a
visible row stays put. The request runs again only when `generation` changes,
so rebuilding the list does not pull the user back after they scrolled away.
With `item_widget` rows are positioned by `item_height`, so each row widget
must be exactly that tall.

### TableView

```rust
TableView::new(columns, data)
// Virtual scrolling variant:
TableView::virtual_new(columns, row_count, |index| vec!["col1".into(), "col2".into()])
```

Порядок столбцов задаётся отдельно от их описания: `column_order_state`
принимает физические индексы слева направо, а `reorderable_columns(true)`
разрешает переставлять столбцы перетаскиванием заголовка. Ширины,
видимость, сортировка и данные строк по-прежнему адресуются физическими
индексами, поэтому сохранённые настройки таблицы не зависят от порядка.

```rust
let order = Arc::new(Mutex::new(vec![2, 0, 1]));
TableView::new(columns, rows)
    .column_order_state(order.clone())   // перечитывается на каждом update()
    .reorderable_columns(true)           // щелчок сортирует, перенос переставляет
    .on_column_reorder(|order| save(order))
```

### TreeView

```rust
TreeView::new(vec![
    TreeNode::new("Root")
        .child(TreeNode::new("Child 1"))
        .child(TreeNode::new("Child 2")
            .child(TreeNode::new("Grandchild"))
        ),
])
```

### PropertyGrid

```rust
PropertyGrid::new(vec![
    Property::new("Name", PropertyValue::String("Widget".into())),
    Property::new("Width", PropertyValue::Float(100.0)),
    Property::new("Visible", PropertyValue::Bool(true)),
])
```

## Feedback

### Tooltip

```rust
Tooltip::new(target_widget, "Tooltip text")
    .position(TooltipPosition::Top)   // Top | Bottom | Left | Right
```

### Snackbar

```rust
Snackbar::new("File saved successfully")
    .position(SnackbarPosition::Bottom)
```

### Notification

Хост рисует стек уведомлений в том углу, куда его поставил `Portal`;
одновременно видно не больше трёх карточек, остальные ждут в «колоде» за
ними (два верхних слоя выглядывают на 6 px со scale/opacity-ступенькой).

```rust
// Ctx живёт в контексте приложения, хост монтируется один раз.
let ctx = NotificationCtx::with_default_duration(15_000);

Portal::new()
    .is_open(always_open)
    .modal(false)
    .backdrop(false)
    .anchor(PortalAnchor::BottomEnd { margin_bottom: 72.0, margin_right: 16.0 })
    .child(NotificationHost::new(ctx.clone()).grow_up(true))

// Показать уведомление откуда угодно:
ctx.success("Сохранено");
ctx.show(
    NotificationItem::error("Не удалось загрузить")
        .message("Проверьте путь к модели")
        .duration_ms(8_000),
);
```

`grow_up(true)` — для нижнего якоря: свежая карточка появляется снизу,
прежние уезжают вверх, колода выглядывает над верхней карточкой (иначе
уходила бы за нижний край окна). Severity: `info` | `success` | `warning` |
`error`, каждому соответствует MSS-класс `.severity-*` с `accent-color`.

## Styling with Classes

Any widget can have MSS classes via `WidgetExt`:

```rust
use syngui::prelude::*; // imports WidgetExt

Text::new("Hello").class("heading")
Button::new("OK").class("primary-btn")
Column::new().class("card-body")
```

Multiple classes:

```rust
widget.class("card elevated")     // Space-separated
widget.classes(vec!["a".into(), "b".into()])
```

Debug naming (for DevTools inspector):

```rust
widget.named("header-section")
```
