use super::{*,host_data::{self,Catalog,Host,Read,Source}};
use crate::library::Archive;
use gpui_kit::component::input::{Textarea,TextareaState};
use std::{collections::BTreeMap,sync::Arc};
use uuid::Uuid;

const FOLDER:&str="remote-hosts";
const CONFLICT:&str="This host changed in another window. Reopen it to see the latest copy.";

enum State{Loading,Open,Unavailable}

pub struct SavedHosts{
    rows:BTreeMap<Uuid,Arc<Host>>,
    state:State,
    writing:bool,
    unreadable:usize,
}

impl SavedHosts{
    pub fn open(archive:&Archive,cx:&mut Context<Desk>)->Self{
        let job=archive.run(|lib|->anyhow::Result<_>{
            let mut rows=BTreeMap::new();
            let mut bad=0;
            for id in lib.ids(FOLDER)?{
                if let Ok(key)=Uuid::parse_str(&id) && key.to_string()==id
                    && let Ok(host)=lib.read::<Host>(FOLDER,&id) && host.id==key
                    && Host::from_input(&host.label,&host.url,host.tor,None).is_ok_and(|normalized|normalized.url==host.url){
                    rows.insert(key,Arc::new(host));
                }else{bad+=1;}
            }
            Ok((rows,bad))
        });
        cx.spawn(async move|weak,cx|{
            let loaded=job.recv().await;
            let _=weak.update(cx,|d,cx|{
                let directory=&mut d.saved_hosts;
                match loaded{
                    Ok(Ok((rows,bad)))=>{directory.rows=rows;directory.unreadable=bad;directory.state=State::Open;}
                    _=>directory.state=State::Unavailable,
                }
                cx.notify();
            });
        }).detach();
        Self{rows:Default::default(),state:State::Loading,writing:false,unreadable:0}
    }

    fn current(&self,h:&Arc<Host>)->bool{self.rows.get(&h.id).is_some_and(|v|Arc::ptr_eq(v,h))}

    fn validate(&self,old:Option<&Arc<Host>>,new:Option<&Host>)->Result<(),&'static str>{
        if let Some(old)=old&&!self.current(old){return Err(CONFLICT);}
        if self.writing{return Err("Another host is being saved. Try again in a moment.");}
        if let Some(v)=new&&self.rows.values().any(|h|h.id!=v.id&&h.url==v.url){return Err("This address is already saved.");}
        Ok(())
    }
}

struct Form {
    prior:Option<Arc<Host>>,
    label:Entity<TextareaState>,
    url:Entity<TextareaState>,
    tor:bool,
}

impl Form{
    fn read(&self,cx:&App)->Result<Host,&'static str>{
        Host::from_input(&self.label.read(cx).value(),&self.url.read(cx).value(),self.tor,self.prior.as_deref())
    }
}

enum Screen{
    List,
    Detail(Uuid),
    Edit(Form),
    Forget(Arc<Host>),
}

struct Pending {
    host:Arc<Host>,
    path:Read,
    cancel:tokio::task::AbortHandle,
}

impl Drop for Pending{fn drop(&mut self){self.cancel.abort();}}

impl Pending{
    fn valid(&self,d:&Desk)->bool{
        d.saved_hosts.current(&self.host) && (self.path==Read::File || self.host.route(d).as_ref()==Ok(&self.path))
    }
}

pub(super) struct Hosts {
    screen:Screen,
    filter:Browse,
    models:Browse,
    expanded:Option<String>,
    changes_only:bool,
    request:Option<Pending>,
    preview:Option<(Arc<Host>,Arc<Catalog>)>,
    writing:bool,
    status:Option<&'static str>,
}

impl Hosts{
    pub fn new(desk:&Entity<Desk>,w:&mut Window,cx:&mut Context<Workspace>)->Self{
        cx.observe(desk,|s,desk,cx|{
            let d=desk.read(cx);
            let view=&mut s.preferences.hosts;
            if view.request.as_ref().is_some_and(|r|!r.valid(d)){
                view.stop();
                view.status=Some("The connection or address changed. No result was applied.");
            }
            if view.preview.as_ref().is_some_and(|(host,_)|!d.saved_hosts.current(host))&&!view.writing{
                view.preview=None;
                view.status=Some(CONFLICT);
            }
        }).detach();
        Self{screen:Screen::List,expanded:None,changes_only:false,filter:Browse::new(w,cx),models:Browse::new(w,cx),request:None,preview:None,writing:false,status:None}
    }

