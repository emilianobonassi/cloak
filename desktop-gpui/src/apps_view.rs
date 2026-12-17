use crate::{Area,Workspace,apps::Server,profile::{self,Category},ui::*};
use chrono::{Local,Utc};
use cloak_core::{ConnectedAppDto as Client,PermissionDuration as Duration,ContextPermissionScope as Scope};
use gpui_kit::component::{checkbox::Checkbox,switch::Switch};
use std::{cell::Cell,collections::BTreeMap};
use uuid::Uuid;
use zeroize::Zeroizing;

mod tools;
pub struct AppView{
    tools:tools::Directory,
    pub handoffs:crate::handoffs::Handoffs,
    pub leases:crate::leases::LeaseView,
    clients:Browse,
    terms:Browse,
    history:Browse,
    grants:Browse,
    pub created:Option<(Uuid,Zeroizing<String>)>,
    pub example:Entity<InputState>,
    categories:BTreeMap<Uuid,Vec<Category>>,
}
impl AppView{
    pub fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        let example=cx.new(|cx|InputState::new(w,cx).placeholder("Meet studio@example.com at noon."));
        cx.subscribe(&example,|_,_,ev,cx|if matches!(ev,InputEvent::Change){cx.notify();}).detach();
        Self{tools:tools::Directory::new(w,cx),handoffs:crate::handoffs::Handoffs::new(w,cx),leases:crate::leases::LeaseView::new(w,cx),example,terms:Browse::new(w,cx),clients:Browse::new(w,cx),history:Browse::new(w,cx),grants:Browse::new(w,cx),created:None,categories:BTreeMap::new()}
    }
}
fn time(t:chrono::DateTime<Utc>)->String{t.with_timezone(&Local).format("%b %-d, %H:%M:%S").to_string()}

impl Workspace{
    pub fn apps_page(&self,cx:&Context<Self>)->AnyElement{
        let key=self.route.key.as_str();
        let a=&self.desk.read(cx).apps;
        let detail=self.route.detail.as_deref();
        let mut body=stack().child(title(self.heading(cx)));
        if !a.access.waiting.is_empty()&&key!="permissions"{
            body=body.child(panel(cx).child(row("Permission requested",count(a.access.waiting.len(),"request waiting","requests waiting"),
                self.link("open-requests","Review",Area::Apps.at("permissions"),cx).primary(),self.narrow,cx)));
        }
        if let Some(error)=&a.error{body=body.child(caption(error.clone(),cx).text_color(cx.theme().danger));}
        if let Some(note)=a.setup.status(){body=body.child(caption(note.to_owned(),cx));}
        body=match key{
            "activity"=>body.child(self.activity_page(cx)),
            "permissions"=>body.child(self.permission_page(cx)),
            "tools"=>body.child(self.tool_access(cx)),
            "incognito"=>body.child(self.incognito(cx)),
            "hermes"=>body.child(self.server_panel(cx)).child(self.client_setup(true,cx)),
            "mcp"=>body.child(self.lease_page(cx)),
            "api"=>body.child(self.server_panel(cx)).child(self.endpoints(cx)),
            "home"=>body.child(self.agent_home(cx)),
            _ if detail.is_some()=>{
                let app=a.door.list_apps().into_iter().find(|a|Some(a.id.to_string().as_str())==detail);
                body.child(self.link("all-clients","All apps",Area::Apps.home(),cx).ghost().icon(Glyph::ArrowLeft))
                    .child(match app{
                        Some(client)=>self.client_detail(client,cx),
                        None=>panel(cx).p_4().child(section("App disconnected")).child(caption("The previous key no longer works.",cx)),
                    })
            }
            _=>body.child(self.server_panel(cx)).child(self.client_list(cx)).child(self.client_setup(false,cx)),
        };
        page_scroll("connected-apps",&self.scroll,self.narrow,cx).child(body).into_any_element()
    }

