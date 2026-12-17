use super::*;
use gpui_kit::component::{radio::{Radio,RadioGroup},switch::Switch};
use catalog::{Destination,Export,Format};

pub(super) struct Share{
    plan:Export,
    target:Option<Result<Destination,String>>,
    show_files:bool,
}

impl Workspace{
    pub(super) fn export_model(&mut self,package:Package,cx:&mut Context<Self>){
        self.model_view.inspection=None;
        self.model_view.share=Some(Share{plan:Export::new(package),target:None,show_files:false});
        self.scroll.set_offset(point(px(0.),px(0.)));
        cx.notify();
    }

    fn choose_export(&mut self,cx:&mut Context<Self>){
        let Some(share)=&self.model_view.share else{return;};
        let key=share.plan.primary.key().to_owned();
        let root=self.desk.read(cx).models.root.clone();
        let picker=cx.prompt_for_paths(PathPromptOptions{directories:true,files:false,multiple:false,prompt:Some("Choose parent folder".into())});
        self.model_view.picker=Some(cx.spawn(async move|weak,cx|{
            let result=match picker.await{
                Ok(Ok(Some(mut paths))) if !paths.is_empty()=>{
                    let path=paths.remove(0);
                    Some(smol::unblock(move||Destination::probe(&path,&root,&key)
                        .map_err(|e|catalog::describe(&e))).await)
                }
                Ok(Ok(_))=>None,
                _=>Some(Err("Couldn’t open the destination picker.".into())),
            };
            let _=weak.update(cx,|s,cx|{
                s.model_view.picker=None;
                if let Some(target)=result&&let Some(share)=s.model_view.share.as_mut(){share.target=Some(target);}
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn write_model_export(&mut self,cx:&mut Context<Self>){
        let Some(Share{plan,target:Some(Ok(dest)),..})=&self.model_view.share else{return;};
        let primary=&plan.primary;
        self.scroll.set_offset(point(px(0.),px(0.)));
        self.desk.update(cx,|d,cx|{
            if plan.current(&d.models){
                d.model_task(&primary.model.spec.id,primary.adapter,Action::Export(plan.clone(),dest.parent.clone()),cx);
            }
        });
        if let Some(share)=self.model_view.share.as_mut(){
            share.target=None;
            share.show_files=false;
        }
        cx.notify();
    }

    pub(super) fn share_panel(&self,state:&Share,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let plan=&state.plan;
        let p=&plan.primary;
        let paired=plan.adapter.is_some();
        let waiting=self.model_view.picker.is_some();
        let live=plan.current(&d.models);
        let name=plan.folder();
        let heading=if p.adapter{"Export adapter"}else{"Export model"};
        let mut body=v_flex().w_full().min_w_0().gap_3()
            .child(actions(cx).justify_between().child(section(heading))
                .child(button("export-close","Close").on_click(cx.listener(|s,_,_,cx|{
                    s.model_view.picker=None;
                    s.model_view.share=None;
                    s.scroll.set_offset(point(px(0.),px(0.)));
                    cx.notify();
                }))));
        let formats=Format::ALL.into_iter().filter(|fmt|fmt.supports(p)).collect::<Vec<_>>();
        let offers_ollama=formats.contains(&Format::Modelfile);
        let selector=RadioGroup::horizontal("export-format").w_full().min_w_0().flex_none()
            .disabled(waiting)
            .selected_index(formats.iter().position(|f|*f==plan.format))
            .children(formats.iter().enumerate().map(|(i,fmt)|Radio::new(format!("export-format-{i}")).small()
                .label(fmt.title()).disabled(paired&&*fmt==Format::Modelfile)))
            .on_change(cx.listener(move|s,&i:&usize,_,cx|{
                if let Some(state)=s.model_view.share.as_mut(){state.plan.format=formats[i];cx.notify();}
            }));
        let mut card=panel(cx).p(px(16.)).gap_2().child(selector).child(caption(plan.format.description(),cx));
        if !p.adapter&&let Some(adapter)=d.models.package(&p.model.spec.id,true).filter(|p|p.dir.is_some()){
            let note=if plan.format==Format::Modelfile{"Ollama uses the base model alone.".into()}
                else{format!("{} · {}",adapter.key(),size(adapter.bytes()))};
            card=card.child(divider(cx).mx_0()).child(caption(note,cx))
                .child(actions(cx).child(Switch::new("export-pair").small().label("Include adapter")
                    .checked(paired).disabled(waiting||plan.format==Format::Modelfile)
                    .on_change(cx.listener(move|s,&include:&bool,_,cx|{
                        if let Some(state)=s.model_view.share.as_mut(){
                            state.plan.adapter=include.then(||adapter.clone());cx.notify();
                        }
                    }))))
                .when(paired&&offers_ollama,|v|v.child(caption("To use Ollama, leave the adapter out.",cx)));
        }
        card=card.child(divider(cx).mx_0()).child(section(plan.summary()))
            .child(caption(format!("{} · Revision {}",p.repo(),review::revision(p.revision(),self.narrow)),cx))
            .child(caption("The new folder includes a source record. No chat, personal profile or account data is copied. Check the model license before sharing.",cx));
        if !live{card=card.child(div().text_sm().text_color(cx.theme().danger)
            .child("The source changed. Close this review and reopen Export from the current copy."));}
        let mut target=panel(cx).p(px(16.)).gap_2().child(section("New folder"));
        let mut writable=false;
        let detail=match &state.target{
            Some(Ok(dst))=>{
                let path=dst.parent.join(&name);
                let exported=d.catalog.exported.as_ref()==Some(&path);
                writable=!dst.taken.contains(&name)&&!exported;
                target=target.child(div().w_full().text_sm().child(path.to_string_lossy().into_owned()));
                if exported{"Already exported here. Choose another location for a second copy.".into()}
                else if !writable{"This folder already exists. Choose another parent folder.".into()}
                else if let Some(free)=dst.free{
                    if free<plan.bytes(){format!("{} free. A full copy may need a larger volume.",size(free))}
                    else{format!("{} free. Existing files stay unchanged.",size(free))}
                }else{"Free space is unavailable. Existing files stay unchanged.".into()}
            }
            Some(Err(error))=>error.clone(),
            None=>format!("Choose where to create {name}. Nothing is written until you confirm."),
        };
        let choose=if waiting{"Waiting…"}else if state.target.is_some(){"Change folder…"}else{"Choose folder…"};
        target=target.child(caption(detail,cx))
            .child(actions(cx).child(button("choose-export",choose).disabled(waiting)
                .on_click(cx.listener(|s,_,_,cx|s.choose_export(cx))))
                .when(writable,|v|v.child(button("write-export","Export copy").primary()
                    .disabled(waiting||!live||d.catalog.active.is_some())
                    .on_click(cx.listener(|s,_,_,cx|s.write_model_export(cx))))));
        body=body.child(card).child(target)
            .child(actions(cx).child(button("export-list",if state.show_files{"Hide contents"}else{"Review contents"})
                .on_click(cx.listener(|s,_,_,cx|{
                    if let Some(state)=s.model_view.share.as_mut(){state.show_files=!state.show_files;cx.notify();}
                }))));
        if state.show_files{
            let mut rows=Vec::new();
            for package in plan.packages(){
                if let Ok(files)=plan.files(package){
                    rows.extend(files.into_iter().map(|f|format!("{}\n{} · SHA-256 {}",f.path,size(f.size),review::grouped(&f.sha256))));
                }
            }
            if let Ok(extras)=plan.extras(){rows.extend(extras.into_iter().map(|(k,v)|format!("{k}\n{}",review::revision(v.trim(),self.narrow))));}
            rows.push(catalog::RECEIPT_FILE.into());
            body=body.child(panel(cx).p(px(16.)).gap_2()
                .children(rows.into_iter().map(|entry|caption(entry,cx))));
        }
        body
    }
}