    pub fn stop(&mut self){
        if self.request.take().is_some(){self.status=Some("Stopped. The saved list is unchanged.");}
    }

    fn navigate(&mut self,next:Screen){
        self.request=None;self.preview=None;self.expanded=None;self.changes_only=false;self.status=None;self.screen=next;
    }
}

impl Workspace{
    fn host_top(&self){
        if self.route==Area::Settings.at("hosts"){self.scroll.set_offset(point(px(0.),px(0.)));}
    }

    fn view_host(&mut self,id:Option<Uuid>,w:&mut Window,cx:&mut Context<Self>){
        let v=&mut self.preferences.hosts;
        v.navigate(id.map_or(Screen::List,Screen::Detail));
        v.models.field.update(cx,|f,cx|f.set_value("",w,cx));v.models.reset();
        self.host_top();cx.notify();
    }

    fn edit_device(&mut self,prior:Option<Arc<Host>>,w:&mut Window,cx:&mut Context<Self>){
        let mut field=|placeholder:&'static str,value:String|{
            let input=cx.new(|cx|TextareaState::new(w,cx).auto_grow(1,6).submit_on_enter(true).placeholder(placeholder).default_value(value));
            cx.subscribe_in(&input,w,|s,_,event,w,cx|match event{
                InputEvent::Change=>{s.preferences.hosts.status=None;cx.notify();}
                InputEvent::PressEnter{..}=>s.submit_device(w,cx),
                _=>{}
            }).detach();
            input
        };
        let label=field("Studio",prior.as_ref().map(|h|h.label.clone()).unwrap_or_default());
        let url=field("https://models.example.org",prior.as_ref().map(|h|h.url.clone()).unwrap_or_default());
        let tor=prior.as_ref().is_some_and(|h|h.tor);
        label.update(cx,|f,cx|f.focus(w,cx));
        self.preferences.hosts.navigate(Screen::Edit(Form{prior,label,url,tor}));
        self.host_top();cx.notify();
    }

    fn submit_device(&mut self,w:&mut Window,cx:&mut Context<Self>){
        let v=&self.preferences.hosts;
        if v.writing{return;}
        let (old,next)=match &v.screen{
            Screen::Edit(form)=>{
                let mut next=match form.read(cx){
                    Ok(next)=>next,
                    Err(msg)=>{self.preferences.hosts.status=Some(msg);cx.notify();return;}
                };
                if form.prior.is_none(){next.id=Uuid::new_v4();}
                (form.prior.clone(),Some(next))
            }
            Screen::Forget(host)=>(Some(host.clone()),None),
            Screen::Detail(_) if v.preview.is_some()=>{
                let (host,models)=v.preview.as_ref().unwrap();
                let mut next=(**host).clone();next.saved=Some(models.clone());
                (Some(host.clone()),Some(next))
            }
            _=>return,
        };
        let d=self.desk.read(cx);
        if let Err(msg)=d.saved_hosts.validate(old.as_ref(),next.as_ref()){
            self.preferences.hosts.status=Some(msg);cx.notify();return;
        }
        let id=next.as_ref().or(old.as_deref()).unwrap().id;
        let next=next.map(Arc::new);
        let record=next.clone();
        let job=d.archive.run(move|lib|match record{
            Some(h)=>lib.write(FOLDER,&id.to_string(),&h),
            None=>lib.remove(FOLDER,&id.to_string()),
        });
        self.desk.update(cx,|d,cx|{d.saved_hosts.writing=true;cx.notify();});
        let v=&mut self.preferences.hosts;
        v.writing=true;v.status=None;
        let filter=if matches!(v.screen,Screen::Detail(_)){&v.models}else{&v.filter};
        filter.field.update(cx,|input,cx|input.set_value("",w,cx));filter.reset();
        w.focus(&self.focus,cx);cx.notify();
        // Finish the shared save even if the initiating window closes.
        let desk=self.desk.clone();
        cx.spawn(async move|weak,cx|{
            let ok=matches!(job.recv().await,Ok(Ok(())));
            let _=desk.update(cx,|d,cx|{
                d.saved_hosts.writing=false;
                if ok{
                    if let Some(h)=&next{d.saved_hosts.rows.insert(id,h.clone());}
                    else{d.saved_hosts.rows.remove(&id);}
                }
                cx.notify();
            });
            let _=weak.update(cx,|s,cx|{
                let v=&mut s.preferences.hosts;
                v.writing=false;
                if ok{
                    v.navigate(if next.is_some(){Screen::Detail(id)}else{Screen::List});
                    v.status=Some(if next.is_some(){"Saved on this device."}else{"Host forgotten on this device."});
                    s.host_top();
                }else{
                    v.status=Some("Couldn’t save this change. Check storage and try again.");
                }
                cx.notify();
            });
        }).detach();
    }

    fn host_catalog(&mut self,host:Arc<Host>,file:bool,w:&mut Window,cx:&mut Context<Self>){
        let d=self.desk.read(cx);
        if !d.saved_hosts.current(&host){self.preferences.hosts.status=Some(CONFLICT);cx.notify();return;}
        let path=if file{Read::File}else{
            match host.route(d){Ok(path)=>path,Err(msg)=>{self.preferences.hosts.status=Some(msg);cx.notify();return;}}
        };
        let action=path.clone();
        let base=host.url.clone();
        let picker=file.then(||select_json("Open model list",cx));
        let job=crate::inference::runtime().spawn(async move{
            if let Some(picker)=picker{
                let Some(path)=picker.await?else{return Ok(None)};
                let bytes=crate::library::source_file(&path,host_data::MAX_BODY,&["json"])
                    .map_err(|_|"Choose a visible JSON file of up to 1 MiB.")?;
                Catalog::parse(&bytes,Source::File).map(Some)
            }else{host_data::fetch(base,action).await.map(Some)}
        });
        let token=job.id();
        let view=&mut self.preferences.hosts;
        view.request=Some(Pending{host,path,cancel:job.abort_handle()});
        view.status=None;
        cx.spawn_in(w,async move|weak,cx|{
            let result=job.await.unwrap_or(Err("Couldn’t finish the check. Try again."));
            let _=weak.update_in(cx,|s,w,cx|{
                let v=&mut s.preferences.hosts;
                if v.request.as_ref().is_none_or(|r|r.cancel.id()!=token){return;}
                let pending=v.request.take().unwrap();
                if !pending.valid(s.desk.read(cx)){v.status=Some(CONFLICT);}
                else{
                    match result{
                        Ok(Some(models))=>{
                            v.models.field.update(cx,|f,cx|f.set_value("",w,cx));v.models.reset();
                            v.expanded=None;v.changes_only=false;
                            v.preview=Some((pending.host.clone(),Arc::new(models)));
                        }
                        Err(msg)=>v.status=Some(msg),
                        Ok(None)=>{}
                    }
                }
                s.host_top();cx.notify();
            });
        }).detach();
        cx.notify();
    }
}

