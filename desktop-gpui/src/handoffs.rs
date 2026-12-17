use crate::{Area,Workspace,ui::*,agent_home::{self,Operation,Document}};
use chrono::{DateTime,Utc,Local};
use cloak_core::agent_home::{ProjectContextPack as Pack,Proposal,ProposalStatus as Status};
use gpui_kit::component::input::{Textarea,TextareaState};
use std::collections::BTreeMap;
use uuid::Uuid;

struct Editor{
    pack:Pack,
    handoff:bool,
    name:Entity<InputState>,
    body:Entity<TextareaState>,
}
#[derive(PartialEq,Clone,Copy)]
enum Shelf{Packs,Pending,Decided}

pub struct Handoffs{
    packs:Browse,history:Browse,pending:Browse,related:Browse,projects:Browse,artifacts:Browse,
    editors:BTreeMap<Option<String>,Editor>,
    request:Option<(Uuid,u64)>,
    document:Option<Result<Document,String>>,
    importing:bool,
    shelf:Shelf,
    section:Option<(Uuid,usize)>,
}

impl Handoffs{
    pub fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        Self{packs:Browse::new(w,cx),artifacts:Browse::new(w,cx),history:Browse::new(w,cx),projects:Browse::new(w,cx),pending:Browse::new(w,cx),related:Browse::new(w,cx),
            editors:BTreeMap::new(),request:None,document:None,importing:false,shelf:Shelf::Packs,section:None}
    }
}
fn date(t:DateTime<Utc>)->String{t.with_timezone(&Local).format("%b %-d, %H:%M:%S").to_string()}
fn page(id:Uuid)->crate::navigation::Route{Area::Apps.at("home").detail(id.to_string())}
fn new_pack(name:String)->Pack{
    Pack{project_id:Uuid::new_v4(),name,pack_version:1,pack_sha256:String::new(),approved_folders:vec![],
        output_folder:None,private_terms:vec![],local_notes:String::new(),allowed_providers:vec![],
        max_task_cost_micro_usd:None,handoff_artifacts:vec![],updated_at:Utc::now()}
}

impl Workspace{
    pub fn sync_handoff(&mut self,cx:&mut Context<Self>){
        let d=self.desk.read(cx);
        let view=&mut self.apps.handoffs;
        let Some(id)=self.route.detail.as_deref().filter(|_|self.route.area==Area::Apps&&self.route.key=="home")
            .and_then(|s|Uuid::parse_str(s).ok()) else{view.document=None;view.request=None;return;};
        let request=(id,d.home.revision);
        if d.home.loading||view.request==Some(request){return;}
        view.document=None;view.request=Some(request);
        let pack=d.home.packs.iter().find(|p|p.handoff_artifacts.iter().any(|a|a.artifact_id==id)).map(|p|p.project_id);
        if pack.is_none()&&!d.home.proposals.iter().any(|p|p.proposal_id==id&&p.status==Status::Pending){return;}
        let root=d.host.root.clone();
        let read=d.archive.run(move|_|agent_home::inspect(&root,pack,id).map_err(agent_home::describe));
        cx.spawn(async move|weak,cx|{
            if let Ok(result)=read.recv().await{
                let _=weak.update(cx,|s,cx|{
                    let v=&mut s.apps.handoffs;
                    if v.request==Some(request){v.document=Some(result);cx.notify();}
                });
            }
        }).detach();
    }

    fn submit_handoff(&mut self,op:Operation,w:&mut Window,cx:&mut Context<Self>){
        let route=self.route.clone();
        let Some(result)=self.desk.update(cx,|d,cx|d.run_home(op,cx))else{return;};
        cx.spawn_in(w,async move|weak,cx|{
            let next=result.recv().await;
            let _=weak.update_in(cx,|s,w,cx|{
                if next.is_ok(){s.apps.handoffs.editors.remove(&route.detail);}
                if s.route==route{
                    if let Ok((id,note))=next{s.go(page(id),w,cx);s.notice(note,cx);}
                    s.scroll.set_offset(point(px(0.),px(0.)));
                }
                cx.notify();
            });
        }).detach();
    }

