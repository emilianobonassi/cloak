use super::*;
use crate::{Route,chat::Outcome,voice::Audio};
use chrono::{Local,Timelike};
use gpui_kit::component::notification::{Notification,NotificationDelivery};
use std::collections::VecDeque;

// Track in-flight work only. Opening old chats or restoring a library produces no notices.
#[derive(Default,PartialEq)]
struct Active {
    access:bool,
    chats:Vec<(String,String)>,
    models:bool,
    packs:bool,
    voice:bool,
}

impl Active {
    fn snapshot(d:&Desk)->Self{
        Self{
            access:d.apps.access.waiting.iter().any(|r|!r.answer.is_closed()),
            chats:d.chats.stops.keys().filter_map(|id|{
                let turn=d.chats.items.get(id)?.turns.last()?;
                (turn.outcome==Outcome::Working).then(||(id.clone(),turn.id.clone()))
            }).collect(),
            models:d.catalog.active.is_some(),
            packs:d.packs.active.is_some(),
            voice:matches!(&d.audio,Audio::Working(job) if !job.playing&&job.target.is_none()),
        }
    }

    fn finished(&self,d:&Desk,next:&Self)->Vec<Event>{
        let p=&d.prefs;
        let mut events=Vec::new();
        if p.notify_access&&!self.access&&next.access{
            events.push(Event::new("An app requested access",Area::Apps.at("permissions")));
        }
        if p.notify_chats{
            for (id,turn_id) in &self.chats {
                let Some(chat)=d.chats.items.get(id).filter(|c|!c.deleting) else{continue};
                let Some(turn)=chat.turns.iter().rev().find(|t|&t.id==turn_id)else{continue};
                let label=match turn.outcome{
                    Outcome::Complete=>"Chat reply ready",
                    Outcome::Limited=>"Partial chat reply",
                    Outcome::Failed(_)=>"Chat needs attention",
                    Outcome::Stopped|Outcome::Interrupted|Outcome::Working=>continue,
                };
                events.push(Event::new(label,Area::Chat.at(id)));
            }
        }
        if p.notify_assets{
            if self.models && d.catalog.active.is_none()&&d.catalog.report.is_some(){
                events.push(Event::new("Review model task result",Area::Local.at("models")));
            }
            if self.packs && d.packs.active.is_none()&&d.packs.message.is_some(){
                events.push(Event::new("Review offline pack result",Area::Local.at("offline")));
            }
        }
        if self.voice&&p.notify_voice{
            let label=match d.audio{
                Audio::Ready(_)=>"Transcript ready",
                Audio::Failed(_)=>"Voice note needs attention",
                _=>return events,
            };
            events.push(Event::new(label,Area::Local.at("voice")));
        }
        events
    }
}

#[derive(Clone)]
struct Event{
    id:String,
    label:&'static str,
    when:String,
    location:Route,
    sent:Option<Delivery>,
}

impl Event{
    fn new(label:&'static str,location:Route)->Self{
        Self{sent:None,id:crate::chat::fresh(),label,when:Local::now().format("%b %-d · %H:%M").to_string(),location}
    }
    fn available(&self,d:&Desk)->bool{
        match self.location.area{
            Area::Chat=>d.prefs.notify_chats&&d.chats.items.get(&self.location.key).is_some_and(|c|!c.deleting),
            Area::Apps=>d.prefs.notify_access&&d.apps.access.waiting.iter().any(|r|!r.answer.is_closed()),
            Area::Local if self.location.key=="voice"=>d.prefs.notify_voice&&matches!(d.audio,Audio::Ready(_)|Audio::Failed(_)),
            _=>d.prefs.notify_assets
        }
    }
}

#[derive(Clone,Copy)]
enum Delivery{Window(AnyWindowHandle,bool),Tray}

#[derive(Default)]
pub struct Activity{
    active:Active,
    recent:VecDeque<Event>,
    #[cfg(any(target_os="macos",windows))]
    system:Option<&'static str>,
}

