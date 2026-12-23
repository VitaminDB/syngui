//! Уведомления через канал с высокой важностью: звук и всплытие задаёт
//! система. Щелчок открывает программу.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::mpsc::{channel, Sender};

use super::{App, Command, Urgency};
use crate::app::notification::{
    cancel, create_channel, has_permission, request_permission, ChannelImportance,
    NotificationBuilder, NotificationPriority,
};

const LOUD: &str = "syngui-notify";
const QUIET: &str = "syngui-notify-quiet";

fn id(tag: &str) -> i32 {
    let mut hasher = DefaultHasher::new();
    tag.hash(&mut hasher);
    hasher.finish() as i32
}

pub fn start(app: App) -> Option<Sender<Command>> {
    let (commands, queue) = channel::<Command>();
    let work = move || {
        create_channel(LOUD, &app.name, "", ChannelImportance::High);
        create_channel(QUIET, &app.name, "", ChannelImportance::Low);
        if !has_permission() {
            request_permission();
        }
        for command in queue {
            match command {
                Command::Show(notice, _) => {
                    let quiet = notice.silent || notice.urgency == Urgency::Low;
                    let priority = match notice.urgency {
                        Urgency::Low => NotificationPriority::Low,
                        Urgency::Normal => NotificationPriority::High,
                        Urgency::Critical => NotificationPriority::Max,
                    };
                    let channel = if quiet { QUIET } else { LOUD };
                    NotificationBuilder::new(id(&notice.tag), channel, &notice.title, &notice.text)
                        .big_text(&notice.text)
                        .priority(priority)
                        .post();
                }
                Command::Withdraw(tag) => cancel(id(&tag)),
            }
        }
    };
    std::thread::Builder::new()
        .name("syngui-notify".into())
        .spawn(work)
        .ok()
        .map(|_| commands)
}
