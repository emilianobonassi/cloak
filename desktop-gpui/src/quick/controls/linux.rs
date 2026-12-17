use super::{Entry, Event, Receiver, Sender, Summary};
use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut, Shortcut};
use ksni::{Icon, MenuItem, ToolTip, TrayMethods, menu::StandardItem};
use smol::stream::StreamExt;
use std::{future::pending, pin::Pin};

struct Tray {
    summary: Summary,
    events: Sender<Event>,
    icon: Icon,
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "sh.regents.cloak.dev.t".into()
    }

    fn title(&self) -> String {
        "Cloak Dev T".into()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        vec![self.icon.clone()]
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: self.title(),
            description: self.summary.privacy.to_owned(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _: i32, _: i32) {
        let _ = self.events.try_send(Event::new("home", ""));
    }

    fn secondary_activate(&mut self, _: i32, _: i32) {
        let _ = self.events.try_send(Event::new("quick", ""));
    }

    fn watcher_offline(&self, _: ksni::OfflineReason) -> bool {
        let _ = self.events.try_send(Event::new("trayMissing", ""));
        true
    }

    fn watcher_online(&self) {
        let _ = self.events.try_send(Event::new("trayReady", ""));
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        self.summary
            .entries()
            .into_iter()
            .map(|entry| match entry {
                Entry::Divider => MenuItem::Separator,
                Entry::Item(label, event) => StandardItem {
                    label,
                    enabled: event.is_some(),
                    activate: Box::new(move |tray: &mut Tray| {
                        if let Some(event) = &event {
                            let _ = tray.events.try_send(event.clone());
                        }
                    }),
                    ..Default::default()
                }
                .into(),
            })
            .collect()
    }
}

async fn open_tray(summary: Summary, events: Sender<Event>) -> anyhow::Result<ksni::Handle<Tray>> {
    let bytes = include_bytes!("../../../../windows/src-tauri/icons/32x32.png");
    let mut png = image::load_from_memory(bytes)?.into_rgba8();
    // StatusNotifierItem requires network-order ARGB pixels.
    for pixel in png.pixels_mut() {
        pixel.0.rotate_right(1);
    }
    let icon = Icon {
        width: png.width() as i32,
        height: png.height() as i32,
        data: png.into_raw(),
    };
    Ok(Tray {
        summary,
        events,
        icon,
    }
    .spawn()
    .await?)
}

fn assigned(rows: &[Shortcut], id: &str) -> Option<String> {
    rows.iter()
        .find(|row| row.id() == id)
        .map(|row| row.trigger_description().trim().to_owned())
        .filter(|key| !key.is_empty())
}

// Each opt-in request owns a portal connection. Replacing the request drops the
// session, including a pending dialog. An unavailable portal leaves in-app keys intact.
async fn portal(summary: &Summary, events: &Sender<Event>) -> anyhow::Result<()> {
    let mut shortcuts = Vec::new();
    if summary.key != "none" {
        let preferred = match summary.key {
            "commandShiftK" => "CTRL+SHIFT+k",
            "optionSpace" => "ALT+space",
            _ => "CTRL+ALT+k",
        };
        shortcuts
            .push(NewShortcut::new("quick", "Open Cloak Quick Bar").preferred_trigger(preferred));
    }
    if summary.wheel {
        shortcuts.push(
            NewShortcut::new("wheel", "Open Cloak Apps Wheel").preferred_trigger("ALT+SHIFT+space"),
        );
    }
    if shortcuts.is_empty() {
        return Ok(());
    }

    let bus = ashpd::zbus::Connection::session().await?;
    // An abruptly closed portal cannot send Session.Closed. Drop any
    // assigned shortcuts when its bus name is replaced or disappears.
    let watcher = ashpd::zbus::fdo::DBusProxy::new(&bus).await?;
    let mut owner = watcher
        .receive_name_owner_changed_with_args(&[(0, "org.freedesktop.portal.Desktop")])
        .await?;
    let keys = GlobalShortcuts::with_connection(bus.clone()).await?;
    let session = keys.create_session(Default::default()).await?;
    let id = serde_json::to_value(&session)?;
    let mut activated = keys.receive_activated().await?;
    let mut deactivated = keys.receive_deactivated().await?;
    let mut changed = keys.receive_shortcuts_changed().await?;
    let mut closed = session.receive_closed().await?;
    let assigned_keys = |rows: &[Shortcut]| {
        summary.confirm(events, assigned(rows, "quick"), assigned(rows, "wheel"));
    };
    let response = keys
        .bind_shortcuts(&session, &shortcuts, None, Default::default())
        .await?
        .response()?;
    assigned_keys(response.shortcuts());
    loop {
        tokio::select! {
            event = activated.next() => {
                let Some(event) = event else { break; };
                if id != event.session_handle().as_str() { continue; }
                match event.shortcut_id() {
                    "quick" if summary.key != "none" => {let _ = events.try_send(summary.shortcut("quick"));}
                    "wheel" if summary.wheel => {let _ = events.try_send(summary.shortcut("wheel"));}
                    _ => {}
                }
            },
            event = deactivated.next() => {
                let Some(event) = event else { break; };
                if summary.wheel && id == event.session_handle().as_str() && event.shortcut_id() == "wheel" {
                    let _ = events.try_send(summary.shortcut("wheelUp"));
                }
            },
            event = changed.next() => {
                let Some(event) = event else { break; };
                if id == event.session_handle().as_str() { assigned_keys(event.shortcuts()); }
            },
            change = owner.next() => {
                let Some(change) = change else { break; };
                if change.args()?.old_owner.is_some() { break; }
            },
            _ = closed.next() => break,
        }
    }
    Ok(())
}

pub(super) async fn run(input: Receiver<Summary>, events: Sender<Event>) {
    let mut tray: Option<ksni::Handle<Tray>> = None;
    let mut requested_tray = None;
    let mut requested_keys = None;
    let mut binding: Pin<Box<dyn Future<Output = ()> + Send>> = Box::pin(pending());
    loop {
        let next = tokio::select! {
            next = input.recv() => match next { Ok(summary) => summary, Err(_) => break },
            _ = &mut binding => {
                binding = Box::pin(pending());
                continue;
            }
        };
        if requested_keys != Some(next.keys()) {
            requested_keys = Some(next.keys());
            let (request, tx) = (next.clone(), events.clone());
            binding = Box::pin(async move {
                let _ = portal(&request, &tx).await;
                request.confirm(&tx, None, None);
            });
        }
        let request = (next.menu, next.attempt);
        if requested_tray != Some(request) {
            requested_tray = Some(request);
            if let Some(old) = tray.take() {
                old.shutdown().await;
            }
            if next.menu {
                tray = open_tray(next, events.clone()).await.ok();
                let result = if tray.is_some() {
                    "trayReady"
                } else {
                    "trayMissing"
                };
                let _ = events.try_send(Event::new(result, ""));
            }
        } else if let Some(handle) = &tray {
            if handle.update(|item| item.summary = next).await.is_none() {
                tray = None;
                let _ = events.try_send(Event::new("trayMissing", ""));
            }
        }
    }
    if let Some(old) = tray {
        old.shutdown().await;
    }
}
