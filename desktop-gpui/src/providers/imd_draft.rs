use super::*;
use crate::files::Index;
use cloak_core::{imd::{ImdController,ImdDraftCheckReply},privacy_shield::{PrivacyShield,PrivacyShieldPolicy,RedactionMap}};
use gpui_kit::component::input::{Textarea,TextareaState};

#[derive(Clone,Serialize,Deserialize,Copy,PartialEq)]
enum Kind{Report,Website,Goal}
impl Kind{
    fn name(self)->&'static str{
        match self{Self::Report=>"report",Self::Website=>"website",Self::Goal=>"research_goal"}
    }
}

#[derive(Clone,Serialize,Deserialize)]
pub(super) struct Brief{kind:Kind,body:String,url:String}
struct Review{reply:ImdDraftCheckReply,masked:String}
pub(super) struct Draft{
    kind:Kind,body:Entity<TextareaState>,url:Entity<InputState>,private:Entity<InputState>,include:bool,
    version:Option<u64>,review:Option<Result<Review,String>>,pub(super) job:Option<Task<()>>,
}
impl Draft{
    pub(super) fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        let body=cx.new(|cx|TextareaState::new(w,cx).auto_grow(4,12).placeholder("Describe the outcome, sources and acceptance criteria"));
        let url=field("","Public https:// source (optional)",w,cx);
        let private=field("","Names or terms, separated by commas",w,cx);
        cx.subscribe(&body,|s,_,e,cx|if matches!(e,InputEvent::Change){s.work.providers.imd.draft.invalidate();cx.notify();}).detach();
        for input in [&url,&private]{
            cx.subscribe(input,|s,_,e,cx|if matches!(e,InputEvent::Change){s.work.providers.imd.draft.invalidate();cx.notify();}).detach();
        }
        Self{kind:Kind::Report,body,url,private,include:false,version:None,review:None,job:None}
    }
    pub(super) fn sync(&mut self,version:u64){
        if self.version.is_some_and(|v|v!=version){self.invalidate();}
    }
    pub(super) fn open(&mut self,value:&Brief,w:&mut Window,cx:&mut Context<Workspace>){
        self.invalidate();self.kind=value.kind;
        self.body.update(cx,|f,cx|f.set_value(value.body.clone(),w,cx));
        self.url.update(cx,|f,cx|f.set_value(value.url.clone(),w,cx));
    }
    fn invalidate(&mut self){self.job=None;self.review=None;self.version=None;}
    fn value(&self,cx:&App)->Brief{
        Brief{kind:self.kind,body:self.body.read(cx).value().to_string(),url:self.url.read(cx).value().trim().to_owned()}
    }
}

