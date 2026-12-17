use crate::{Desk,Area,Workspace,apps::Apps,ui::*};
use chrono::{DateTime,Utc,Local};
use cloak_core::{SecurityProfile,remote_mcp::{RemoteMcpLeaseOptions as Options,RemoteMcpLeaseSummary as Lease,
    create_remote_mcp_lease,remote_mcp_status,revoke_remote_mcp_lease,MAX_ACTIVE_REMOTE_MCP_LEASES}};
use gpui_kit::component::switch::Switch;
use zeroize::Zeroizing;
use uuid::Uuid;
use std::{collections::BTreeSet,time::Duration};

#[derive(Default)]
pub struct Leases{
    pub list:Vec<Lease>,
    expiry:Option<Task<()>>,
}
struct Issued{
    id:String,
    token:Zeroizing<String>,
    json:Zeroizing<String>,
    yaml:Zeroizing<String>,
    forward:String,
}
pub struct LeaseView{
    label:Entity<InputState>,
    options:Options,
    issued:Option<Issued>,
    open:Option<String>,
}
impl LeaseView{
    pub fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        let label=cx.new(|cx|InputState::new(w,cx).placeholder("Name this connection"));
        cx.subscribe(&label,|_,_,event,cx|if matches!(event,InputEvent::Change){cx.notify();}).detach();
        Self{label,options:Options::default(),issued:None,open:None}
    }
    pub fn hide(&mut self){self.issued=None;}
}
pub fn expiry(lease:&Lease)->Option<DateTime<Utc>>{lease.expires_at.parse().ok()}

impl Apps{
    pub fn sync_leases(&mut self,cx:&mut Context<Desk>){
        let list=remote_mcp_status(&self.root,SecurityProfile::PrivateCloud,false).active_leases;
        let live=|id:&Uuid|list.iter().any(|l|l.id==id.to_string());
        let local=self.door.list_apps();
        let gone=self.access.grants.iter().map(|g|g.app_id).chain(self.access.waiting.iter().map(|p|p.client))
            .filter(|id|!live(id)&&!local.iter().any(|a|a.id==*id)).collect::<BTreeSet<_>>();
        for id in gone{self.access.remove(id);}
        self.leases.expiry=list.iter().filter_map(expiry).min().map(|next|{
            let wait=(next-Utc::now()).to_std().unwrap_or(Duration::ZERO);
            cx.spawn(async move|weak,cx|{
                smol::Timer::after(wait).await;
                let _=weak.update(cx,|d,cx|{d.apps.sync_leases(cx);cx.notify();});
            })
        });
        self.leases.list=list;
    }

    fn cancel_lease(&mut self,id:Option<&str>,cx:&mut Context<Desk>){
        self.error=revoke_remote_mcp_lease(&self.root,id).err().map(|_|"Couldn’t revoke access. Pause the local API and check storage.".into());
        self.sync_leases(cx);
        cx.notify();
    }
}

