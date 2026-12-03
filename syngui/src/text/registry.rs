//! Шрифты приложения из байтов, под именем семейства: `font-family` в MSS
//! выбирает их на любой платформе, в том числе на Android, где системных
//! шрифтов кроме Roboto нет. Реестр общий для процесса — его видят атласы
//! всех окон и снимки [`crate::shot`].
//!
//! ```ignore
//! syngui::text::register_font("Caveat", include_bytes!("../assets/Caveat-VF.ttf"));
//! // MSS: .title { font-family: "Caveat"; font-weight: 700; }
//! ```
//!
//! Под одним именем можно зарегистрировать несколько файлов (обычный,
//! жирный…): начертание выбирается по насыщенности из таблицы OS/2.
//! Переменный шрифт (ось `wght`) даёт любую насыщенность из одного файла.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

static FONTS: Mutex<Option<HashMap<String, Vec<Arc<[u8]>>>>> = Mutex::new(None);
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Зарегистрировать шрифт (TTF/OTF, в том числе переменный) под именем
/// семейства. Повторный вызов с тем же файлом ничего не меняет.
pub fn register_font(family: &str, data: impl Into<Arc<[u8]>>) {
    let data: Arc<[u8]> = data.into();
    if swash::FontRef::from_index(&data, 0).is_none() {
        log::warn!("register_font({family:?}): не шрифт ({} байт)", data.len());
        return;
    }
    let mut map = FONTS.lock().unwrap_or_else(|e| e.into_inner());
    let list = map
        .get_or_insert_with(HashMap::new)
        .entry(key(family))
        .or_default();
    if list.iter().any(|d| d[..] == data[..]) {
        return;
    }
    list.push(data);
    GENERATION.fetch_add(1, Ordering::SeqCst);
}

/// Прочитать шрифт из файла и зарегистрировать.
pub fn register_font_file(family: &str, path: impl AsRef<std::path::Path>) -> std::io::Result<()> {
    let data = std::fs::read(path)?;
    register_font(family, data);
    Ok(())
}

/// Файлы семейства (пусто — не регистрировалось).
pub(crate) fn family_fonts(family: &str) -> Vec<Arc<[u8]>> {
    FONTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|m| m.get(&key(family)).cloned())
        .unwrap_or_default()
}

/// Растёт при каждой регистрации: атлас сбрасывает «не найдено» по семействам.
pub(crate) fn generation() -> u64 {
    GENERATION.load(Ordering::SeqCst)
}

fn key(family: &str) -> String {
    family
        .trim()
        .trim_matches(['"', '\''])
        .trim()
        .to_lowercase()
}

/// Насыщенность начертания по OS/2 и есть ли ось `wght`.
pub(crate) fn face_weight(data: &[u8]) -> (u16, bool) {
    match swash::FontRef::from_index(data, 0) {
        Some(f) => {
            let variable = f
                .variations()
                .any(|v| v.tag() == swash::tag_from_bytes(b"wght"));
            (f.attributes().weight().0, variable)
        }
        None => (400, false),
    }
}

/// Имя семейства из таблицы name шрифта: типографское (16), иначе обычное
/// (1); английское, если есть. Для библиотек шрифтов, где имя файла не
/// совпадает с семейством.
pub fn font_family_name(data: &[u8]) -> Option<String> {
    let f = swash::FontRef::from_index(data, 0)?;
    let pick = |id: swash::StringId| {
        let mut any = None;
        for s in f.localized_strings().filter(|s| s.id() == id) {
            let t: String = s.chars().collect();
            let t = t.trim().to_string();
            if t.is_empty() {
                continue;
            }
            if s.language().starts_with("en") || s.language().is_empty() {
                return Some(t);
            }
            any.get_or_insert(t);
        }
        any
    };
    pick(swash::StringId::TypographicFamily).or_else(|| pick(swash::StringId::Family))
}

/// Прочитать файл шрифта и зарегистрировать под его собственным семейством;
/// вернуть это имя (для `font-family`).
pub fn register_font_file_auto(path: impl AsRef<std::path::Path>) -> std::io::Result<Option<String>> {
    let data = std::fs::read(path)?;
    let Some(name) = font_family_name(&data) else { return Ok(None) };
    register_font(&name, data);
    Ok(Some(name))
}

/// Все ли буквы `text` (кроме пробелов) есть хотя бы в одном файле
/// зарегистрированного семейства — иначе их нарисует запасной шрифт.
/// Незарегистрированное семейство — `false`.
pub fn family_covers(family: &str, text: &str) -> bool {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    let files = family_fonts(family);
    if files.is_empty() {
        return false;
    }
    // Ответ зависит от набора файлов семейства: кэш по (семейство, число файлов,
    // текст) — вызывается из построения виджетов на каждой перерисовке.
    static CACHE: OnceLock<Mutex<HashMap<(String, usize, String), bool>>> = OnceLock::new();
    let key = (family.to_string(), files.len(), text.to_string());
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(&v) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return v;
    }
    let maps: Vec<swash::FontRef> = files.iter().filter_map(|d| swash::FontRef::from_index(d, 0)).collect();
    let mut ctx = swash::scale::ScaleContext::new();
    let mut seen = std::collections::HashSet::new();
    let v = text.chars().filter(|c| !c.is_whitespace() && seen.insert(*c)).all(|c| maps.iter().any(|f| glyph_has_ink(&mut ctx, *f, c)));
    cache.lock().unwrap_or_else(|e| e.into_inner()).insert(key, v);
    v
}

/// Есть ли у буквы видимый глиф: в таблице символов и с непустым контуром или
/// картинкой (у части шрифтов кириллица заведена пустыми глифами — текст
/// выходит невидимым).
fn glyph_has_ink(ctx: &mut swash::scale::ScaleContext, f: swash::FontRef, c: char) -> bool {
    let gid = f.charmap().map(c);
    if gid == 0 {
        return false;
    }
    let mut sc = ctx.builder(f).size(32.0).build();
    if let Some(o) = sc.scale_outline(gid) {
        return !o.points().is_empty();
    }
    // цветные/растровые шрифты — по картинке
    swash::scale::Render::new(&[swash::scale::Source::ColorBitmap(swash::scale::StrikeWith::BestFit), swash::scale::Source::Bitmap(swash::scale::StrikeWith::BestFit)])
        .render(&mut sc, gid)
        .is_some_and(|img| img.placement.width > 0 && img.placement.height > 0)
}
