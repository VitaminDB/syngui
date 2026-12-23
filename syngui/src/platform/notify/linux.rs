//! `org.freedesktop.Notifications`: команды — в одном потоке, сигналы
//! (щелчок, закрытие) — в другом, на одном соединении.

use std::collections::HashMap;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, MutexGuard};

use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::Value;

use super::{opened, App, Command, Notice, OnOpen, Urgency};

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const SYSTEM_TIMEOUT: i32 = -1;
const NEVER: i32 = 0;

struct Shown {
    id: u32,
    on_open: OnOpen,
}

type Board = Arc<Mutex<HashMap<String, Shown>>>;

fn lock(board: &Board) -> MutexGuard<'_, HashMap<String, Shown>> {
    board.lock().unwrap_or_else(|e| e.into_inner())
}

fn spawn(name: &str, work: impl FnOnce() -> zbus::Result<()> + Send + 'static) -> bool {
    let run = move || {
        if let Err(e) = work() {
            log::warn!("уведомления: {e}");
        }
    };
    std::thread::Builder::new()
        .name(name.into())
        .spawn(run)
        .is_ok()
}

pub fn start(app: App) -> Option<Sender<Command>> {
    let (commands, queue) = channel::<Command>();
    let started = spawn("syngui-notify", move || {
        let conn = Connection::session()?;
        let proxy = Proxy::new(&conn, NAME, PATH, NAME)?;
        let board = Board::default();
        let (listened, signals) = (board.clone(), proxy.clone());
        let (ready, wait) = channel();
        spawn("syngui-notify-signals", move || {
            let stream = signals.receive_all_signals()?;
            let _ = ready.send(());
            for message in stream {
                listen(&listened, &message);
            }
            Ok(())
        });
        let _ = wait.recv();
        for command in queue {
            let done = match command {
                Command::Show(notice, on_open) => show(&proxy, &app, &board, notice, on_open),
                Command::Withdraw(tag) => match lock(&board).remove(&tag) {
                    Some(shown) => proxy.call("CloseNotification", &(shown.id,)),
                    None => Ok(()),
                },
            };
            if let Err(e) = done {
                log::warn!("уведомления: {e}");
            }
        }
        Ok(())
    });
    started.then_some(commands)
}

/// Тело уведомления — разметка: `<`, `>` и `&` из данных её ломают.
fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn show(
    proxy: &Proxy<'_>,
    app: &App,
    board: &Board,
    notice: Notice,
    on_open: OnOpen,
) -> zbus::Result<()> {
    let urgency: u8 = match notice.urgency {
        Urgency::Low => 0,
        Urgency::Normal => 1,
        Urgency::Critical => 2,
    };
    let timeout = match notice.urgency {
        Urgency::Critical => NEVER,
        Urgency::Low | Urgency::Normal => SYSTEM_TIMEOUT,
    };
    let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
    hints.insert("urgency", Value::from(urgency));
    if !app.desktop_entry.is_empty() {
        hints.insert("desktop-entry", Value::from(app.desktop_entry.as_str()));
    }
    if notice.silent {
        hints.insert("suppress-sound", Value::from(true));
    }
    let actions = ["default", app.open_label.as_str()];
    let mut board = lock(board);
    let replaced = board.get(&notice.tag).map_or(0, |shown| shown.id);
    let id: u32 = proxy.call(
        "Notify",
        &(
            app.name.as_str(),
            replaced,
            app.desktop_entry.as_str(),
            notice.title.as_str(),
            escaped(&notice.text),
            &actions[..],
            hints,
            timeout,
        ),
    )?;
    board.insert(notice.tag, Shown { id, on_open });
    Ok(())
}

fn listen(board: &Board, message: &zbus::Message) {
    let header = message.header();
    let Some(member) = header.member() else {
        return;
    };
    match member.as_str() {
        "ActionInvoked" => {
            let Ok((id, _)) = message.body().deserialize::<(u32, String)>() else {
                return;
            };
            if let Some(shown) = lock(board).values().find(|shown| shown.id == id) {
                opened(&shown.on_open);
            }
        }
        "NotificationClosed" => {
            if let Ok((id, _)) = message.body().deserialize::<(u32, u32)>() {
                lock(board).retain(|_, shown| shown.id != id);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn data_does_not_become_markup() {
        assert_eq!(super::escaped("T1 < 5 & <b>"), "T1 &lt; 5 &amp; &lt;b&gt;");
    }
}