impl Desk{
    pub(crate) fn can_issue(&self)->bool{
        self.prefs.effective()==SecurityProfile::PrivateCloud&&self.apps.running()&&!self.prefs.pause_apps
    }
    fn issue(&mut self,options:&Options,cx:&mut Context<Self>)->Option<Issued>{
        if !self.can_issue(){return None;}
        let result=create_remote_mcp_lease(&self.apps.root,self.apps.port(),options,self.prefs.effective(),self.prefs.offline);
        self.apps.sync_leases(cx);
        cx.notify();
        match result{
            Ok(item)=>{
                self.apps.error=None;
                Some(Issued{id:item.lease.id,token:Zeroizing::new(item.one_time_token),
                    json:Zeroizing::new(item.remote_mcp_json_snippet),yaml:Zeroizing::new(item.remote_hermes_yaml_snippet),forward:item.ssh_tunnel_command})
            }
            Err(_)=>{
                self.apps.error=Some("Couldn’t issue access. Choose a scope, check storage or revoke an unused connection.".into());
                None
            }
        }
    }
}
impl Workspace{
    pub fn sync_leases(&mut self,cx:&App){
        let d=self.desk.read(cx);
        let view=&mut self.apps.leases;
        let live=|id:&str|d.apps.leases.list.iter().any(|l|l.id==id);
        if view.issued.as_ref().is_some_and(|issued|!d.can_issue()||!live(&issued.id)){view.hide();}
        if view.open.as_deref().is_some_and(|id|!live(id)){view.open=None;}
    }
    pub fn lease_page(&self,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let view=&self.apps.leases;
        let mut body=stack().child(caption("Time-limited access to Cloak tools over your own connection. The API stays on this device. A lease can’t run models or spend funds.",cx))
            .child(h_flex().child(self.link("mcp-tool-directory","Review tool access",Area::Apps.at("tools"),cx)));
        if let Some(issued)=&view.issued&&d.can_issue(){
            let mut buttons=h_flex().w_full().gap_2().flex_wrap();
            for (i,label) in ["Copy token","Copy JSON","Copy Hermes YAML","Copy SSH template"].into_iter().enumerate(){
                let id=issued.id.clone();
                buttons=buttons.child(button(("lease-copy",i),label).icon(Glyph::Copy).on_click(cx.listener(move|s,_,_,cx|{
                    let d=s.desk.read(cx);
                    if let Some(current)=&s.apps.leases.issued&&current.id==id&&d.can_issue()
                        &&d.apps.leases.list.iter().any(|l|l.id==id&&expiry(l).is_some_and(|v|v>Utc::now())){
                        let text=match i{0=>current.token.as_str(),1=>current.json.as_str(),2=>current.yaml.as_str(),_=>current.forward.as_str()};
                        copy(text.to_owned(),cx);
                        s.notice(if i==3{"SSH template copied"}else{"Copied. Clear the clipboard after pasting."},cx);
                    }
                })));
            }
            body=body.child(panel(cx).p_4().gap_3().child(section("Save the connection now"))
                .child(caption("The token and setup files are available only here. Both files contain the token and use the forwarded address. Keep them private.",cx))
                .child(buttons).child(caption(issued.forward.clone(),cx))
                .child(caption("The template requires your host details. Cloak won’t open a tunnel.",cx))
                .child(button("lease-done","Done").primary().on_click(cx.listener(|s,_,_,cx|{s.apps.leases.hide();cx.notify();}))));
        }
        if d.prefs.effective()!=SecurityProfile::PrivateCloud{
            let reason=if d.prefs.offline{"Offline session is on."}else{"Choose Allow cloud in General to use Remote MCP."};
            body=body.child(panel(cx).child(row("Remote access off",reason,self.link("mcp-settings","General",Area::Settings.home(),cx),self.narrow,cx)));
        }else{
            body=body.child(self.server_panel(cx));
        }
        let list=&d.apps.leases.list;
        let title=if list.is_empty(){"No current leases".to_owned()}else{count(list.len(),"lease","leases")};
        body=body.child(h_flex().flex_wrap().gap_2().justify_between().child(section(title))
            .when(list.len()>1,|v|v.child(button("all-leases","Revoke all").ghost().text_color(cx.theme().danger)
                .on_click(cx.listener(|s,_,w,cx|s.confirm_leases(w,cx))))));
        let full=list.len()>=MAX_ACTIVE_REMOTE_MCP_LEASES;
        if full{body=body.child(caption("All lease slots are in use. Revoke an unused connection or wait for one to expire.",cx));}
        if !list.is_empty(){
            let mut rows=panel(cx);
            for (i,lease)in list.iter().enumerate(){
                if i>0{rows=rows.child(divider(cx));}
                let when=expiry(lease).map_or("Unknown".into(),|dt|dt.with_timezone(&Local).format("%b %-d, %H:%M:%S").to_string());
                let state=if d.can_issue(){"Active"}else{"Paused"};
                let mut info=format!("{state} · Ends {when} · {}",count(lease.call_count as usize,"call","calls"));
                if lease.secrets_redacted_count!=0{info.push_str(&format!(" · {} hidden",count(lease.secrets_redacted_count as usize,"secret","secrets")));}
                info.push_str(&format!(" · {}",brief(&lease.id,9)));
                let id=lease.id.clone();
                let revoke=id.clone();
                let open=view.open.as_ref()==Some(&id);
                let actions=h_flex().gap_2().flex_wrap().child(button(("lease-tools",i),if open{"Hide tools"}else{"Tools"})
                    .on_click(cx.listener(move|s,_,_,cx|{s.apps.leases.open=(!open).then(||id.clone());cx.notify();})))
                    .child(button(("lease-revoke",i),"Revoke").ghost().text_color(cx.theme().danger).on_click(cx.listener(move|s,_,_,cx|{
                        s.desk.update(cx,|d,cx|d.apps.cancel_lease(Some(&revoke),cx));
                    })));
                rows=rows.child(row(lease.label.clone(),info,actions,self.narrow,cx));
                if open{rows=rows.child(caption(lease.allowed_tools.join("\n"),cx).px_4().pb_3());}
            }
            body=body.child(rows);
        }
        if !d.can_issue()||view.issued.is_some()||full{return body;}
        body.child(self.lease_form(cx))
    }
fn lease_form(&self,cx:&Context<Self>)->Div{
        let state=&self.apps.leases;
        let options=&state.options;
        let label=state.label.read(cx).value().trim().to_string();
        let length=label.chars().count();
        let scoped=options.allow_context_read||options.allow_memory||options.allow_write_draft;
        let ready=(1..=48).contains(&length)&&scoped;
        let mut times=h_flex().flex_wrap().gap_2();
        for (i,(mins,title)) in [(5,"5 min"),(15,"15 min"),(60,"1 hour"),(240,"4 hours"),(480,"8 hours")].into_iter().enumerate(){
            times=times.child(button(("lease-time",i),title).when(options.ttl_minutes==mins,|v|v.primary())
                .on_click(cx.listener(move|s,_,_,cx|{s.apps.leases.options.ttl_minutes=mins;cx.notify();})));
        }
        let mut chooser=panel(cx);
        for (i,(title,note,checked)) in [
            ("Context","Request profile, library, projects, project packs and handoffs.",options.allow_context_read),
            ("Memory","Request About me and saved memory notes.",options.allow_memory),
            ("Inbox drafts","Propose text for your Private Inbox.",options.allow_write_draft)
        ].into_iter().enumerate(){
            if i!=0{chooser=chooser.child(divider(cx));}
            chooser=chooser.child(row(title,note,Switch::new(("lease-scope",i)).accessibility_label(title).checked(checked)
                .on_change(cx.listener(move|s,&value,_,cx|{
                    let o=&mut s.apps.leases.options;
                    match i{0=>o.allow_context_read=value,1=>o.allow_memory=value,_=>o.allow_write_draft=value}
                    cx.notify();
                })),self.narrow,cx));
        }
        stack().child(section("New lease"))
            .child(Input::new(&state.label).id("lease-name").aria_label("Connection name"))
            .when(length>48,|v|v.child(caption(format!("Use up to 48 characters. This name has {length}."),cx).text_color(cx.theme().danger)))
            .child(times).child(chooser)
            .child(caption(if scoped{"Sharing personal data still requires approval in Permissions."}else{"Choose at least one kind of access."},cx))
            .child(h_flex().gap_2().flex_wrap().child(button("create-lease",format!("Issue for {} min",options.ttl_minutes)).primary()
                .disabled(!ready).on_click(cx.listener(move|s,_,w,cx|{
                    let mut options=s.apps.leases.options.clone();
                    options.label=label.clone();
                    if let Some(issued)=s.desk.update(cx,|d,cx|d.issue(&options,cx)){
                        s.apps.leases.issued=Some(issued);
                        s.apps.leases.options=Options::default();
                        s.apps.leases.label.update(cx,|f,cx|f.set_value("",w,cx));
                    }
                    s.scroll.set_offset(point(px(0.),px(0.)));
                    cx.notify();
                }))).child(self.link("lease-permissions","Permissions",Area::Apps.at("permissions"),cx)))
    }

    fn confirm_leases(&self,w:&mut Window,cx:&mut Context<Self>){
        let desk=self.desk.clone();
        w.open_dialog(cx,move|dialog,w,cx|{
            let target=desk.clone();
            let body=v_flex().gap_3().child(caption("Revoke every current remote lease and its permissions. Local app keys keep working.",cx))
                .child(h_flex().flex_wrap().gap_2().justify_end().child(button("cancel","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                    .child(button("revoke-every-lease","Revoke all").danger().on_click(move|_,w,cx|{
                        target.update(cx,|d,cx|d.apps.cancel_lease(None,cx));w.close_dialog(cx);
                    })));
            dialog.title(dialog_heading("Revoke all leases?")).w((w.viewport_size().width-px(24.)).min(px(405.))).child(sheet("cancel-leases",w).child(body))
        });
    }
}