fn quiet(p:&Settings)->bool{p.quiet_nights && !(8..22).contains(&Local::now().hour())}

fn banner(text:&'static str,w:&mut Window,cx:&mut App){
    w.push_notification(Notification::info(text).id::<Activity>()
        .delivery(NotificationDelivery::InApp),cx);
}

fn withdraw(items:Vec<(String,Delivery)>,cx:&mut App){
    if items.is_empty(){return;}
    cx.defer(move|cx|for (id,sent) in items{
        match sent{
            Delivery::Window(handle,_)=>{let _=handle.update(cx,|_,w,cx|w.remove_notification1::<Activity>(id,cx));}
            Delivery::Tray=>cx.dismiss_system_notification(&id).detach(),
        }
    });
}

impl Desk{
    pub fn observe_activity(&mut self,cx:&mut Context<Self>){
        let current=Active::snapshot(self);
        let changed=self.activity.active!=current;
        let mut dismissed=Vec::new();
        let mut recent=std::mem::take(&mut self.activity.recent);
        recent.retain_mut(|event|{
            let keep=self.prefs.notify&&event.available(self);
            if (!keep||!self.prefs.desktop_notices&&!matches!(event.sent,Some(Delivery::Window(_,false))))
                && let Some(sent)=event.sent.take(){dismissed.push((event.id.clone(),sent));}
            keep
        });
        if changed&&self.prefs.notify{
            for event in self.activity.active.finished(self,&current){
                if !quiet(&self.prefs){
                    let desk=cx.weak_entity();
                    let event=event.clone();
                    cx.defer(move|cx|if let Some(desk)=desk.upgrade(){deliver(desk,event,cx);});
                }
                recent.push_front(event);
                if recent.len()>8&&let Some(Event{id,sent:Some(sent),..})=recent.pop_back(){dismissed.push((id,sent));}
            }
        }
        self.activity.recent=recent;
        self.activity.active=current;
        withdraw(dismissed,cx);
    }

    fn clear_activity(&mut self,cx:&mut Context<Self>){
        withdraw(self.activity.recent.drain(..).filter_map(|event|Some((event.id,event.sent?))).collect(),cx);
        cx.notify();
    }
}

// Choose a single window for the entire desk. A second window must not
// produce a second desktop banner or redirect an event to a restored copy.
fn deliver(desk:Entity<Desk>,event:Event,cx:&mut App){
    let d=desk.read(cx);
    if !d.activity.recent.iter().any(|e|e.id==event.id)||quiet(&d.prefs){return;}
    let desktop=d.prefs.desktop_notices&&d.copies.parent.is_none();
    let mut destination=None;
    for handle in cx.windows(){
        let Ok(Some((same,main)))=handle.read::<base::Root,_,_>(cx,|root,cx|{
            let entity=root.read(cx).view().clone().downcast::<Workspace>().ok()?;
            let view=entity.read(cx);
            (view.desk==desk).then_some((view.route==event.location,view.surface==crate::WindowRole::Main))
        })else{continue;};
        let active=handle.update(cx,|_,w,_|w.is_window_active()).unwrap_or(false);
        if active&&same{return;}
        let rank=(active,main);
        if destination.is_none_or(|(best,_)|rank>best){destination=Some((rank,handle));}
    }
    let tag=event.id.clone();
    let sent=if let Some(((active,_),target))=destination{
        if !active&&!desktop{return;}
        let kind=if active{NotificationDelivery::InApp}else{NotificationDelivery::System};
        let desk=desk.downgrade();
        target.update(cx,|_,w,cx|{
            let note=Notification::info(event.label).id1::<Activity>(event.id.clone()).delivery(kind)
                .on_click(move|_,_,cx|{
                    if let Some(desk)=desk.upgrade(){
                        let d=desk.read(cx);
                        if d.activity.recent.iter().any(|e|e.id==event.id)&&event.available(d){
                            d.launch(crate::Intent::Visit(Some(event.location.clone())));
                        }
                    }
                });
            w.push_notification(note,cx);
        }).ok().map(|_|Delivery::Window(target,!active))
    }else if desktop{
        // No open window can receive a click while only the tray is running.
        cx.show_system_notification(SystemNotification{tag:event.id.into(),title:crate::APP_NAME.into(),
            body:format!("{}. Open Notifications in Cloak.",event.label).into(),actions:vec![]});
        Some(Delivery::Tray)
    }else{None};
    desk.update(cx,|d,_|if let Some(item)=d.activity.recent.iter_mut().find(|e|e.id==tag){item.sent=sent;});
}