    fn handoff_editor(&mut self,pack:Pack,draft:Option<(String,String)>,w:&mut Window,cx:&mut Context<Self>){
        let handoff=draft.is_some();
        let (title,content)=draft.unwrap_or_else(||(pack.name.clone(),pack.local_notes.clone()));
        let name=cx.new(|cx|InputState::new(w,cx).default_value(title).placeholder(if handoff{"Handoff title"}else{"Project name"}));
        let body=cx.new(|cx|TextareaState::new(w,cx).auto_grow(4,12).default_value(content)
            .placeholder(if handoff{"What changed? What still needs work?"}else{"Context you want approved apps to see"}));
        cx.subscribe(&name,|_,_,event,cx|if matches!(event,InputEvent::Change){cx.notify();}).detach();
        cx.subscribe(&body,|_,_,event,cx|if matches!(event,InputEvent::Change){cx.notify();}).detach();
        name.update(cx,|f,cx|f.focus(w,cx));
        self.apps.handoffs.editors.insert(self.route.detail.clone(),Editor{pack,handoff,name,body});
        self.apps.handoffs.importing=false;
        self.scroll.set_offset(point(px(0.),px(0.)));
        cx.notify();
    }

    fn edit_pack_form(&self,editor:&Editor,cx:&Context<Self>)->Div{
        let home=&self.desk.read(cx).home;
        let h=editor.handoff;
        let pack=editor.pack.clone();
        let exists=!pack.pack_sha256.is_empty();
        let stale=exists&&home.pack(pack.project_id).is_none_or(|p|p.pack_sha256!=pack.pack_sha256);
        let label=editor.name.read(cx).value().trim().to_owned();
        let content=editor.body.read(cx).value();
        let max=if h{120}else{80};
        let long=label.chars().count()>max||content.len()>65536;
        let can_save=!label.is_empty()&&!long&&(!h||!content.trim().is_empty())&&!stale&&!home.saving;
        let title=if h{"Draft a handoff"}else if exists{"Edit project pack"}else{"New project pack"};
        let note=if h{format!("{} · Review the exact text before saving to the pack.",pack.name)}
            else{"A pack is a separate local copy. Apps approved to read projects can see its notes and handoffs. Keep sensitive details out.".into()};
        let mut form=panel(cx).p_4().gap_3().child(section(title)).child(caption(note,cx))
            .child(Input::new(&editor.name).aria_label(if h{"Handoff title"}else{"Project name"}).id("pack-name"))
            .child(Textarea::new(&editor.body).aria_label(if h{"Handoff text"}else{"Project notes"}))
            .child(caption(format!("{} / {max} title characters · {} / 65,536 bytes",label.chars().count(),number(content.len())),cx)
                .when(long,|v|v.text_color(cx.theme().danger)));
        if stale{form=form.child(caption("The pack changed in another window. Copy your draft before reopening the latest version.",cx).text_color(cx.theme().danger));}
        let body=content.trim().to_owned();
        form.child(h_flex().flex_wrap().gap_2().justify_end().child(button("cancel-pack","Cancel").disabled(home.saving)
            .on_click(cx.listener(|s,_,_,cx|{s.apps.handoffs.editors.remove(&s.route.detail);cx.notify();})))
            .child(button("save-pack",if h{"Preview"}else{"Save pack"}).primary().disabled(!can_save)
                .on_click(cx.listener(move|s,_,w,cx|{
                    let op=if h{Operation::Propose(pack.project_id,pack.pack_sha256.clone(),label.clone(),body.clone())}
                        else{Operation::Update(Pack{name:label.clone(),local_notes:body.clone(),..pack.clone()})};
                    s.submit_handoff(op,w,cx);
                }))))
    }
pub fn agent_home(&self,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let home=&d.home;
        let view=&self.apps.handoffs;
        let mut body=stack();
        if let Some(error)=&home.error{body=body.child(caption(error.clone(),cx).text_color(cx.theme().danger));}
        if let Some(editor)=view.editors.get(&self.route.detail){return body.child(self.edit_pack_form(editor,cx));}
        let id=self.route.detail.as_deref().and_then(|s|Uuid::parse_str(s).ok());
        let refresh=button("home-refresh","Refresh").ghost().icon(Glyph::RefreshCw).disabled(home.saving||home.loading)
            .on_click(cx.listener(|s,_,_,cx|s.desk.update(cx,|d,cx|{d.home.error=None;d.reload_home(cx);})));
        let mut header=h_flex().gap_2().flex_wrap().justify_between();
        if id.is_some(){header=header.child(self.link("all-packs","Project packs",Area::Apps.at("home"),cx).icon(Glyph::ArrowLeft).ghost());}
        else{
            let pending=home.proposals.iter().filter(|p|p.status==Status::Pending).count();
            let mut tabs=h_flex().min_w_0().gap_1().flex_wrap();
            for (i,(shelf,label)) in [(Shelf::Packs,"Packs".to_owned()),(Shelf::Pending,format!("Review ({pending})")),(Shelf::Decided,"Decisions".into())].into_iter().enumerate(){
                tabs=tabs.child(button(("home-shelf",i),label).when_else(shelf==view.shelf,|b|b.primary(),|b|b.ghost())
                    .on_click(cx.listener(move|s,_,_,cx|{
                        s.apps.handoffs.shelf=shelf;
                        s.scroll.set_offset(point(px(0.),px(0.)));
                        cx.notify();
                    })));
            }
            header=header.child(tabs);
        }
        body=body.child(header.child(refresh));
        if home.loading||home.saving{return body.child(caption(if home.loading{"Opening the latest records…"}else{"Saving locally…"},cx));}
        if let Some(id)=id{
            if let Some(pack)=home.pack(id){return body.child(self.pack_detail(pack,cx));}
            if let Some(p)=home.proposals.iter().find(|p|p.proposal_id==id){return body.child(self.review_handoff(p,cx));}
            if let Some(pack)=home.packs.iter().find(|p|p.handoff_artifacts.iter().any(|a|a.artifact_id==id)){
                return body.child(self.saved_handoff(pack,cx));
            }
            return body.child(caption("This item is no longer in Agent Home.",cx));
        }
        if view.shelf!=Shelf::Packs{return body.child(self.proposals(None,cx));}
        let mut actions=h_flex().gap_2().flex_wrap().child(button("make-pack","New pack").primary().icon(Glyph::Plus)
            .on_click(cx.listener(|s,_,w,cx|s.handoff_editor(new_pack(String::new()),None,w,cx))));
        if !d.files.data.projects.is_empty(){
            actions=actions.child(button("from-project",if view.importing{"Close projects"}else{"From project"})
                .on_click(cx.listener(|s,_,_,cx|{s.apps.handoffs.importing=!s.apps.handoffs.importing;cx.notify();})));
        }
        body=body.child(caption("Give approved apps a shared project brief. Review each handoff before it becomes part of the pack.",cx)).child(actions);
        if view.importing{return body.child(self.from_project(cx));}
        if home.packs.is_empty(){
            return body.child(panel(cx).p_4().gap_2().child(section("Start with a project name"))
                .child(caption("Add only the notes you want to share. Connected apps need permission to read your projects or suggest handoffs.",cx))
                .child(h_flex().child(self.link("home-grants","Review permissions",Area::Apps.at("permissions"),cx).ghost())));
        }
        let q=view.packs.query(cx);
        let items=home.packs.iter().filter(|p|p.name.to_lowercase().contains(&q)).collect::<Vec<_>>();
        let (tools,slice)=view.packs.page(&items,self.narrow,cx);
        if home.packs.len()>12||!q.is_empty(){body=body.child(div().id("home-packs-filter").child(tools));}
        let mut list=panel(cx);
        for (i,p)in slice.iter().enumerate(){
            if i>0{list=list.child(divider(cx));}
            let info=format!("{} · Version {} · {}",count(p.handoff_artifacts.len(),"handoff","handoffs"),p.pack_version,date(p.updated_at));
            list=list.child(row(p.name.clone(),info,self.link(("open-pack",i),"Open",page(p.project_id),cx),self.narrow,cx));
        }
        if !slice.is_empty(){body=body.child(list);}
        body
    }

