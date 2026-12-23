// Проверка `Send`/`Sync` для типов wgpu (Mutex<FontAtlas> → wgpu_core Hub) глубже предела по умолчанию.
#![recursion_limit = "256"]

pub mod a11y;
pub mod animation;
#[cfg(feature = "winit")]
pub mod app;
pub mod appearance;
#[cfg(feature = "tokio")]
pub mod async_hook;
pub mod async_runtime;
#[cfg(feature = "audio")]
pub mod audio;
pub mod clipboard;
pub mod context_provider;
pub mod core;
pub mod debug;
pub mod devtools;
pub mod effects;
pub mod embed;
#[cfg(feature = "engine3d")]
pub mod engine3d;
pub mod gpu;
#[cfg(feature = "i18n")]
pub mod i18n;
#[cfg(feature = "ffmpeg")]
pub mod video;

// Статический FFmpeg под Android (`ffmpeg-static` + FFMPEG_DIR) тянет
// системные библиотеки NDK, о которых ffmpeg-sys-next не знает: zlib для
// avformat, android/mediandk для MediaCodec-декодеров, atomic для 64-битных
// атомиков на armv7 (EXTRALIBS из ffbuild/config.mak).
#[cfg(all(target_os = "android", feature = "ffmpeg"))]
#[link(name = "z")]
#[link(name = "android")]
#[link(name = "mediandk")]
#[link(name = "atomic")]
// TLS для https: статический mbedTLS из scripts/build-mbedtls-android.sh
// (порядок важен: tls → x509 → crypto).
#[link(name = "mbedtls", kind = "static")]
#[link(name = "mbedx509", kind = "static")]
#[link(name = "mbedcrypto", kind = "static")]
extern "C" {}
#[cfg(not(feature = "i18n"))]
pub(crate) mod i18n {
    pub(crate) fn builtin(_key: &str, fallback: &str) -> String {
        fallback.to_string()
    }
    pub(crate) fn builtin_args(
        _key: &str,
        fallback: &str,
        args: &[(&str, &dyn std::fmt::Display)],
    ) -> String {
        let mut out = fallback.to_string();
        for (name, value) in args {
            out = out.replace(&format!("{{{name}}}"), &value.to_string());
        }
        out
    }
}
#[cfg(feature = "archive")]
pub mod archive;
pub mod input;
pub mod layout;
pub mod lottie;
pub mod mss;
/// Покадровый рендерер без окна (экспорт видео, превью).
#[cfg(feature = "image")]
pub mod offscreen;
pub mod perf;
/// Выбор фото/видео, «Поделиться», открыть файл системными средствами.
pub mod platform;
#[cfg(feature = "print")]
pub mod print;
pub mod render;
pub mod scale;
/// Снимок интерфейса без окна в PNG.
#[cfg(feature = "image")]
pub mod shot;
pub mod signal;
pub mod text;
pub mod theme_fallback;
pub mod viewport;
pub mod web;
pub mod widget;
pub mod widgets;
#[cfg(feature = "winit")]
pub mod window;

pub mod external_url;
pub mod fuzzy;
pub use external_url::open_url;

#[cfg(not(target_arch = "wasm32"))]
pub use pollster;
pub use web_time;
pub use wgpu;

#[cfg(any(test, feature = "testing"))]
pub mod testing;

#[cfg(feature = "winit")]
pub use app::*;
pub use core::*;
pub use effects::*;
pub use input::*;
pub use layout::*;
pub use mss::*;
pub use render::*;
pub use widget::*;
pub use widgets::*;
#[cfg(feature = "winit")]
pub use window::*;