impl Workspace{
    pub(super) fn notification_settings(&self,key:&str,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let prefs=&d.prefs;
        let recent=&d.activity.recent;
        match key{
            "activity"=>panel(cx)
                .when(prefs.notify,|v|v.child(row("Recent notices",match recent.len(){
                        0=>"No notices this session.".into(),1=>"1 notice this session.".into(),n=>format!("{n} notices this session."),
                    },button("notice-history","View").disabled(recent.is_empty())
                        .accessibility_label("View recent notices").on_click(cx.listener(|s,_,w,cx|s.open_setting("notifications","recent",w,cx))),self.narrow,cx))
                    .child(divider(cx)))
                .child(self.toggle("notify","Activity updates","Keep recent notices until you quit. Show a banner when something finishes in another view. Turning this off clears the list.",|s|&mut s.notify,cx))
                .when(prefs.notify,|v|v
                    .child(divider(cx))
                    .when(d.copies.parent.is_none(),|v|v
                        .child(self.permission_row(cx))
                        .child(divider(cx))
                        .child(self.toggle("desktop-notices","Desktop notices","When Cloak is in the background, send a short status to your system. Your computer may ask for permission or show it on the lock screen.",|s|&mut s.desktop_notices,cx))
                        .child(divider(cx)))
                    .child(self.toggle("quiet-nights","Quiet nights","Keep notices in this list without showing banners from 10 pm to 8 am local time.",|s|&mut s.quiet_nights,cx))
                    .child(divider(cx))
                    .child(row("Banner preview","Names, prompts, files and model identifiers stay out of banners.",
                        button("notice-preview","Preview").on_click(cx.listener(|_,_,w,cx|banner("Preview · Chat reply ready",w,cx))),self.narrow,cx))),
            "categories" if prefs.notify =>panel(cx)
                .child(self.toggle("notify-chats","Chat replies","Complete, partial or failed replies. Turning a category off clears its notices.",|s|&mut s.notify_chats,cx))
                .child(divider(cx))
                .child(self.toggle("notify-assets","Models and packs","Download, import and verification results.",|s|&mut s.notify_assets,cx))
                .child(divider(cx))
                .child(self.toggle("notify-voice","Voice notes","Transcripts and recording issues.",|s|&mut s.notify_voice,cx))
                .child(divider(cx))
                .child(self.toggle("notify-access","App permissions","Show when a connected app is waiting. Open Cloak to review access.",|s|&mut s.notify_access,cx)),
            "categories"=>caption("Turn on activity updates to choose categories. Your previous choices are preserved.",cx),
            _ if !prefs.notify=>caption("Activity updates are off. Cloak won’t keep new notices.",cx),
            _ if recent.is_empty()=>caption("No recent notices. Cloak keeps up to eight here until you quit.",cx),
            _=>panel(cx).children(recent.iter().enumerate().map(|(i,event)|{
                v_flex().when(i!=0,|v|v.child(divider(cx)))
                    .child(row(event.label,event.when.clone(),
                        self.link(("open-notice",i),"Open",event.location.clone(),cx)
                            .accessibility_label(format!("Open notice {}. {}. {}",i+1,event.label,event.when)),self.narrow,cx))
            })).child(divider(cx)).child(row("This session","All windows share this list of up to eight notices.",
                button("notices-clear","Clear").on_click(cx.listener(|s,_,_,cx|{
                    s.desk.update(cx,|desk,cx|desk.clear_activity(cx));
                })),self.narrow,cx)),
        }
    }
}
#[cfg(target_os="macos")]
async fn permission()->&'static str{
    use objc2_user_notifications::{UNAuthorizationStatus as Auth,UNNotificationSetting as Setting,UNNotificationSettings,UNUserNotificationCenter};
    if objc2_foundation::NSBundle::mainBundle().bundleIdentifier().is_none(){
        return "Open the Cloak Dev T app bundle to use desktop notices. In-app notices work here.";
    }
    let (tx,rx)=smol::channel::bounded(1);
    let query=block2::RcBlock::new(move |ptr:std::ptr::NonNull<UNNotificationSettings>|{
        // The system owns the settings for the lifetime of this callback.
        let settings=unsafe{ptr.as_ref()};
        let text=match settings.authorizationStatus(){
            Auth::Denied=>"Off. Allow Cloak Dev T in System Settings → Notifications, then check again.",
            Auth::NotDetermined=>"No decision yet. macOS may ask when Cloak first sends a desktop notice.",
            Auth::Provisional=>"Allowed quietly. Change alert options in System Settings → Notifications.",
            Auth::Authorized|Auth::Ephemeral if settings.alertSetting()==Setting::Disabled=>"Allowed, with alerts off. Review System Settings → Notifications.",
            Auth::Authorized|Auth::Ephemeral=>"Allowed. Focus and system settings can still silence banners.",
            _=>"Check System Settings → Notifications for this app.",
        };
        let _=tx.try_send(text);
    });
    UNUserNotificationCenter::currentNotificationCenter().getNotificationSettingsWithCompletionHandler(&query);
    drop(query);
    smol::future::or(async{rx.recv().await.unwrap_or("Couldn’t read notification settings.")},async{
        smol::Timer::after(std::time::Duration::from_secs(5)).await;"No response from macOS. Check again."
    }).await
}