    pub fn server_panel(&self,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let a=&d.apps;
        let paused=d.prefs.pause_apps;
        let running=a.running();
        let (status,label)=match a.server{
            Server::On(_) if paused=>("All apps paused","Stop API"),
            Server::On(_)=>("Local API running","Stop API"),
            Server::Starting{..}=>("Starting the local API","Starting…"),
            Server::Stopping=>("Closing connections","Stopping…"),
            Server::Off=>("Local API off",if paused{"Start & resume"}else{"Start API"}),
        };
        let info=if running{format!("{} · Local models only",a.url().unwrap_or_default())}
            else if paused{"Start to resume connected apps on this device. Each app needs its own key.".into()}
            else{"Use installed models from apps on this device. Each app needs its own key.".into()};
        let buttons=h_flex().flex_wrap().gap_2()
            .when(running,|v|v.child(button("pause-all",if paused{"Resume all"}else{"Pause all"})
                .when(paused,|b|b.primary()).on_click(cx.listener(|s,_,w,cx|s.change(w,cx,|p|p.pause_apps=!p.pause_apps)))))
            .child(button("api-switch",label).when(!running,|b|b.primary()).disabled(matches!(a.server,Server::Starting{..}|Server::Stopping))
                .on_click(cx.listener(|s,_,_,cx|s.desk.update(cx,|d,cx|d.toggle_server(cx)))));
        let mut card=panel(cx).child(row(status,info,buttons,self.narrow,cx));
        if self.route.key!="api"&&running{
            let model=d.app_default();
            let text=if d.models.choose(&model,false).is_some(){d.models.label(&model)}else{"Choose an installed model".into()};
            card=card.child(divider(cx)).child(row("Local default",text,h_flex().flex_wrap().gap_2()
                .child(self.link("api-models","Models",Area::Local.at("models"),cx).ghost())
                .child(self.link("api-setup","Addresses",Area::Apps.at("api"),cx)),self.narrow,cx));
        }
        card
    }

    fn endpoints(&self,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let mut body=stack().child(section("Client setup")).child(caption("Use the key created for your app. The API starts only when you turn it on and listens on this device.",cx));
        if let Some(url)=d.apps.url(){
            let mut list=panel(cx);
            for (i,(name,suffix)) in [("OpenAI base URL","/v1"),("Anthropic base URL",""),("Cloak Context MCP","/v1/context/mcp")].into_iter().enumerate(){
                if i>0{list=list.child(divider(cx));}
                let address=format!("{url}{suffix}");
                list=list.child(row(name,address.clone(),button(("endpoint",i),"Copy").icon(Glyph::Copy).on_click(cx.listener(move|s,_,_,cx|{
                    copy(address.clone(),cx);s.notice("Address copied",cx);
                })),self.narrow,cx));
            }
            body=body.child(list);
        }
        body.child(panel(cx)
            .child(row("Connected apps","Give each app an individual key, choose a model or revoke access.",self.link("clients","Manage",Area::Apps.home(),cx),self.narrow,cx))
            .child(divider(cx)).child(row("Personal data","Apps must request access to your saved information separately.",self.link("api-permissions","Permissions",Area::Apps.at("permissions"),cx),self.narrow,cx)))
            .child(caption("Chat Completions, Responses and Messages share the same local model. Tools run in the requesting app.",cx))
    }

    fn client_list(&self,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let apps=d.apps.door.list_apps();
        let search=&self.apps.clients;
        let q=search.query(cx);
        let mut body=stack().child(h_flex().w_full().gap_2().flex_wrap().justify_between()
            .child(section(if apps.is_empty(){"Apps".into()}else{count(apps.len(),"app","apps")}))
            .child(button("new-client","Add app").icon(Glyph::Plus).on_click(cx.listener(|s,_,w,cx|s.new_client("",w,cx)))));
        if apps.is_empty(){
            body=body.child(panel(cx).p_4().gap_2().child(section("No apps connected"))
                .child(caption("Add a local client that supports OpenAI or Anthropic. Use a separate connection for each app so you can pause one without stopping the others.",cx)));
        }else{
            let rows=apps.iter().rev().filter(|a|a.name.to_lowercase().contains(&q)).collect::<Vec<_>>();
            let (tools,slice)=search.page(&rows,self.narrow,cx);
            if apps.len()>12||!q.is_empty(){body=body.child(tools);}
            let mut list=panel(cx);
            for (i,a) in slice.iter().enumerate(){
                if i!=0{list=list.child(divider(cx));}
                let id=a.id;
                let state=if a.policy.is_paused{"Paused"}else if !d.apps.running(){"API off"}else if d.prefs.pause_apps{"Paused by settings"}else{"Enabled"};
                let model=a.policy.model_override.as_deref().map_or("Local default".into(),|m|d.models.label(m));
                let info=format!("{state} · {model} · {}",count(a.requests as usize,"request","requests"));
                list=list.child(row(brief(&a.name,95),info,h_flex().gap_2().flex_wrap()
                    .child(self.pause_client(a,i,cx)).child(self.link(("client",i),"Manage",Area::Apps.home().detail(id.to_string()),cx)),self.narrow,cx));
            }
            if !slice.is_empty(){body=body.child(list);}
        }
        body
    }