pub mod prelude {
    pub use crate::a11y::{AccessibilityInfo, FocusManager, NodeProperties, NodeState, Role};
    pub use crate::animation::{Animation, Easing};
    #[cfg(feature = "winit")]
    pub use crate::app::{App, AppBuilder, GpuBackend, GpuPowerPreference};
    pub use crate::appearance::{ColorScheme, SystemAppearance};
    pub use crate::core::*;
    pub use crate::effects::Effect;
    pub use crate::gpu::Renderer;
    pub use crate::input::{
        Event, EventResult, Key, Modifiers, MouseButton, PenPhase, PenSample, PenTool,
    };
    pub use crate::layout::{Constraints, Layout};
    pub use crate::mss::{
        parse_stylesheet_str, ComputedStyle, ElementState, KeyframeStep, KeyframesDefinition,
        StyleContext, StyleEngine,
    };
    pub use crate::render::{Batch, Border, ClipRect, DisplayList, DrawCommand, RenderOp, Vertex};
    pub use crate::widget::{
        BuildContext, DirtyFlags, Element, ElementId, ElementTree, EventContext, RenderHandle,
        UpdateContext, Widget, WidgetExt,
    };
    #[cfg(feature = "winit")]
    pub use crate::window::{Window, WindowBuilder, WindowEvent};

    pub use crate::widget::{Center, Elide, Text};

    pub use crate::core::canvas::{CanvasContext, CanvasText, LineCap, LineJoin, Paint};

    pub use crate::signal::{
        create_detached_effect, create_effect, create_effect_with_cleanup, create_memo,
        dispose_effect, use_effect, use_effect_with_cleanup, use_signal, EffectId, Memo, RwSignal,
    };

    pub use crate::scale::{set_ui_scale, ui_scale, MAX_UI_SCALE, MIN_UI_SCALE};
    pub use crate::theme_fallback::{is_dark_theme, set_dark_theme};
    pub use crate::viewport::{viewport_below, viewport_height_below, viewport_size};

    #[cfg(feature = "tokio")]
    pub use crate::async_hook::use_async;
    pub use crate::async_runtime::run_on_main_thread;
    #[cfg(feature = "tokio")]
    pub use crate::async_runtime::spawn;

    pub use crate::context_provider::{provide_context, try_use_context, use_context};

    #[cfg(feature = "i18n")]
    pub use crate::i18n::{
        tr, tr_args, tr_in, tr_in_args, trn, trn_args, trn_in, trn_in_args, try_tr, try_tr_in, Lang,
    };
    /// Перевод исходных строк (`t!("Процессор")`, `tn!`, пометка `n_!`).
    #[cfg(feature = "i18n")]
    pub use crate::{n_, t, tn};
    #[cfg(feature = "i18n")]
    pub use crate::{tr, trn};

    #[cfg(feature = "engine3d")]
    pub use crate::engine3d::widget::Viewport3D;

    pub use crate::widgets::{
        set_dialog_labels, AlertDialog, Animated, AnimatedPosition, AnimatedSize, AnimatedSwitcher,
        AnimationAxis, AspectRatio, Autocomplete, Avatar, Badge, BadgeSize, Button, Calendar,
        Canvas, Card, Carousel, Checkbox, Chip, CircularProgress, ColorPicker, ColorValue, Column,
        Combobox, ConfirmDialog, ContextMenu, CrossAxisAlignment, Date, DatePicker, DecoratedBox,
        Dialog, DialogAction, DismissDirection, Dismissible, Divider, DividerDirection, Draggable,
        DropArea, Dropdown, DropdownItem, Flex, FlexDirection, FloatingWindow, Grid, Icon, Image,
        ImageFit, ListItem, ListView, Lottie, MainAxisAlignment, MenuItem, Motion, Multiselect,
        NotificationCtx, NotificationHost, NotificationItem, NotificationSeverity, OptionGroup,
        OptionItem, Padding, Pagination, PopupMenu, Portal, Presence, ProgressBar, Property,
        PropertyGrid, PropertyMark, PropertyValue, RadioButton, RadioGroup, Reactive, RichText,
        Router, RouterView, Row, ScrollDirection, ScrollHandle, ScrollView, SegmentedButton,
        SelectionMode, Slider, Snackbar, SnackbarPosition, SpinBox, SplitDirection, SplitView,
        Stack, StackFit, Tab, TabBar, TabPosition, TabState, TableColumn, TableView, TextField,
        TextSpan, Time, TimePicker, Toggle, ToolButton, Toolbar, Tooltip, TooltipPosition,
        TopAppBar, TransformOrigin, TreeNode, TreeView,
    };
}