    fn from_project(&self,cx:&Context<Self>)->Div{
        let projects=&self.desk.read(cx).files.data.projects;
        let view=&self.apps.handoffs.projects;
        let mut body=stack().child(caption("Choose the starting text for a separate pack. Changes won’t sync. Folder access and private words stay with the original.",cx));
        let q=view.query(cx);
        let items=projects.iter().filter(|p|p.name.to_lowercase().contains(&q)).collect::<Vec<_>>();
        let (tools,slice)=view.page(&items,self.narrow,cx);
        if projects.len()>12||!q.is_empty(){body=body.child(div().id("home-project-filter").child(tools));}
        let mut list=panel(cx);
        for (i,p)in slice.iter().enumerate(){
            if i!=0{list=list.child(divider(cx));}
            let name=p.name.clone();
            let mut controls=h_flex().gap_2().flex_wrap().child(button(("project-title",i),"Name only")
                .on_click(cx.listener(move|s,_,w,cx|s.handoff_editor(new_pack(name.clone()),None,w,cx))));
            if !p.local_notes.is_empty(){
                let mut pack=new_pack(p.name.clone());
                pack.local_notes=p.local_notes.clone();
                controls=controls.child(button(("project-notes",i),"Include notes")
                    .on_click(cx.listener(move|s,_,w,cx|s.handoff_editor(pack.clone(),None,w,cx))));
            }
            list=list.child(row(brief(&p.name,75),count(p.local_notes.chars().count(),"character","characters"),controls,self.narrow,cx));
        }
        if !slice.is_empty(){body=body.child(list);}
        body
    }
fn proposals(&self,project:Option<Uuid>,cx:&Context<Self>)->Div{
        let view=&self.apps.handoffs;
        let home=&self.desk.read(cx).home;
        let show_past=view.shelf==Shelf::Decided&&project.is_none();
        let search=if project.is_some(){&view.related}else if show_past{&view.history}else{&view.pending};
        let q=search.query(cx);
        let group=home.proposals.iter().filter(|p|project.is_none_or(|pid|p.project_id==Some(pid))&&(p.status!=Status::Pending)==show_past).collect::<Vec<_>>();
        if group.is_empty(){
            return panel(cx).p_4().child(caption(if show_past{"Decisions appear here when a review closes."}else{"No handoffs awaiting review."},cx));
        }
        let mut body=v_flex().w_full().min_w_0().gap_3();
        if project.is_some(){body=body.child(section("Needs review"));}
        let rows=group.iter().filter(|p|p.plain_english_summary.to_lowercase().contains(&q)).collect::<Vec<_>>();
        let (tools,slice)=search.page(&rows,self.narrow,cx);
        if group.len()>12||!q.is_empty(){body=body.child(div().id("proposals-filter").child(tools));}
        let mut list=panel(cx);
        for (i,p) in slice.iter().enumerate(){
            if i!=0{list=list.child(divider(cx));}
            let state=match p.status{
                Status::Pending=>home.paused_reason(p).map_or_else(||format!("Ends {}",date(p.expires_at)),str::to_owned),
                Status::Approved=>"Saved".into(),Status::Rejected=>"Declined".into(),Status::Expired=>"Expired".into(),Status::Stale=>"Outdated".into(),
            };
            list=list.child(row(brief(&p.plain_english_summary,168),state,
                self.link(("review-draft",i),if show_past{"Details"}else{"Review"},page(p.proposal_id),cx),self.narrow,cx));
        }
        if !slice.is_empty(){body=body.child(list);}
        body
    }