    fn pause_client(&self,app:&Client,i:usize,cx:&Context<Self>)->gpui_kit::component::button::Button{
        let id=app.id;
        button(("pause-app",i),if app.policy.is_paused{"Resume"}else{"Pause"}).on_click(cx.listener(move|s,_,_,cx|{
            s.desk.update(cx,|d,cx|{d.apps.edit(id,|p|p.is_paused=!p.is_paused);cx.notify();});
        }))
    }

    pub fn new_client(&mut self,label:&str,w:&mut Window,cx:&mut Context<Self>){
        let field=cx.new(|cx|InputState::new(w,cx).placeholder("App name"));
        if !label.is_empty(){field.update(cx,|f,cx|f.set_value(label.to_owned(),w,cx));}
        let first=Cell::new(true);
        let weak=cx.weak_entity();
        w.open_dialog(cx,move|dialog,w,cx|{
            if first.replace(false){field.update(cx,|i,cx|i.focus(w,cx));}
            let name=field.read(cx).value().trim().to_owned();
            let target=weak.clone();
            let content=v_flex().gap_3().child(caption("This key lets one app use local models. Access to personal information stays separate.",cx))
                .child(Input::new(&field).aria_label("App name").id("client-name"))
                .child(h_flex().flex_wrap().gap_2().justify_end()
                    .child(button("cancel","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                    .child(button("create-client","Create key").primary().disabled(name.is_empty()).on_click(move|_,w,cx|{
                        w.close_dialog(cx);
                        let _=target.update(cx,|s,cx|{
                            let created=s.desk.update(cx,|d,cx|{let v=d.apps.add(&name);cx.notify();v});
                            if let Some((id,key))=created{
                                s.go(Area::Apps.home().detail(id.to_string()),w,cx);
                                s.apps.created=Some((id,key));
                            }
                        });
                    })));
            dialog.title(dialog_heading("Add app")).w((w.viewport_size().width-px(24.)).min(px(420.))).child(sheet("add-client",w).child(content))
        });
    }

    fn client_detail(&self,app:Client,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let id=app.id;
        let mut body=stack().child(section(app.name.clone()));
        if self.apps.created.as_ref().is_some_and(|(client,_)|*client==id){
            body=body.child(panel(cx).p_4().gap_2().child(section("Copy the new key"))
                .child(caption("Copy it before leaving this page. Cloak keeps only its fingerprint.",cx))
                .child(h_flex().flex_wrap().gap_2().child(button("copy-client-key","Copy key").primary().icon(Glyph::Copy).on_click(cx.listener(move|s,_,_,cx|{
                    if let Some((client,key))=&s.apps.created&&*client==id{copy(key.to_string(),cx);s.notice("App key copied",cx);}
                }))).child(button("hide-client-key","Done").on_click(cx.listener(|s,_,_,cx|{s.apps.created=None;cx.notify();})))));
        }
        if let Some(t)=d.apps.setup.links.get(&id){
            body=body.child(panel(cx).p_4().gap_1().child(section(t.address())).child(caption(t.next(),cx)));
        }
        let last=app.last_used.map(time).unwrap_or_else(||"No requests yet".into());
        let state=if app.policy.is_paused{"Paused"}else if !d.apps.running(){"API off"}else if d.prefs.pause_apps{"All apps paused"}else{"Local models only"};
        let mut status=panel(cx).child(row(state,last,self.pause_client(&app,0,cx),self.narrow,cx));
        if let Some(url)=d.apps.url(){
            let base=format!("{url}/v1");
            status=status.child(divider(cx)).child(row("OpenAI base URL",base.clone(),button("copy-client-base","Copy").on_click(cx.listener(move|s,_,_,cx|{
                copy(base.clone(),cx);s.notice("Address copied",cx);
            })),self.narrow,cx));
        }
        body=body.child(status).child(section("Model"));
        let mut list=panel(cx);
        let pin=app.policy.model_override.clone();
        let models=std::iter::once((None,"Local default".to_owned())).chain(d.models.ready().map(|m|(Some(m.spec.id.clone()),m.spec.display_name.clone())));
        if let Some(pinned)=&pin&&d.models.choose(pinned,false).is_none(){body=body.child(caption("This app’s model is missing. Choose another model to resume.",cx));}
        for (i,(key,label))in models.enumerate(){
            if i!=0{list=list.child(divider(cx));}
            let selected=key==pin;
            let note=key.as_ref().map_or_else(||d.models.label(&d.app_default()),|s|s.clone());
            list=list.child(row(label,note,button(("pin-model",i),if selected{"Selected"}else{"Choose"}).disabled(selected)
                .when(selected,|b|b.ghost().icon(Glyph::Check)).on_click(cx.listener(move|s,_,_,cx|{
                    s.desk.update(cx,|d,cx|{d.apps.edit(id,|p|p.model_override=key.clone());cx.notify();});
                })),self.narrow,cx));
        }
        let lean=Switch::new("app-lean").small().checked(app.policy.lean_local_mode).accessibility_label("Compact requests")
            .on_change(cx.listener(move|s,&value,_,cx|s.desk.update(cx,|d,cx|{d.apps.edit(id,|p|p.lean_local_mode=value);cx.notify();})));
        body.child(list).child(section("Rules"))
            .child(panel(cx).child(row("Compact requests","Trim repeated context before local inference.",lean,self.narrow,cx))
            .child(divider(cx)).child(row("Access to saved information","Review grants or stop sharing.",self.link("client-permissions","Permissions",Area::Apps.at("permissions"),cx),self.narrow,cx)))
            .child(self.project_rules(&app,cx))
            .child(button("disconnect","Disconnect app").disabled(d.apps.setup.busy()&&d.apps.setup.links.contains_key(&id)).ghost().text_color(cx.theme().danger).on_click(cx.listener(move|s,_,w,cx|s.disconnect_app(id,app.name.clone(),w,cx))))
    }

    pub fn disconnect_app(&self,id:Uuid,name:String,w:&mut Window,cx:&mut Context<Self>){
        let desk=self.desk.clone();
        let restore=desk.read(cx).apps.setup.links.get(&id).map(|t|t.address());
        let active=desk.read(cx).apps.door.list_apps().iter().any(|c|c.id==id);
        w.open_dialog(cx,move|dialog,w,cx|{
            let target=desk.clone();
            let leave=desk.clone();
            let mut content=v_flex().gap_2().child(section(brief(&name,96)));
            if active{content=content.child(caption("Stop requests and revoke this app’s key and permissions.",cx));}
            if let Some(ref file)=restore{
                content=content.child(section(file.clone())).child(caption("Restore the original file if it hasn’t changed since setup. Keeping the current file discards Cloak’s encrypted copy.",cx));
            }
            content=content.child(h_flex().flex_wrap().gap_2().child(button("cancel","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                .when(restore.is_some(),|v|v.child(button("keep-file","Keep current file").on_click(move|_,w,cx|{
                    leave.update(cx,|d,cx|d.detach_client(id,false,cx));w.close_dialog(cx);
                })))
                .child(button("remove-client",if restore.is_none(){"Disconnect"}else if active{"Restore & disconnect"}else{"Restore file"}).danger().on_click(move|_,w,cx|{
                    target.update(cx,|d,cx|d.detach_client(id,true,cx));w.close_dialog(cx);
                })));
            dialog.title(dialog_heading(if active{"Disconnect app?"}else{"Restore settings?"})).w((w.viewport_size().width-px(24.)).min(px(435.))).child(sheet("disconnect-confirm",w).child(content))
        });
    }
    fn activity_page(&self,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let all=d.apps.door.list_recent_activity();
        let mut body=stack();
        let recent=d.apps.active.iter().filter(|(_,job)|job.upgrade().is_some()).count();
        let summary=if recent==0{"No active model requests".into()}else{count(recent,"active model request","active model requests")};
        body=body.child(panel(cx).child(row(summary,"This session keeps the latest 200 summaries, without prompts or replies.",
            self.link("client-home","Apps & Rules",Area::Apps.home(),cx),self.narrow,cx)));
        if all.is_empty(){return body.child(caption("Requests appear here as apps use Cloak.",cx));}
        let find=&self.apps.history;
        let q=find.query(cx);
        let entries=all.iter().filter(|a|format!("{} {} {} {} {}",a.app_name,a.stage,a.status_code,a.endpoint,a.model.as_deref().unwrap_or("")).to_lowercase().contains(&q)).collect::<Vec<_>>();
        let (tools,rows)=find.page(&entries,self.narrow,cx);
        body=body.child(tools);
        for a in rows{
            let mut item=panel(cx).p_4().gap_1()
                .child(section(brief(&a.app_name,96)))
                .child(caption(format!("{} · {} · {} · {} ms",time(a.timestamp),a.endpoint,a.status_code,a.duration_ms),cx));
            if let Some(model)=&a.model{item=item.child(caption(d.models.label(model.rsplit(" → ").next().unwrap_or(model)),cx));}
            let result=if a.status_code==200&&a.route==crate::cloud::Route::Local&&a.model.is_some()&&a.stage=="answered"{"Answered on this device".to_string()}else{a.summary.clone()};
            let result=div().text_sm().child(result).when(a.status_code>=400&&a.stage!="cancelled",|v|v.text_color(cx.theme().danger));
            item=item.child(result);
            if let (Some(p),Some(c))=(a.prompt_tokens,a.completion_tokens){
                item=item.child(caption(format!("{p} input tokens · {c} output tokens"),cx));
            }
            if a.shielded_count!=0||a.restored_count!=0{
                let mut report=format!("{} masked",a.shielded_count);
                if a.restored_count>0{report.push_str(&format!(" · {} restored",a.restored_count));}
                item=item.child(caption(report,cx));
            }
            body=body.child(item);
        }
        body
    }

    fn permission_page(&self,cx:&Context<Self>)->Div{
        let apps=&self.desk.read(cx).apps;
        let access=&apps.access;
        let ends=|id:Uuid|apps.leases.list.iter().find(|l|l.id==id.to_string()).and_then(crate::leases::expiry);
        let mut body=stack();
        for p in access.waiting.iter().filter(|p|!p.answer.is_closed()).take(10){
            let id=p.id;
            let profile=p.scope==Scope::ReadAiProfile;
            let chosen=self.apps.categories.get(&id).cloned().unwrap_or_else(||profile::CATEGORIES.to_vec());
            let mut item=panel(cx).p_4().gap_2().child(section(format!("{} requests access",brief(&p.name,82))))
                .child(div().text_sm().child(match p.scope{
                    Scope::ReadLibraryFiles=>"Search approved folders and return matching passages",
                    Scope::ReadMemory=>"Read the saved About me and Memory notes",
                    Scope::ReadProjects if p.detail.contains("cloak_pack_")=>"Read project packs, shared notes and saved handoffs",
                    Scope::ReadProjects=>"Read saved projects, including notes and private terms",
                    Scope::WriteDrafts if p.detail.contains("cloak_pack_rehearse_handoff")=>"Propose a handoff in Agent Home. Saving it requires a second review.",
                    Scope::WriteDrafts=>"Send a draft to Private Inbox",
                    _=>p.scope.title()
                })).child(caption(brief(&p.detail,220),cx));
            if p.scope==Scope::WriteDrafts{
                item=item.child(caption("Ongoing access covers both Inbox drafts and handoff proposals.",cx));
            }
            if p.scope==Scope::ReadProjects{
                item=item.child(caption("Ongoing access includes projects, private terms, packs and saved handoffs.",cx));
            }
            if profile{
                item=item.child(caption("Only enabled personal preferences in the selected categories. Project rules and guides stay private.",cx));
                let mut choices=h_flex().w_full().gap_2().flex_wrap();
                for (i,cat) in profile::CATEGORIES.into_iter().enumerate(){
                    let on=chosen.contains(&cat);
                    choices=choices.child(Checkbox::new(format!("share-{id}-{i}")).label(profile::category_title(cat))
                        .checked(on).when_else(self.narrow,|c|c.w_full(),|c|c.w(rems(12.)))
                        .on_click(cx.listener(move|s,_,_,cx|{
                            let pending=&s.desk.read(cx).apps.access.waiting;
                            s.apps.categories.retain(|id,_|pending.iter().any(|p|*id==p.id));
                            let selected=s.apps.categories.entry(id).or_insert_with(||profile::CATEGORIES.to_vec());
                            if selected.contains(&cat){selected.retain(|c|*c!=cat);}else{selected.push(cat);}
                            cx.notify();
                        })));
                }
                item=item.child(choices);
            }
            let remote=ends(p.client);
            if let Some(deadline)=remote{item=item.child(caption(format!("This lease ends {}.",time(deadline)),cx));}
            let mut buttons=h_flex().flex_wrap().gap_2();
            for (index,(label,period))in [("Deny",None),("Allow once",Some(Duration::Once)),("One hour",Some(Duration::OneHour)),("Until revoked",Some(Duration::UntilRevoked))].into_iter().enumerate(){
                if index==2&&remote.is_some_and(|v|v<=Utc::now()+chrono::Duration::hours(1)){continue;}
                let label=if index==3&&remote.is_some(){"Until expiry"}else{label};
                let categories=if profile{chosen.clone()}else{vec![]};
                buttons=buttons.child(button(format!("answer-{id}-{index}"),label).disabled(profile&&period.is_some()&&categories.is_empty())
                    .on_click(cx.listener(move|s,_,_,cx|{
                        s.apps.categories.remove(&id);
                        s.desk.update(cx,|d,cx|{d.apps.access.answer(id,period,categories.clone());cx.notify();});
                    })));
            }
            body=body.child(item.child(buttons));
        }
        if let Some(msg)=access.center.last_persistence_error(){body=body.child(caption(msg.to_owned(),cx).text_color(cx.theme().danger));}
        body=body.child(section("Current access"));
        let active=access.grants.iter().filter(|g|g.is_active(Utc::now())).collect::<Vec<_>>();
        if active.is_empty(){
            body=body.child(panel(cx).child(row("No permissions granted","Apps need separate permission for each kind of personal data.",
                self.link("manage-clients","Manage apps",Area::Apps.home(),cx),self.narrow,cx)));
        }else{
            let mut list=panel(cx);
            for (i,g) in active.iter().enumerate(){
                if i!=0{list=list.child(divider(cx));}
                let id=g.id;
                let end=ends(g.app_id).into_iter().chain(g.expires_at).min();
                let mut description=format!("{} · {}",g.scope.title(),end.map(|v|format!("Ends {}",time(v))).unwrap_or_else(||"Until revoked".into()));
                if !g.allowed_profile_categories.is_empty(){
                    description.push_str(&format!("\n{}",g.allowed_profile_categories.iter().map(|c|profile::category_title(*c)).collect::<Vec<_>>().join(", ")));
                }
                list=list.child(row(brief(&g.app_name,95),description,button(("revoke",i),"Revoke").on_click(cx.listener(move|s,_,_,cx|{
                    s.desk.update(cx,|d,cx|{d.apps.access.revoke(id);cx.notify();});
                })),self.narrow,cx));
            }
            body=body.child(list);
        }
        body=body.child(caption("Apps can’t read wallet information, publish externally or change security settings through the Context API.",cx));
        if !access.log.is_empty(){
            let find=&self.apps.grants;
            let query=find.query(cx);
            let entries=access.log.iter().filter(|a|format!("{} {} {}",a.app_name,a.scope.title(),a.decision).to_lowercase().contains(&query)).collect::<Vec<_>>();
            let (tools,slice)=find.page(&entries,self.narrow,cx);
            body=body.child(section("Permission history")).child(tools);
            for a in slice{
                let decision=match a.detail.as_str(){
                "Granted (Once)"=>"Allowed once".into(),"Granted (OneHour)"=>"Allowed for one hour".into(),
                "Granted (UntilRevoked)"=>"Allowed until revoked".into(),"Active permission grant matched."=>"Permission used".into(),
                _=>a.decision.replace('_'," "),
            };
            body=body.child(panel(cx).p_4().gap_1().child(section(brief(&a.app_name,112)))
                    .child(caption(format!("{} · {} · {}",time(a.timestamp),a.scope.title(),decision),cx)));
            }
        }
        body
    }
}
impl Workspace{
    fn project_rules(&self,app:&Client,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let id=app.id;
        let current=app.policy.project_id;
        let mut part=stack().child(section("Private words"))
            .child(caption("Mask names from a project without sharing the project’s files or notes. Changing rules stops this app’s current request and clears its previous substitutions.",cx));
        if current.is_some_and(|key|!d.files.data.projects.iter().any(|p|p.id==key)){
            part=part.child(caption("This project is unavailable. Select another word list to resume.",cx));
        }
        let mut list=panel(cx).child(row("Standard masking","Email addresses, phone numbers and other recognized personal details.",
            button("standard-terms",if current.is_none(){"Selected"}else{"Choose"}).disabled(current.is_none())
                .on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|{d.apps.edit(id,|p|p.project_id=None);cx.notify();}))),self.narrow,cx));
        let find=&self.apps.terms;
        let q=find.query(cx);
        let rows=d.files.data.projects.iter().filter(|p|p.name.to_lowercase().contains(&q)).collect::<Vec<_>>();
        let (tools,slice)=find.page(&rows,self.narrow,cx);
        if d.files.data.projects.len()>12||!q.is_empty(){part=part.child(tools);}
        for (i,p) in slice.iter().enumerate(){
            let key=p.id;
            let n=cloak_core::privacy_shield::PrivacyShieldPolicy::parse_private_terms(&p.private_terms).len();
            let selected=current==Some(key);
            list=list.child(divider(cx)).child(row(brief(&p.name,90),count(n,"additional term","additional terms"),
                button(("client-terms",i),if selected{"Selected"}else{"Choose"}).disabled(selected)
                    .on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|{d.apps.edit(id,|p|p.project_id=Some(key));cx.notify();}))),self.narrow,cx));
        }
        part.child(list).child(h_flex().flex_wrap().gap_2()
            .child(self.link("preview-app-mask","Preview masking",Area::Apps.at("incognito").detail(id.to_string()),cx))
            .child(self.link("edit-projects","Edit projects",Area::Local.at("projects"),cx))
            .child(button("app-reset","Clear substitutions").ghost().on_click(cx.listener(move|s,_,_,cx|{
                s.desk.update(cx,|d,cx|{d.apps.reset_context(id);cx.notify();});s.notice("Previous substitutions cleared",cx);
            }))))
    }

    fn incognito(&self,cx:&Context<Self>)->Div{
        use cloak_core::privacy_shield::{PrivacyShield,RedactionMap};
        let d=self.desk.read(cx);
        let a=&d.apps;
        let client=a.door.list_apps().into_iter().find(|c|self.route.detail.as_deref()==Some(c.id.to_string().as_str()));
        let policy=a.door.config().privacy_shield_policy_for_project(client.as_ref().and_then(|c|c.policy.project_id));
        let mut body=stack().child(self.server_panel(cx)).child(section("What the model sees"));
        let label=client.as_ref().map_or("Standard masking".into(),|c|format!("{} · {}",brief(&c.name,68),count(policy.private_terms.len(),"private word","private words")));
        let typed=self.apps.example.read(cx).value();
        let text=if typed.is_empty(){"Meet studio@example.com at noon."}else{typed.as_str()};
        let (masked,total)=if PrivacyShield::detect_secrets(text).is_empty(){
            RedactionMap::default().mask(text,&policy.private_terms)
        }else{("Blocked because this looks like a credential.".into(),0)};
        let note=if total==0{"Preview".into()}else{format!("Preview · {total} masked")};
        body=body.child(panel(cx).p_4().gap_3()
            .child(section(label))
            .child(caption("Try a sample sentence. This preview stays in this window and clears when you leave.",cx))
            .child(Input::new(&self.apps.example).id("mask-example").aria_label("Sample text"))
            .child(divider(cx)).child(caption(note,cx)).child(div().w_full().text_sm().child(brief(&masked,450))));
        let recent=a.door.list_recent_activity();
        let masked=recent.iter().map(|e|e.shielded_count).sum::<usize>();
        body.child(panel(cx)
            .child(row("Private words","Add a project’s terms to an app’s standard masking rules. Cloak restores the original words in the reply.",
                self.link("privacy-workers","Apps & Rules",Area::Apps.home(),cx),self.narrow,cx))
            .child(divider(cx)).child(row("Sensitive credentials","Cloak blocks recognized credentials before sending a request to a model.",
                self.link("firewall-help","Guide",Area::Help.at("firewall"),cx),self.narrow,cx))
            .child(divider(cx)).child(row("Recent activity",format!("{masked} substitutions across {}.",count(recent.len(),"recent request","recent requests")),
                self.link("firewall-history","Activity",Area::Apps.at("activity"),cx),self.narrow,cx)))
    }
}
