use std::path::PathBuf;
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFilter {
    pub name: String,
    pub patterns: Vec<String>,
}

impl FileFilter {
    pub fn new(name: impl Into<String>, patterns: &[&str]) -> Self {
        Self {
            name: name.into(),
            patterns: patterns.iter().map(|s| (*s).to_string()).collect(),
        }
    }
}

#[derive(Clone)]
enum DialogMode {
    Open,
    Save(String),
}

pub fn pick_file(
    title: impl Into<String>,
    filters: Vec<FileFilter>,
    on_done: impl FnOnce(Result<Option<PathBuf>, String>) + Send + 'static,
) {
    spawn_dialog(DialogMode::Open, title.into(), filters, on_done);
}

pub fn pick_save_file(
    title: impl Into<String>,
    default_name: impl Into<String>,
    filters: Vec<FileFilter>,
    on_done: impl FnOnce(Result<Option<PathBuf>, String>) + Send + 'static,
) {
    spawn_dialog(DialogMode::Save(default_name.into()), title.into(), filters, on_done);
}

fn spawn_dialog(
    mode: DialogMode,
    title: String,
    filters: Vec<FileFilter>,
    on_done: impl FnOnce(Result<Option<PathBuf>, String>) + Send + 'static,
) {
    let _ = std::thread::Builder::new()
        .name("syngui-file-dialog".into())
        .spawn(move || {
            let res = run_dialog_blocking(&mode, &title, &filters);
            crate::async_runtime::run_on_main_thread(move || on_done(res));
        });
}

#[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
fn run_dialog_blocking(
    mode: &DialogMode,
    title: &str,
    filters: &[FileFilter],
) -> Result<Option<PathBuf>, String> {
    #[cfg(feature = "portal")]
    match portal_choose(mode, title, filters) {
        Ok(p) => return Ok(p),
        Err(e) => log::info!("[syngui] FileChooser portal unavailable ({e}), using fallback"),
    }
    cli_dialog_fallback(mode, title, filters)
}

#[cfg(not(all(target_os = "linux", not(target_arch = "wasm32"))))]
fn run_dialog_blocking(
    _mode: &DialogMode,
    _title: &str,
    _filters: &[FileFilter],
) -> Result<Option<PathBuf>, String> {
    Err("диалог файлов не поддерживается на этой платформе".into())
}

#[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
fn has_cmd(name: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(name).is_file()))
}

#[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
fn cli_dialog_fallback(
    mode: &DialogMode,
    title: &str,
    filters: &[FileFilter],
) -> Result<Option<PathBuf>, String> {
    let kde = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.contains("KDE"));
    let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
    let mut cmd = if has_cmd("kdialog") && (kde || !has_cmd("zenity")) {
        let mut c = Command::new("kdialog");
        c.arg("--title").arg(title);
        match mode {
            DialogMode::Open => {
                c.arg("--getopenfilename").arg(&home);
            }
            DialogMode::Save(name) => {
                let start = if name.contains('/') {
                    name.clone()
                } else {
                    format!("{home}/{name}")
                };
                c.arg("--getsavefilename").arg(start);
            }
        }
        if !filters.is_empty() {
            let spec: Vec<String> = filters
                .iter()
                .map(|f| format!("{} ({})", f.name, f.patterns.join(" ")))
                .collect();
            c.arg(spec.join("\n"));
        }
        c
    } else if has_cmd("zenity") {
        let mut c = Command::new("zenity");
        c.arg("--file-selection").arg(format!("--title={title}"));
        if let DialogMode::Save(name) = mode {
            c.arg("--save").arg("--confirm-overwrite");
            if !name.is_empty() {
                c.arg(format!("--filename={name}"));
            }
        }
        for f in filters {
            c.arg(format!("--file-filter={} | {}", f.name, f.patterns.join(" ")));
        }
        c
    } else {
        return Err("нет диалога выбора файла: ни портала, ни kdialog/zenity".into());
    };
    let out = cmd
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("диалог файла: {e}"))?;
    if !out.status.success() {
        return Ok(None);
    }
    let path = String::from_utf8_lossy(&out.stdout)
        .trim_end_matches('\n')
        .to_string();
    Ok((!path.is_empty()).then(|| PathBuf::from(path)))
}

