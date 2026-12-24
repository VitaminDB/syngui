//! Общие мелочи: запуск команд с выводом строки, поиск программ и путей.

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Заголовок шага: `==> текст`.
pub fn step(msg: impl AsRef<str>) {
    eprintln!("\x1b[1;34m==>\x1b[0m \x1b[1m{}\x1b[0m", msg.as_ref());
}

pub fn note(msg: impl AsRef<str>) {
    eprintln!("    {}", msg.as_ref());
}

pub fn warn(msg: impl AsRef<str>) {
    eprintln!("\x1b[1;33mвнимание:\x1b[0m {}", msg.as_ref());
}

/// Показать команду (как в shell) — для `--verbose` и сообщений об ошибке.
pub fn show(c: &Command) -> String {
    let mut s = String::new();
    for (k, v) in c.get_envs() {
        if let Some(v) = v {
            let k = k.to_string_lossy();
            if k.contains("PASSWORD") {
                continue;
            }
            s.push_str(&format!("{}={} ", k, quote(&v.to_string_lossy())));
        }
    }
    s.push_str(&quote(&c.get_program().to_string_lossy()));
    for a in c.get_args() {
        s.push(' ');
        s.push_str(&quote(&a.to_string_lossy()));
    }
    s
}

fn quote(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./=:,+@%".contains(c))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

pub fn verbose() -> bool {
    std::env::var_os("SYNGUI_VERBOSE").is_some()
}

/// Запустить и дождаться; ненулевой код — ошибка с текстом команды.
pub fn run(mut c: Command) -> Result<()> {
    if verbose() {
        note(format!("$ {}", show(&c)));
    }
    let st = c
        .status()
        .with_context(|| format!("не запускается: {}", c.get_program().to_string_lossy()))?;
    if !st.success() {
        bail!("команда завершилась с ошибкой ({st}):\n  {}", show(&c));
    }
    Ok(())
}

/// Запустить и забрать stdout (stderr — на экран).
pub fn capture(mut c: Command) -> Result<String> {
    if verbose() {
        note(format!("$ {}", show(&c)));
    }
    let out = c
        .stderr(std::process::Stdio::inherit())
        .output()
        .with_context(|| format!("не запускается: {}", c.get_program().to_string_lossy()))?;
    if !out.status.success() {
        bail!(
            "команда завершилась с ошибкой ({}):\n  {}",
            out.status,
            show(&c)
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Программа в PATH.
pub fn which(name: &str) -> Option<PathBuf> {
    if name.contains('/') {
        let p = PathBuf::from(name);
        return p.is_file().then_some(p);
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// `~/…` → домашний каталог.
pub fn expand(p: &str) -> PathBuf {
    if let Some(rest) = p.strip_prefix("~/") {
        home().join(rest)
    } else if p == "~" {
        home()
    } else {
        PathBuf::from(p)
    }
}

/// Последний по версии подкаталог (`build-tools/35.0.0`, `ndk/27.1…`).
pub fn latest_subdir(dir: &Path) -> Option<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    v.sort_by(|a, b| {
        version_cmp(
            &a.file_name().unwrap().to_string_lossy(),
            &b.file_name().unwrap().to_string_lossy(),
        )
    });
    v.pop()
}

/// Сравнение строк версий по числовым частям (`9.0` < `10.0`).
pub fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let parts = |s: &str| -> Vec<u64> {
        s.split(|c: char| !c.is_ascii_digit())
            .filter(|p| !p.is_empty())
            .map(|p| p.parse().unwrap_or(0))
            .collect()
    };
    parts(a).cmp(&parts(b))
}

pub fn write(path: &Path, data: impl AsRef<[u8]>) -> Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).with_context(|| format!("mkdir {}", d.display()))?;
    }
    std::fs::write(path, data).with_context(|| format!("запись {}", path.display()))
}

/// Записать, только если содержимое изменилось (не трогать mtime — gradle и cargo не пересобирают зря).
pub fn write_if_changed(path: &Path, data: impl AsRef<[u8]>) -> Result<()> {
    if std::fs::read(path).ok().as_deref() == Some(data.as_ref()) {
        return Ok(());
    }
    write(path, data)
}

pub fn copy(from: &Path, to: &Path) -> Result<()> {
    if let Some(d) = to.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::copy(from, to)
        .with_context(|| format!("копирование {} → {}", from.display(), to.display()))?;
    Ok(())
}

/// Скопировать дерево каталогов (поверх существующего).
pub fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    for e in std::fs::read_dir(from).with_context(|| format!("чтение {}", from.display()))? {
        let e = e?;
        let dst = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_tree(&e.path(), &dst)?;
        } else {
            let data = std::fs::read(e.path())?;
            write_if_changed(&dst, data)?;
        }
    }
    Ok(())
}

/// sha256 файла рядом: `<файл>.sha256` в формате sha256sum.
pub fn sha256_file(path: &Path) -> Result<String> {
    let dir = path.parent().unwrap();
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    let mut c = Command::new("sha256sum");
    c.current_dir(dir).arg(&name);
    let line = capture(c)?;
    write(&dir.join(format!("{name}.sha256")), &line)?;
    Ok(line
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_string())
}