fn actions()->Div{h_flex().w_full().min_w_0().flex_wrap().gap_2()}

impl Workspace{
    pub(super) fn host_settings(&self,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let book=&d.saved_hosts;
        let v=&self.preferences.hosts;
        let mut body=v_flex().min_w_0().gap_3();
        if !matches!(book.state,State::Open){
            return body.child(caption(if matches!(book.state,State::Loading){"Opening saved hosts…"}
                else{"Couldn’t open the host directory. Check local storage and reopen Cloak."},cx));
        }
        if book.unreadable>0&&matches!(v.screen,Screen::List){
            body=body.child(caption(format!("Couldn’t open {}. The original files are unchanged.",
                count(book.unreadable,"host","hosts")),cx));
        }
        if let Some(status)=v.status{
            body=body.child(LiveRegion::new("host-status",status).text_sm());
        }
        let idle=!v.writing&&v.request.is_none();
        let back=|label:&'static str,id:Option<Uuid>|button("host-back",label).ghost().icon(Glyph::ChevronLeft)
            .disabled(v.writing).on_click(cx.listener(move|s,_,w,cx|s.view_host(id,w,cx)));
        let commit=|label:&'static str|button("host-save",if v.writing{"Saving…"}else{label}).primary().disabled(!idle||book.writing)
            .on_click(cx.listener(|s,_,w,cx|s.submit_device(w,cx)));
        match &v.screen{
            Screen::List=>{
                body=body.child(actions()
                    .child(button("host-add","Add host").primary().icon(Glyph::Plus).on_click(cx.listener(|s,_,w,cx|s.edit_device(None,w,cx))))
                    .child(self.link("remote-guide","Read guide",Area::Help.at("cloak/devices-and-mobile"),cx).ghost()))
                    .child(caption("Keep model lists for your devices in this encrypted workspace. Saving an address doesn’t connect, send chats or start a service.",cx));
                if book.rows.is_empty(){
                    return body.child(panel(cx).p_4().gap_2()
                        .child(section("No hosts saved"))
                        .child(caption("Add a server you control, then check its model list or import one from a JSON file.",cx)));
                }
                let query=v.filter.query(cx);
                let mut matches:Vec<_>=book.rows.values().filter(|h|h.url.contains(&query)||h.label.to_lowercase().contains(&query)).collect();
                matches.sort_by_cached_key(|h|(h.title().to_lowercase(),&h.url));
                let (tools,page)=v.filter.page(&matches,self.narrow,cx);
                body=body.child(section(count(book.rows.len(),"host","hosts"))).child(tools);
                if page.is_empty(){return body;}
                body.child(panel(cx).children(page.iter().enumerate().map(|(index,h)|{
                    let id=h.id;
                    let mut note=if h.label.is_empty(){String::new()}else{format!("{}\n",h.url)};
                    note.push_str(h.source().name());
                    if let Some(saved)=&h.saved{note.push_str(&format!("\nSaved · {} · {}",count(saved.models.len(),"model","models"),
                        saved.when.with_timezone(&chrono::Local).format("%b %-d, %Y %H:%M")));}
                    else{note.push_str(" · No saved list");}
                    v_flex().when(index>0,|a|a.child(divider(cx)))
                        .child(row(if h.label.is_empty(){h.title().to_owned()}else{middle(h.title(),if self.narrow{34}else{70})},note,button(("host-open",index),"Open")
                            .accessibility_label(format!("Open {}",h.title()))
                            .on_click(cx.listener(move|s,_,w,cx|s.view_host(Some(id),w,cx))),self.narrow,cx))
                })))
            }
            Screen::Edit(form)=>{
                let current=form.prior.as_ref();
                let candidate=form.read(cx).and_then(|new|book.validate(current,Some(&new)).map(|_|new));
                let stale=current.is_some_and(|prior|!book.current(prior));
                let address_entered=!form.url.read(cx).value().trim().is_empty();
                let mut editor=panel(cx).p_4().gap_2()
                    .child(section("Name · Optional"))
                    .child(Textarea::new(&form.label).text_align(TextAlign::Left)
                        .accessibility_id("host-name").aria_label("Optional host name").disabled(!idle))
                    .child(section("Server address"))
                    .child(Textarea::new(&form.url).text_align(TextAlign::Left)
                        .accessibility_id("host-url").aria_label("Server address").disabled(!idle))
                    .child(caption("Use HTTPS for a device you control. A tunnel on this computer can use http://127.0.0.1 with its port. Keep credentials out of both fields.",cx))
                    .child(divider(cx))
                    .child(actions().child(Switch::new("host-tor").small().checked(form.tor).disabled(!idle)
                        .accessibility_label("Require Tor for host checks")
                        .on_change(cx.listener(|s,&on,_,cx|{
                            if let Screen::Edit(f)=&mut s.preferences.hosts.screen{f.tor=on;}
                            s.preferences.hosts.status=None;cx.notify();
                        })))
                        .child(section("Require Tor")))
                    .child(caption("For public HTTPS hosts only. The address is resolved through Tor.",cx));
                if !v.writing{
                    match &candidate{
                        Ok(h)=>{
                            editor=editor.child(section("Check destination")).child(caption(format!("{} · {}/v1/models",h.source().name(),h.url),cx));
                            if current.is_some_and(|prior|prior.saved.is_some())&&h.saved.is_none(){
                                editor=editor.child(caption("Changing the route or address removes the old saved model list.",cx));
                            }
                        }
                        Err(msg) if address_entered&&v.status.is_none()=>editor=editor.child(caption(*msg,cx).text_color(cx.theme().danger)),
                        _=>{}
                    }
                }
                body.child(section(if current.is_some(){"Edit host"}else{"Add host"}))
                    .child(editor)
                    .child(actions()
                        .child(commit("Save host").disabled(!idle||candidate.is_err()))
                        .child(back("Cancel",current.map(|h|h.id).filter(|id|book.rows.contains_key(id))))
                        .when(stale,|a|a.child(caption("Cancel to reopen the latest copy.",cx))))
            }
            Screen::Forget(host)=>{
                let prompt=panel(cx).p_4().gap_2().child(section("Forget this host?"))
                    .child(div().text_sm().child(host.title().to_owned()))
                    .child(caption(format!("{}\nRemove its address and saved model list from this device. Nothing changes on the server.",host.url),cx))
                    .child(actions().child(commit("Forget").disabled(!idle||book.writing||!book.current(host)))
                        .child(back("Cancel",book.rows.contains_key(&host.id).then_some(host.id))));
                body.child(prompt).when(!book.current(host),|v|v.child(caption(CONFLICT,cx)))
            }
            Screen::Detail(id)=>{
                let id=*id;
                body=body.child(actions().child(back("All hosts",None)));
                let Some(host)=book.rows.get(&id)else{return body.child(caption("This host was removed in another window.",cx));};
                let mut detail=panel(cx).p_4().gap_2()
                    .child(section(host.title().to_owned()))
                    .child(caption(format!("{} · {}/v1/models",host.source().name(),host.url),cx));
                if let Some((_,preview))=&v.preview{
                    detail=detail.child(actions().child(commit("Save list"))
                        .child(button("host-discard","Discard").disabled(!idle)
                            .on_click(cx.listener(move|s,_,w,cx|s.view_host(Some(id),w,cx)))))
                        .child(caption(if host.saved.is_some(){"Saving replaces the list on this device."}
                            else{"Save an encrypted copy to view it offline."},cx));
                    body=body.child(detail).child(section("Preview"));
                    return body.child(self.device_models(preview,host.saved.as_deref(),cx));
                }
                if let Some(current)=&v.request{
                    detail=detail.child(actions()
                        .child(section(if current.path==Read::File{"Opening list…"}else{"Checking models…"}))
                        .child(button("host-stop","Stop").on_click(cx.listener(|s,_,_,cx|{s.preferences.hosts.stop();cx.notify();}))));
                }else{
                    let route=host.route(d);
                    let check=host.clone();
                    let import=host.clone();
                    let edit=host.clone();
                    let forget=host.clone();
                    detail=detail.child(actions()
                        .when(route.is_ok(),|a|a.child(button("host-check",if host.tor{"Check via Tor"}else{"Check models"}).primary()
                            .on_click(cx.listener(move|s,_,w,cx|s.host_catalog(check.clone(),false,w,cx)))))
                        .child(button("host-import","Import list…").when(route.is_err(),|b|b.primary())
                            .on_click(cx.listener(move|s,_,w,cx|s.host_catalog(import.clone(),true,w,cx))))
                        .child(button("host-edit","Edit").on_click(cx.listener(move|s,_,w,cx|s.edit_device(Some(edit.clone()),w,cx))))
                        .child(button("host-forget","Forget…").ghost().on_click(cx.listener(move|s,_,_,cx|{
                            s.preferences.hosts.navigate(Screen::Forget(forget.clone()));s.host_top();cx.notify();
                        }))))
                        .child(caption(route.err().unwrap_or("A check sends one request for model names. No chats, files or account details are sent."),cx))
                        .child(caption("Import a /v1/models JSON response up to 1 MiB without contacting the host.",cx));
                }
                body=body.child(detail);
                if let Some(saved)=&host.saved{
                    body.child(section("Saved list")).child(self.device_models(saved,None,cx))
                }else{body.child(caption("No model list saved for this host.",cx))}
            }
        }
    }