#[cfg(all(target_os = "linux", not(target_arch = "wasm32"), feature = "portal"))]
fn portal_choose(
    mode: &DialogMode,
    title: &str,
    filters: &[FileFilter],
) -> Result<Option<PathBuf>, String> {
    use std::collections::HashMap;
    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

    const DEST: &str = "org.freedesktop.portal.Desktop";
    const PATH: &str = "/org/freedesktop/portal/desktop";

    static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1000);
    let token = format!(
        "syngui_fp_{}_{}",
        std::process::id(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );

    let conn = Connection::session().map_err(|e| e.to_string())?;
    let sender = conn
        .unique_name()
        .ok_or("нет имени на шине")?
        .as_str()
        .trim_start_matches(':')
        .replace('.', "_");
    let expected = format!("{PATH}/request/{sender}/{token}");
    let req = Proxy::new(&conn, DEST, expected.as_str(), "org.freedesktop.portal.Request")
        .map_err(|e| e.to_string())?;
    let mut signals = req.receive_signal("Response").map_err(|e| e.to_string())?;

    let portal_filters: Vec<(String, Vec<(u32, String)>)> = filters
        .iter()
        .filter(|f| !f.patterns.is_empty())
        .map(|f| (f.name.clone(), f.patterns.iter().map(|p| (0u32, p.clone())).collect()))
        .collect();

    let mut options: HashMap<&str, Value<'_>> = HashMap::new();
    options.insert("handle_token", Value::from(token.as_str()));
    options.insert("modal", Value::from(true));
    let method = match mode {
        DialogMode::Open => {
            options.insert("multiple", Value::from(false));
            "OpenFile"
        }
        DialogMode::Save(name) => {
            if !name.is_empty() {
                options.insert("current_name", Value::from(name.as_str()));
            }
            "SaveFile"
        }
    };
    if !portal_filters.is_empty() {
        options.insert("current_filter", Value::from(portal_filters[0].clone()));
        options.insert("filters", Value::from(portal_filters));
    }

    let proxy = Proxy::new(&conn, DEST, PATH, "org.freedesktop.portal.FileChooser")
        .map_err(|e| e.to_string())?;
    let handle: OwnedObjectPath = proxy
        .call(method, &("", title, options))
        .map_err(|e| e.to_string())?;
    let msg = if handle.as_str() == expected {
        signals.next()
    } else {
        Proxy::new(&conn, DEST, handle.as_str(), "org.freedesktop.portal.Request")
            .map_err(|e| e.to_string())?
            .receive_signal("Response")
            .map_err(|e| e.to_string())?
            .next()
    }
    .ok_or("портал закрыл соединение")?;

    let (code, results): (u32, HashMap<String, OwnedValue>) =
        msg.body().deserialize().map_err(|e| e.to_string())?;
    match code {
        0 => {}
        1 => return Ok(None),
        n => return Err(format!("портал FileChooser: ответ {n}")),
    }
    let uris: Vec<String> = results
        .get("uris")
        .and_then(|v| Vec::<String>::try_from(v.try_clone().ok()?).ok())
        .unwrap_or_default();
    let Some(uri) = uris.first() else {
        return Ok(None);
    };
    let rest = uri
        .strip_prefix("file://")
        .map(|s| s.strip_prefix("localhost").unwrap_or(s))
        .ok_or_else(|| format!("портал вернул не file-URI: {uri}"))?;
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    use std::os::unix::ffi::OsStringExt;
    Ok(Some(PathBuf::from(std::ffi::OsString::from_vec(out))))
}