    fn pack_detail(&self,pack:&Pack,cx:&Context<Self>)->Div{
        let edit=pack.clone();
        let write=pack.clone();
        let id=pack.project_id;
        let actions=h_flex().gap_2().flex_wrap().child(button("make-handoff","Draft handoff").primary()
            .on_click(cx.listener(move|s,_,w,cx|s.handoff_editor(write.clone(),Some(Default::default()),w,cx))))
            .child(button("edit-pack","Edit pack").on_click(cx.listener(move|s,_,w,cx|s.handoff_editor(edit.clone(),None,w,cx))))
            .child(button("copy-pack-id","Copy ID").ghost().icon(Glyph::Copy).on_click(cx.listener(move|s,_,_,cx|{
                copy(id.to_string(),cx);s.notice("Project ID copied",cx);
            })));
        let mut body=stack().child(section(pack.name.clone())).child(caption(format!("Version {} · Updated {}",pack.pack_version,date(pack.updated_at)),cx))
            .child(actions);
        let count=self.desk.read(cx).home.proposals.iter().filter(|p|p.project_id==Some(id)&&p.status==Status::Pending).count();
        let default=if !pack.handoff_artifacts.is_empty(){0}else if count>0{1}else{2};
        let current=self.apps.handoffs.section.filter(|(pack,_)|*pack==id).map_or(default,|(_,index)|index);
        let mut tabs=h_flex().gap_1().flex_wrap();
        for (i,label) in [format!("Saved ({})",pack.handoff_artifacts.len()),format!("Review ({count})"),"Notes".into()].into_iter().enumerate(){
            tabs=tabs.child(button(("pack-tab",i),label).when_else(i==current,|b|b.primary(),|b|b.ghost())
                .on_click(cx.listener(move|s,_,_,cx|{s.apps.handoffs.section=Some((id,i));cx.notify();})));
        }
        body=body.child(tabs);
        if current==1{return body.child(self.proposals(Some(id),cx));}
        if current==2{
            if pack.local_notes.is_empty(){return body.child(caption("Edit the pack to add shared notes.",cx));}
            return body.child(panel(cx).p_4().child(self.text_sections(&id.to_string(),&pack.local_notes,cx)));
        }
        if pack.handoff_artifacts.is_empty(){return body.child(caption("Approved proposals appear here, with a local file and a signed receipt.",cx));}
        let view=&self.apps.handoffs.artifacts;
        let chunks=&pack.handoff_artifacts;
        let q=view.query(cx);
        let items=chunks.iter().filter(|p|p.title.to_lowercase().contains(&q)).collect::<Vec<_>>();
        let (tools,slice)=view.page(&items,self.narrow,cx);
        if chunks.len()>12||!q.is_empty(){body=body.child(div().id("handoff-filter").child(tools));}
        let mut list=panel(cx);
        for (i,a)in slice.iter().enumerate(){
            if i!=0{list=list.child(divider(cx));}
            let info=format!("{} · {} · {} bytes",brief(&a.created_by_principal,56),date(a.created_at),number(a.bytes));
            list=list.child(row(a.title.clone(),info,self.link(("saved-note",i),"Open",page(a.artifact_id),cx),self.narrow,cx));
        }
        if !slice.is_empty(){body=body.child(list);}
        body
    }