impl Workspace{
    fn review_request(&mut self,cx:&mut Context<Self>){
        let f=&mut self.work.providers.imd.draft;
        f.invalidate();
        let input=f.value(cx);
        let mut terms=PrivacyShieldPolicy::parse_private_terms(&f.private.read(cx).value());
        let mut notes=Vec::new();
        let mut folders=Vec::new();
        if f.include{
            let files=&self.desk.read(cx).files;
            f.version=Some(files.version);
            if !files.state.available(){
                f.review=Some(Err("Memory is unavailable. Open Local to check access.".into()));cx.notify();return;
            }
            let data=&files.data;
            for item in data.memory.sources(){notes.push((item.name,item.text));}
            for (i,p) in data.projects.iter().enumerate(){
                terms.extend(PrivacyShieldPolicy::parse_private_terms(&p.private_terms));
                if !p.local_notes.is_empty(){notes.push((format!("Project {}",i+1),p.local_notes.clone()));}
            }
            for folder in &data.folders{
                if let Some(Index::Ready(summary,index))=files.indexes.get(&folder.generation){
                    folders.push((summary.id.clone(),index.clone()));
                }else{
                    f.review=Some(Err("A folder isn’t indexed. Refresh it in Files & Search, then try again.".into()));cx.notify();return;
                }
            }
        }
        let version=f.version;
        f.job=Some(cx.spawn(async move|weak,cx|{
            let result=smol::unblock(move||{
                for (n,(key,index)) in folders.into_iter().enumerate(){
                    let docs=index.lock().map_err(|_|"Index unavailable.")?.library_documents(&key).map_err(|_|"Couldn’t read an approved folder index.")?;
                    for (i,doc) in docs.into_iter().enumerate(){
                        let text=doc.passages.into_iter().map(|r|r.text).collect::<Vec<_>>().join("\n");
                        if !text.is_empty(){notes.push((format!("Folder {} · Document {}",n+1,i+1),text));}
                    }
                }
                let mut reply=ImdController::check_draft_disclosure(input.kind.name(),&input.body,Some(&input.url),&terms,&notes)?;
                let plain=if input.url.is_empty(){input.body}else{format!("{}\n\n{}",input.body,input.url)};
                let (scrubbed,_)=PrivacyShield::scrub_secrets(&plain);
                let mut map=RedactionMap::new();
                let (masked,matches)=map.mask(&scrubbed,&terms);
                let scan=&mut reply.disclosure_scan;
                let details=map.aliases().keys().filter(|key|!key.starts_with("[ENTITY_")).count();
                scan.pii_count=scan.pii_count.max(details);
                scan.passed&=matches==0;
                Ok::<_,String>(Review{reply,masked})
            }).await;
            let _=weak.update(cx,|s,cx|{
                let f=&mut s.work.providers.imd.draft;
                f.job=None;
                if version.is_none_or(|v|v==s.desk.read(cx).files.version){f.review=Some(result);}
                cx.notify();
            });
        }));cx.notify();
    }
    pub(super) fn imd_brief(&self,body:Div,cx:&Context<Self>)->Div{
        let f=&self.work.providers.imd.draft;
        let text=f.body.read(cx).value();
        let length=text.chars().count();
        let invalid=text.trim().is_empty()||length>8000;
        let types=select("imd-kind",&[(Kind::Report,"Report"),(Kind::Website,"Website"),(Kind::Goal,"Goal")],f.kind,cx,|s,k,_,_|{
            let draft=&mut s.work.providers.imd.draft;draft.kind=k;draft.invalidate();
        });
        let editor=Textarea::new(&f.body).accessibility_id("imd-brief").aria_label("Request brief");
        let enabled=f.include;
        let mut controls=line().child(button("imd-corpus",if enabled{"Include notes ✓"}else{"Include notes"})
            .on_click(cx.listener(|s,_,_,cx|{
                let draft=&mut s.work.providers.imd.draft;draft.include=!draft.include;draft.invalidate();cx.notify();
            })))
            .child(caption(if enabled{"Also check local memory, project notes and approved folder indexes."}
                else{"Use a one-time list of terms, or include local memory, projects and approved folders."},cx));
        if enabled{controls=controls.child(self.link("imd-privacy","Manage sources",Area::Local.at("access"),cx).ghost());}
        let review=if f.job.is_some(){
            button("imd-cancel-review","Stop checking").on_click(cx.listener(|s,_,_,cx|{s.work.providers.imd.draft.invalidate();cx.notify();}))
        }else{
            button("imd-check","Check locally").primary().disabled(invalid).on_click(cx.listener(|s,_,_,cx|s.review_request(cx)))
        };
        let save=button("imd-save","Save copy").disabled(invalid||self.work.providers.shelf.busy)
            .on_click(cx.listener(|s,_,_,cx|{
                let value=s.work.providers.imd.draft.value(cx);
                let kind=match value.kind{Kind::Report=>"Report",Kind::Website=>"Website",Kind::Goal=>"Goal"};
                s.store_copy(format!("{kind} · {} characters",number(value.body.chars().count())),shelf::Document::Brief(value),cx);
            }));
        let mut body=body.child(caption("Prepare a public brief. No posting, payment or remote check.",cx))
            .child(panel(cx).p_3().gap_2().child(types).child(editor)
                .child(line().justify_between().child(caption(format!("{} / 8,000 characters",number(length)),cx).when(length>8000,|v|v.text_color(cx.theme().danger))))
                .child(Input::new(&f.url).text_align(TextAlign::Left).id("imd-source").aria_label("Public source").small().w_full())
                .child(section("Check for private details"))
                .child(Input::new(&f.private).text_align(TextAlign::Left).id("imd-terms").aria_label("Private terms").small().w_full())
                .child(controls).child(line().child(review).child(save)));
        if let Some(result)=&f.review{
            let scan=match result{
                Err(e)=>return body.child(caption(e.clone(),cx).text_color(cx.theme().danger)),
                Ok(scan)=>scan,
            };
            let report=&scan.reply.disclosure_scan;
            let mut card=panel(cx).p_3().gap_2().child(section(if report.passed{"No matches found"}else{"Review before sharing"}));
            if !report.passed{
                card=card.child(caption(format!("{} · {} · {} · {}",count(report.secret_count,"possible secret","possible secrets"),
                    count(report.pii_count,"personal detail","personal details"),count(report.private_term_hits.len(),"private term","private terms"),
                    count(report.corpus_overlap_hits.len(),"source overlap","source overlaps")),cx));
            }
            let note=if report.corpus_overlap_hits.is_empty(){"Read the preview carefully. Automatic masking can miss details."}
                else{"Rewrite overlapping text. Automatic masking can leave entire passages intact."};
            if f.include{card=card.child(caption("Checked against available memory, project notes and approved folder indexes.",cx));}
            body=body.child(card.child(caption(note,cx)).child(self.text_sections("imd-clean",&scan.masked,cx))
                .child(line().child(clipboard("imd-copy-clean","Copy preview",scan.masked.clone(),cx))));
        }
        body
    }
}