#[cfg(windows)]
async fn permission()->&'static str{
    use windows::UI::Notifications::{NotificationSetting as Mode,ToastNotificationManager};
    smol::unblock(||match ToastNotificationManager::CreateToastNotifierWithId(&"sh.regents.cloak.dev.t".into()).and_then(|n|n.Setting()){
        Ok(Mode::Enabled)=>"Allowed. Do not disturb can still silence banners.",
        Ok(Mode::DisabledByGroupPolicy|Mode::DisabledByManifest)=>"Unavailable on this installation. In-app notices still work.",
        Ok(_)=>"Off. Allow Cloak Dev T in Settings → System → Notifications, then check again.",
        Err(_)=>"Couldn’t read the setting. Check Settings → System → Notifications.",
    }).await
}

#[cfg(any(target_os="macos",windows))]
impl Desk{
    pub fn check_notices(&mut self,cx:&mut Context<Self>){
        if self.copies.parent.is_some()||self.activity.system==Some("Checking…"){return;}
        self.activity.system=Some("Checking…");
        cx.notify();
        cx.spawn(async move|weak,cx|{
            let status=permission().await;
            let _=weak.update(cx,|d,cx|{d.activity.system=Some(status);cx.notify();});
        }).detach();
    }
}

impl Workspace{
    fn permission_row(&self,cx:&Context<Self>)->Div{
        #[cfg(any(target_os="macos",windows))]{
            let status=self.desk.read(cx).activity.system.unwrap_or("Check whether this computer allows desktop notices.");
            let check=button("notice-permission","Check").disabled(status=="Checking…")
                .on_click(cx.listener(|s,_,_,cx|s.desk.update(cx,|d,cx|d.check_notices(cx))));
            row("System permission",status,check,self.narrow,cx)
        }
        #[cfg(not(any(target_os="macos",windows)))]
        caption("Your desktop controls banners and sound. If notices are missing, check your notification service and Do Not Disturb.",cx)
    }
}