    fn review_handoff(&self,p:&Proposal,cx:&Context<Self>)->Div{
        let home=&self.desk.read(cx).home;
        let mut body=stack().child(section(p.plain_english_summary.clone()));
        let pack=p.project_id.and_then(|id|home.pack(id));
        if let Some(pack)=pack{body=body.child(h_flex().child(self.link("parent-pack","Open pack",page(pack.project_id),cx)));}
        if p.status!=Status::Pending{
            let state=match p.status{Status::Rejected=>"Declined",Status::Approved=>"Approved",Status::Expired=>"Expired",_=>"Outdated"};
            return body.child(caption(format!("{state} · {}",p.destination_label),cx));
        }
        let reason=home.paused_reason(p);
        let note=reason.map_or_else(||format!("Save to {} · Review by {}",p.destination_label,date(p.expires_at)),
            |why|format!("{why} Start a new review to save this text."));
        body=body.child(caption(note,cx));
        let declined=p.clone();
        let mut buttons=h_flex().gap_2().flex_wrap().child(button("decline-handoff","Decline").text_color(cx.theme().danger)
            .on_click(cx.listener(move|s,_,w,cx|s.submit_handoff(Operation::Decline(declined.clone()),w,cx))));
        match &self.apps.handoffs.document{
            Some(Ok(Document::Preview(preview))) if preview.verified&&preview.proposal==*p=>{
                body=body.child(panel(cx).p_4().gap_2().child(section(preview.title.clone()))
                    .child(caption(format!("{} · {} bytes",brief(&preview.proposer.label,80),number(preview.content.len())),cx))
                    .child(self.text_sections(&p.proposal_id.to_string(),&preview.content,cx)));
                if p.redacted_term_count>0{body=body.child(caption(format!("Contains {} private term matches. Review the text before saving.",p.redacted_term_count),cx));}
                if reason.is_none(){
                    let proposal=p.clone();
                    buttons=buttons.child(button("approve-handoff","Approve & save").primary().on_click(cx.listener(move|s,_,w,cx|{
                        s.submit_handoff(Operation::Approve(proposal.clone()),w,cx);
                    })));
                }
                if reason.is_some()&&pack.is_some(){
                    let id=p.proposal_id;
                    buttons=buttons.child(button("rewrite-handoff","Review again").primary().on_click(cx.listener(move|s,_,w,cx|{
                        s.submit_handoff(Operation::Renew(id),w,cx);
                    })));
                }
            }
            Some(Err(error))=>body=body.child(caption(error.clone(),cx).text_color(cx.theme().danger)),
            Some(Ok(_))=>body=body.child(caption("The proposal changed. Refresh to review it.",cx)),
            None=>body=body.child(caption("Checking the submitted draft…",cx)),
        }
        body.child(buttons)
    }