    fn device_models(&self,catalog:&Catalog,prior:Option<&Catalog>,cx:&Context<Self>)->Div{
        let v=&self.preferences.hosts;
        let query=v.models.query(cx);
        let changed=prior.is_some()&&v.changes_only;
        let mut view=v_flex().min_w_0().gap_3().child(section(catalog.summary()))
            .child(caption(if catalog.source==Source::File{"From a file you selected. The server and its capabilities haven’t been verified."}
                else{"Reported by this host at the time shown. Model availability and features can change."},cx));
        if catalog.skipped>0{
            view=view.child(caption(format!("Skipped {} with missing, invalid, repeated or conflicting IDs.",count(catalog.skipped,"entry","entries")),cx));
        }
        if let Some(before)=prior{
            view=view.child(actions().child(caption(catalog.changes(before),cx))
                .child(button("host-diff",if changed{"All models"}else{"See changes"})
                    .on_click(cx.listener(|s,_,_,cx|{
                        let v=&mut s.preferences.hosts;v.changes_only=!v.changes_only;v.expanded=None;v.models.reset();cx.notify();
                    }))));
        }
        if catalog.models.is_empty()&&!changed{return view.child(caption("No models listed.",cx));}
                // Keep page candidates as references. Only the visible page and active searches need labels.
        let previous=prior.filter(|_|changed);
        let describe=|id:&String|{
            match (catalog.models.get(id),previous.and_then(|p|p.models.get(id))){
                (Some(now),Some(old))=>format!("Previously · {}\nNow · {}",old.description(),now.description()),
                (Some(now),None) if changed=>format!("Added · {}",now.description()),
                (Some(now),None)=>now.description(),
                (_,Some(old))=>format!("Absent from this list · {}",old.description()),
                _=>String::new(),
            }
        };
        let mut matches:Vec<_>=catalog.models.iter().filter(|(id,m)|previous.is_none_or(|p|p.models.get(*id)!=Some(*m))).map(|(id,_)|id).collect();
        if let Some(before)=previous{matches.extend(before.models.keys().filter(|id|!catalog.models.contains_key(*id)));}
        if !query.is_empty(){matches.retain(|id|id.to_lowercase().contains(&query)||describe(id).to_lowercase().contains(&query));}
        if matches.is_empty()&&query.is_empty(){return view.child(caption("The two lists match.",cx));}
        let (controls,items)=v.models.page(&matches,self.narrow,cx);
        view=view.child(controls);
        if items.is_empty(){return view;}
        view.child(panel(cx).children(items.iter().enumerate().map(|(i,&id)|{
            let preview=middle(id,if self.narrow{34}else{72});
            let expanded=v.expanded.as_ref()==Some(id);
            let text=id.clone();
            let controls=h_flex().gap_1().flex_shrink_0()
                .when(preview!=*id,|a|{
                    let next=(!expanded).then(||text.clone());
                    a.child(tool(("host-reveal",i),if expanded{Glyph::ChevronUp}else{Glyph::ChevronDown},
                        if expanded{"Hide full model ID"}else{"Show full model ID"}).on_click(cx.listener(move|s,_,_,cx|{
                            s.preferences.hosts.expanded=next.clone();cx.notify();
                        })))
                })
                .child(tool(("host-copy-model",i),Glyph::Copy,"Copy model ID")
                    .on_click(cx.listener(move|s,_,_,cx|{copy(text.clone(),cx);s.notice("Model ID copied.",cx);})));
            v_flex().when(i>0,|a|a.child(divider(cx)))
                .child(row(preview,describe(id),controls,self.narrow,cx))
                .when(expanded,|a|a.child(div().px_4().pb_3().child(self.text_sections("host-id",id,cx))))
        })))
    }
}