/// Экранирование для XML-атрибутов и текста.
pub fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Строка для bash в одинарных кавычках.
pub fn sh(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

const OWN_GIT: &str = "git+https://github.com/VitaminDB/";

/// Свои фреймворки (git-зависимости с `github.com/VitaminDB/`: syngui, synaptix…) всегда берутся
/// последними: `Cargo.lock` закрепляет коммит git-зависимости и сам его не двигает, поэтому перед
/// сборкой — `cargo update <их крейты>`. Отключить: `SYNGUI_NO_UPDATE=1`. Нет сети — предупреждение,
/// сборка идёт с закреплёнными коммитами.
pub fn update_own_deps(manifest: Option<&Path>) {
    if std::env::var_os("SYNGUI_NO_UPDATE").is_some() {
        return;
    }
    let mut c = Command::new("cargo");
    c.args(["locate-project", "--workspace", "--message-format", "plain"]);
    if let Some(m) = manifest {
        c.arg("--manifest-path").arg(m);
    }
    let Ok(out) = c.stderr(std::process::Stdio::null()).output() else {
        return;
    };
    if !out.status.success() {
        return;
    }
    let ws_manifest = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    let Some(root) = ws_manifest.parent() else {
        return;
    };
    let Ok(lock) = std::fs::read_to_string(root.join("Cargo.lock")) else {
        return;
    };
    let names = own_git_crates(&lock);
    if names.is_empty() {
        return;
    }
    step(format!("свои фреймворки — последние коммиты: cargo update {}", names.join(" ")));
    let mut c = Command::new("cargo");
    c.arg("update").arg("--manifest-path").arg(&ws_manifest).args(&names);
    match c.status() {
        Ok(s) if s.success() => keep_other_versions(&ws_manifest, &root.join("Cargo.lock"), &lock),
        _ => warn("cargo update не удался (нет сети?) — сборка с закреплёнными в Cargo.lock коммитами"),
    }
}

/// `cargo update <свой крейт>` заодно пересматривает зависимости, которым годятся две версии из
/// `Cargo.lock` (windows-sys 0.60 и 0.61), и при каждом запуске переключает их туда-обратно. Поэтому
/// берётся прежний файл, в нём сдвигаются только коммиты своих фреймворков, остальное дорешивает cargo.
fn keep_other_versions(ws_manifest: &Path, path: &Path, before: &str) {
    let Ok(after) = std::fs::read_to_string(path) else {
        return;
    };
    let moved = with_own_commits(before, &after);
    if moved == after || std::fs::write(path, &moved).is_err() {
        return;
    }
    let mut c = Command::new("cargo");
    c.args(["metadata", "--format-version", "1", "--manifest-path"]).arg(ws_manifest);
    c.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    let solved = moved == before || c.status().is_ok_and(|s| s.success());
    let kept = std::fs::read_to_string(path).is_ok_and(|now| own_commits(&now) == own_commits(&after));
    if !(solved && kept) {
        let _ = std::fs::write(path, &after);
    }
}

/// Источники своих фреймворков в `Cargo.lock`: адрес без коммита → коммит.
fn own_commits(lock: &str) -> std::collections::BTreeMap<&str, &str> {
    lock.lines()
        .filter_map(|l| l.strip_prefix("source = \"")?.strip_suffix('"')?.split_once('#'))
        .filter(|(url, _)| url.starts_with(OWN_GIT))
        .collect()
}

fn with_own_commits(before: &str, after: &str) -> String {
    let new = own_commits(after);
    own_commits(before).iter().fold(before.to_string(), |text, (url, old)| match new.get(url) {
        Some(rev) => text.replace(&format!("{url}#{old}"), &format!("{url}#{rev}")),
        None => text,
    })
}

/// Имена крейтов из `Cargo.lock`, взятых из git-репозиториев `github.com/VitaminDB/`.
fn own_git_crates(lock: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for block in lock.split("[[package]]") {
        let field = |k: &str| {
            block.lines().find_map(|l| {
                l.strip_prefix(k)
                    .and_then(|r| r.trim().strip_prefix('='))
                    .map(|v| v.trim().trim_matches('"').to_string())
            })
        };
        let (Some(name), Some(src)) = (field("name"), field("source")) else {
            continue;
        };
        if src.starts_with(OWN_GIT) && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_own_commits_move_in_the_lock() {
        let lock = |rev: &str, win: &str| {
            format!("name = \"syngui\"\nsource = \"git+https://github.com/VitaminDB/syngui?branch=master#{rev}\"\nname = \"errno\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n \"windows-sys {win}\",\n")
        };
        let moved = super::with_own_commits(&lock("aaa", "0.61.2"), &lock("bbb", "0.60.2"));
        assert_eq!(moved, lock("bbb", "0.61.2"));
        assert_eq!(super::with_own_commits(&moved, &lock("bbb", "0.60.2")), moved);
    }

    #[test]
    fn own_git_crates_only_vitamindb_git() {
        let lock = r#"
[[package]]
name = "syngui"
version = "0.1.0"
source = "git+https://github.com/VitaminDB/syngui#d01057ad"

[[package]]
name = "mss-lang"
version = "0.1.0"
source = "git+https://github.com/VitaminDB/syngui#d01057ad"

[[package]]
name = "serde"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "local"
version = "0.1.0"
"#;
        assert_eq!(super::own_git_crates(lock), vec!["syngui", "mss-lang"]);
    }
}