    fn saved_handoff(&self,pack:&Pack,cx:&Context<Self>)->Div{
        let mut body=stack().child(section(pack.name.clone())).child(h_flex().child(self.link("parent-pack","Open pack",page(pack.project_id),cx)));
        match &self.apps.handoffs.document{
            Some(Ok(Document::Saved(data)))=>{
                let artifact=&data.artifact;
                let root=&self.desk.read(cx).host.root;
                let path=pack.output_folder.as_ref().map(std::path::PathBuf::from)
                    .unwrap_or_else(||root.join("agent-home/packs").join(pack.project_id.to_string()).join("handoffs")).join(&artifact.file_name);
                let meta=format!("Checked against the signed receipt · {} · {}",date(artifact.created_at),number(artifact.bytes));
                let receipt=artifact.receipt_id.to_string();
                let source=crate::chat::Source{origin:None,from_project:None,name:artifact.file_name.clone(),text:data.content.clone()};
                body=body.child(panel(cx).p_4().gap_2().child(section(artifact.title.clone())).child(caption(format!("{meta} bytes"),cx))
                    .child(self.text_sections(&artifact.artifact_id.to_string(),&data.content,cx)))
                    .child(h_flex().flex_wrap().gap_2()
                        .child(button("ask-handoff","Ask with a copy").primary().on_click(cx.listener(move|s,_,w,cx|{
                            s.local_draft(String::new(),vec![source.clone()],w,cx);
                        })))
                        .child(button("reveal-handoff","Show file").icon(Glyph::FolderSearch).on_click(move|_,_,cx|cx.reveal_path(&path)))
                        .child(button("copy-receipt","Copy receipt ID").on_click(cx.listener(move|s,_,_,cx|{copy(receipt.clone(),cx);s.notice("Receipt ID copied",cx);}))));
            }
            Some(Err(err))=>body=body.child(caption(err.clone(),cx).text_color(cx.theme().danger)),
            _=>body=body.child(caption("Checking the local file and its receipt…",cx)),
        }
        body
    }
}
