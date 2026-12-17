use super::{*,status::diagnostic_report};
use cloak_core::{PrivacyShieldPolicy,ScrubEngine,privacy_shield::PrivacyShield,redact_diagnostic_text};
use gpui_kit::component::input::{Textarea,TextareaState};
use regex::Regex;
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

const PREVIEW:&str="feedback-preview";
const TYPES:[(&str,&str);3]=[
    ("Problem","What did you try? What happened instead?"),
    ("Idea","What would you like to do? How would that help?"),
    ("Question","What would you like to understand?"),
];

struct Report{
    text:String,
    diagnostics:Option<String>,
    changed:bool,
}

fn normalized(text:&str)->String{
    PrivacyShield::strip_invisible_smuggling_chars(text).replace("\r\n","\n").replace('\r',"\n")
        .nfc().filter(|&c|!c.is_control()||matches!(c,'\n'|'\t')).collect()
}

impl Report{
    fn prepare(kind:&str,body:&str,terms:&str,diagnostics:Option<String>)->Result<Self,&'static str>{
        static LINK:LazyLock<Regex>=LazyLock::new(||Regex::new(r#"(?i)\b(?:[a-z][a-z0-9+.-]*://|www\.)[^\s<>"']+"#).unwrap());
        // Unquoted paths can include spaces. Hide the rest of that line to avoid leaking a filename.
        static PATH:LazyLock<Regex>=LazyLock::new(||Regex::new(
            r#"(?im)(^|[\s(='"<])(?:file:|[a-z]:|~)?[\\/][^\s<>"'][^\r\n<>"']*"#).unwrap());
        let source=normalized(body);
        let clean=source.trim();
        if clean.is_empty(){return Err("Describe the issue before reviewing your report.");}
        let clean=PATH.replace_all(clean,"$1[path]");
        let clean=LINK.replace_all(&clean,"[link]");
        let terms=normalized(terms);
        let mut private=PrivacyShieldPolicy::parse_private_terms(&terms);
        let scrub=ScrubEngine::scrub_text(&clean,true,&private);
        let mut visible=redact_diagnostic_text(&scrub.scrubbed);
        // Core aliases require at least two characters. Include single-character names
        // and embedded matches in this irreversible local preview.
        private.extend(terms.split([',',';','\n']).map(str::trim).filter(|s|s.chars().count()==1).map(str::to_owned));
        if !private.is_empty(){
            private.sort_by_key(|s|std::cmp::Reverse(s.len()));
            let pattern=private.iter().map(|s|regex::escape(s)).collect::<Vec<_>>().join("|");
            let re=Regex::new(&format!("(?i)(?:{pattern})")).map_err(|_|"Shorten the private terms list and review again.")?;
            visible=re.replace_all(&visible,"•••").into_owned();
        }
        let changed=visible!=source.trim();
        let mut text=format!("Cloak feedback v1 · {kind}\n\n{visible}\n");
        if let Some(report)=&diagnostics{text.push('\n');text.push_str(report);}
        Ok(Self{text,diagnostics,changed})
    }
}

enum Stage{
    Draft,
    Preparing{_task:Task<()>},
    Problem(&'static str),
    Ready(Report),
}

pub(super) struct Feedback{
    body:Entity<TextareaState>,
    terms:Entity<TextareaState>,
    kind:usize,
    include:bool,
    discarding:bool,
    stage:Stage,
}

impl Feedback{
    pub fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        let mut field=|hint:&'static str,min,max|{
            let text=cx.new(|cx|TextareaState::new(w,cx).auto_grow(min,max).placeholder(hint));
            cx.subscribe(&text,|s,_,event,cx|if matches!(event,InputEvent::Change){
                s.preferences.feedback.edit();cx.notify();
            }).detach();
            text
        };
        Self{body:field("Describe your experience",4,9),terms:field("Names, places, projects",1,4),
            kind:0,include:false,discarding:false,stage:Stage::Draft}
    }
    fn edit(&mut self){
        self.discarding=false;
        self.stage=Stage::Draft;
    }
    pub fn leave(&mut self){
        self.discarding=false;
        if matches!(self.stage,Stage::Preparing{..}){self.stage=Stage::Draft;}
    }
}

impl Workspace{
    fn prepare_feedback(&mut self,w:&mut Window,cx:&mut Context<Self>){
        let f=&self.preferences.feedback;
        let body=f.body.read(cx).value();
        let terms=f.terms.read(cx).value();
        let kind=TYPES[f.kind].0;
        let report=f.include.then(||diagnostic_report(self.desk.read(cx)));
        w.focus(&self.focus,cx);
        self.scroll.set_offset(point(px(0.),px(0.)));
        self.reading.remove(PREVIEW);
        let _task=cx.spawn(async move|weak,cx|{
            let result=smol::unblock(move||Report::prepare(kind,&body,&terms,report)).await;
            let _=weak.update(cx,|s,cx|{
                s.preferences.feedback.stage=match result{
                    Ok(preview)=>Stage::Ready(preview),
                    Err(message)=>Stage::Problem(message),
                };
                cx.notify();
            });
        });
        self.preferences.feedback.discarding=false;
        self.preferences.feedback.stage=Stage::Preparing{_task};
        cx.notify();
    }

    fn edit_feedback(&mut self,w:&mut Window,cx:&mut Context<Self>){
        self.preferences.feedback.edit();
        self.scroll.set_offset(point(px(0.),px(0.)));
        self.preferences.feedback.body.update(cx,|f,cx|f.focus(w,cx));
        cx.notify();
    }

    fn clear_feedback(&self,cx:&Context<Self>)->Div{
        let f=&self.preferences.feedback;
        let actions=h_flex().flex_wrap().gap_2().min_w_0();
        if f.discarding{
            return v_flex().w_full().flex_shrink_0().min_w_0().gap_2()
                .child(caption("Discard this Feedback draft?",cx).w_full().whitespace_normal())
                .child(actions.child(button("feedback-keep","Keep").on_click(cx.listener(|s,_,_,cx|{
                    s.preferences.feedback.discarding=false;cx.notify();
                })))
                .child(button("feedback-discard","Discard").danger().on_click(cx.listener(|s,_,w,cx|{
                    // New field entities also clear undo history for both inputs.
                    s.preferences.feedback=Feedback::new(w,cx);
                    s.reading.remove(PREVIEW);
                    s.edit_feedback(w,cx);
                }))));
        }
        actions.child(button("feedback-clear","Clear…").ghost().on_click(cx.listener(|s,_,_,cx|{
            s.preferences.feedback.discarding=true;cx.notify();
        })))
    }

    pub(super) fn feedback_settings(&self,cx:&Context<Self>)->Div{
        let f=&self.preferences.feedback;
        let pane=match &f.stage{
            Stage::Preparing{..}=>panel(cx).child(row("Preparing preview","Looking for private details on this device.",
                button("feedback-stop","Cancel").on_click(cx.listener(|s,_,w,cx|s.edit_feedback(w,cx))),self.narrow,cx)),
            Stage::Ready(r)=>{
                let changed=r.diagnostics.as_ref().is_some_and(|t|*t!=diagnostic_report(self.desk.read(cx)));
                panel(cx).p_4().gap_3()
                    .child(section("Review before sharing"))
                    .child(caption(if r.changed{
                        "Cloak changed the text to hide possible private details. Check the result for anything else to remove."
                    }else{"No patterns matched. Check the text for names and other private details."},cx))
                    .when(changed,|el|el.child(row("Diagnostics changed","This preview still contains the earlier values.",
                        button("feedback-refresh","Update").on_click(cx.listener(|s,_,w,cx|s.prepare_feedback(w,cx))),self.narrow,cx)))
                    .child(caption(format!("{} · Copy uses the system clipboard. Saving creates a plain text file. Both include the entire report.",crate::catalog::size(r.text.len() as u64)),cx))
                    .child(h_flex().flex_wrap().min_w_0().gap_2()
                        .child(button("feedback-edit","Edit").on_click(cx.listener(|s,_,w,cx|s.edit_feedback(w,cx))))
                        .child(button("feedback-report","Copy report").on_click(cx.listener(|s,_,_,cx|{
                            if let Stage::Ready(r)=&s.preferences.feedback.stage{
                                copy(r.text.clone(),cx);s.notice("Report copied.",cx);
                            }
                        })))
                        .child(button("feedback-save","Save file…").on_click(cx.listener(|s,_,_,cx|{
                            if let Stage::Ready(r)=&s.preferences.feedback.stage{
                                s.save_export("Cloak Feedback.txt",r.text.as_bytes().to_vec(),cx);
                            }
                        })))
                        .child(self.clear_feedback(cx)))
                    .child(row("Patchbay draft",if r.text.chars().nth(16_384).is_some(){
                        "The full report opens as an unsaved copy. Shorten it to 16,384 characters before saving in Patchbay. Nothing is sent."
                    }else{"Open the full report as an unsaved copy. Nothing is sent. Discard the copy in Patchbay."},
                        button("feedback-patchbay","New draft").on_click(cx.listener(|s,_,w,cx|{
                            let f=&s.preferences.feedback;
                            if let Stage::Ready(r)=&f.stage{
                                let title=format!("Cloak · {}",TYPES[f.kind].0);
                                let text=r.text.clone();
                                s.new_regents_draft("patchbay",title,text,w,cx);
                            }
                        })),self.narrow,cx).px_0())
                    .child(divider(cx))
                    .child(self.text_sections(PREVIEW,&r.text,cx).text_align(TextAlign::Left))
            }
            Stage::Draft|Stage::Problem(_)=>{
                let text=f.body.read(cx).value();
                let empty=text.trim().is_empty();
                let started=!text.is_empty()||!f.terms.read(cx).value().is_empty()||f.include||f.kind!=0;
                let mut v=panel(cx).p_4().gap_2().child(section("Prepare a report"));
                if let Stage::Problem(message)=f.stage{v=v.child(section(message));}
                v=v
                    .child(caption("Only this window keeps your draft. Closing it discards the text. Nothing is sent automatically.",cx))
                    .child(h_flex().flex_wrap().gap_2().py_1().children(TYPES.iter().enumerate().map(|(i,(name,_))|{
                        button(("feedback-type",i),*name).aria_selected(f.kind==i).when(f.kind==i,|b|b.primary())
                            .on_click(cx.listener(move|s,_,_,cx|{let f=&mut s.preferences.feedback;f.edit();f.kind=i;cx.notify();}))
                    })))
                    .child(section(TYPES[f.kind].1))
                    .child(Textarea::new(&f.body).text_align(TextAlign::Left).accessibility_id("feedback-body").aria_label("Feedback draft"))
                    .child(section("Additional private terms · Optional"))
                    .child(caption("Separate words or phrases with commas. Matches include parts of longer words.",cx))
                    .child(Textarea::new(&f.terms).text_align(TextAlign::Left).accessibility_id("feedback-private").aria_label("Private terms"))
                    .child(row("Include diagnostics","App version, system type, policy, local counts and status. Review the exact text before sharing.",
                        Switch::new("feedback-include").small().checked(f.include).accessibility_label("Include diagnostics")
                            .on_change(cx.listener(|s,&value,_,cx|{
                                let f=&mut s.preferences.feedback;f.edit();f.include=value;cx.notify();
                            })),self.narrow,cx).px_0());
                v.child(h_flex().gap_2().flex_wrap().min_w_0()
                    .child(button("feedback-review","Review").primary().disabled(empty)
                        .on_click(cx.listener(|s,_,w,cx|s.prepare_feedback(w,cx))))
                    .when(started,|bar|bar.child(self.clear_feedback(cx))))
                    .child(caption("Review hides likely secrets, addresses, paths and links. An unquoted path can hide the rest of its line.",cx))
            }
        };
        v_flex().min_w_0().gap_3().child(pane).child(panel(cx)
            .child(row("Private data mask","Learn how Cloak hides personal details. The guide opens locally.",
                self.link("feedback-guide","Guide",Area::Help.at("cloak/firewall"),cx),self.narrow,cx))
            .child(divider(cx))
            .child(row("Community help","Find known fixes in Patchbay. Opening the board keeps your report here.",
                self.link("feedback-board","Patchbay",Area::Regents.at("patchbay"),cx),self.narrow,cx))
            .child(divider(cx))
            .child(row("Email support","build@regents.sh",
                button("feedback-address","Copy address").on_click(cx.listener(|s,_,_,cx|{
                    copy("build@regents.sh",cx);s.notice("Support address copied.",cx);
                })),self.narrow,cx)))
    }
}
