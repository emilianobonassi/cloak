use super::*;
use crate::apps::Server;

pub(super) fn status(d:&Desk)->&'static str{
    match &d.apps.server{
        Server::Starting{..}=>"Local API starting",
        Server::Stopping=>"Local API stopping",
        _ if d.prefs.pause_apps=>"Apps paused",
        Server::Off=>"Local API off",
        Server::On(_)=>"Local API running",
    }
}

impl Workspace{
    pub(super) fn welcome_api(&self,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let active=d.apps.running();
        let detail=match &d.apps.server{
            Server::Off=>"Cloak isn’t listening for app requests. Starting the local API is optional.",
            Server::Starting{..}=>"Wait for the address before configuring an app.",
            Server::Stopping=>"Cloak is closing connections.",
            Server::On(_) if d.prefs.pause_apps=>"The local API is open. Requests are paused.",
            Server::On(_)=>"Each app needs its own access. Use this address only on this computer.",
        };
        let mut card=panel(cx).child(row(status(d),detail,
            self.link("tour-api","Local API",Area::Apps.at("api"),cx),self.narrow,cx));
        if active&&let Some(base)=d.apps.url(){
            let endpoint=format!("{base}/v1");
            card=card.child(divider(cx)).child(row("Local address",endpoint.clone(),
                button("tour-copy-api","Copy address").on_click(cx.listener(move|s,_,_,cx|{
                    copy(endpoint.clone(),cx);s.notice("Copied the local API address.",cx);
                })),self.narrow,cx));
        }
        let local=if let Some(model)=local::ready(d){format!("Selected for local requests · {}",local::name(model))}
            else{"Choose an installed model before asking an app to use Cloak.".into()};
        card.child(divider(cx)).child(row("Local model",local,
            self.link("tour-app-models","Models",Area::Local.at("models"),cx),self.narrow,cx))
            .child(divider(cx)).child(row("Apps & Rules","Choose the app and review the settings it needs. Opening setup changes nothing.",
                self.link("tour-open-apps","Review apps",Area::Apps.home(),cx),self.narrow,cx))
    }

    pub(super) fn welcome_access(&self,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let waiting=d.apps.access.waiting.iter().filter(|q|!q.answer.is_closed()).count();
        let detail=if waiting==0{"No requests waiting. An app can ask for specific access, such as a folder or profile category.".into()}
            else{format!("{}. Review the scope and duration of each request.",count(waiting,"request waiting","requests waiting"))};
        panel(cx).child(row("Permissions",detail,
            self.link("tour-grants","Review",Area::Apps.at("permissions"),cx),self.narrow,cx))
            .child(divider(cx))
            .child(row("Pause connected apps","Pause requests across apps in Settings. Each app also has its own rules.",
                self.link("tour-pause","Settings",Area::Settings.at("advanced"),cx),self.narrow,cx))
            .child(divider(cx))
            .child(row("Cloak Incognito","Preview how Cloak handles personal details before passing text to a model.",
                self.link("tour-mask","Open preview",Area::Apps.at("incognito"),cx),self.narrow,cx))
    }

    pub(super) fn welcome_activity(&self,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let n=d.apps.active.iter().filter(|(_,job)|job.upgrade().is_some()).count();
        let activity=if n==0{"No active requests".into()}else{count(n,"active request","active requests")};
        let recent=d.apps.door.list_recent_activity();
        let records=if recent.is_empty(){"No recent activity".into()}
            else{count(recent.len(),"recent summary","recent summaries")};
        panel(cx).child(row(activity,"Live Activity lists recent requests, the chosen model and the outcome. It omits prompts and replies.",
            self.link("tour-activity","Live Activity",Area::Apps.at("activity"),cx),self.narrow,cx))
            .child(divider(cx))
            .child(row(records,"If a request was declined, check the app’s permissions and their expiry before granting access.",
                self.link("tour-activity-access","Review access",Area::Apps.at("permissions"),cx),self.narrow,cx))
            .child(divider(cx))
            .child(row("Using a phone?","Mobile setup is separate. You can review the options without starting a connection.",
                self.link("tour-phone","Devices",Area::Regents.at("mobile"),cx),self.narrow,cx))
    }
}

