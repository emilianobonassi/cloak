use super::*;
use gpui_kit::component::input::{Textarea,TextareaState};

// One selected target and only the completed text pairs from this page.
// Dropping the page drops the editor, its undo stack and the whole transcript.
pub(super) struct Session {
    pub target:Target,
    pub prompt:Entity<TextareaState>,
    pub preview:bool,
    pub partial:String,
    pub error:Option<String>,
    exchanges:Vec<(String,String)>,
    viewing:usize,
}

impl Session {
    pub fn new(target:Target,w:&mut Window,cx:&mut Context<Workspace>)->Self{
        let prompt=cx.new(|cx|TextareaState::new(w,cx).auto_grow(2,7).placeholder("Ask a question"));
        cx.subscribe(&prompt,|s,field,event,cx|if matches!(event,InputEvent::Change){
            if let Some(session)=&mut s.model_view.server.session && session.prompt==field{
                session.error=None;
                if field.read(cx).value().trim().is_empty(){session.preview=false;}
            }
            s.reading.remove("ask-request");
            cx.notify();
        }).detach();
        Self{target,prompt,preview:false,partial:String::new(),error:None,exchanges:Vec::new(),viewing:0}
    }

    fn payload(&self,cx:&App)->Result<String,String>{
        use inference::Message;
        let mut messages=Vec::with_capacity(self.exchanges.len()*2+1);
        for (question,answer) in &self.exchanges{
            messages.push(Message::new("user",question));
            messages.push(Message::new("assistant",answer));
        }
        messages.push(Message::new("user",self.prompt.read(cx).value().to_string()));
        self.target.payload(&messages)
    }

    pub fn finish(&mut self,question:String,answer:String,w:&mut Window,cx:&mut Context<Workspace>){
        self.viewing=self.exchanges.len();
        self.exchanges.push((question,answer));
        self.prompt.update(cx,|input,cx|input.set_value("",w,cx));
    }

    fn available(&self,s:&Workspace,cx:&App)->bool{
        match self.target{
            Target::Apple=>s.model_view.server.apple.as_ref().is_some_and(|a|a.ready),
            Target::Server{..}=>!s.desk.read(cx).prefs.offline,
        }
    }
}

impl Workspace {
    pub fn open_apple(&mut self,w:&mut Window,cx:&mut Context<Self>){
        self.go(Area::Local.at("models").detail("apple"),w,cx);
        self.local_operation(Request::CheckApple,w,cx);
    }

    pub fn apple_page(&self,cx:&Context<Self>)->AnyElement{
        let state=&self.model_view.server;
        let busy=state.pending.is_some();
        let checking=busy&&!state.asking();
        let (title_text,detail)=if checking{
            ("Checking this Mac","Reading the availability of Apple’s on-device model.")
        }else if let Some(status)=&state.apple{(status.label,status.detail.as_str())}
        else{("Check availability","Apple Intelligence requires a supported Mac and macOS 26 or later.")};
        let back=if state.session.is_some(){"End & clear"}else{"All models"};
        let mut body=stack().gap_3()
            .child(h_flex().flex_row_dir(cx).justify_flex_start()
                .child(self.link("apple-back",back,Area::Local.at("models"),cx).ghost().icon(chevron(false,cx))))
            .child(title("Apple Intelligence"))
            .child(caption("Apple Foundation Models · On this Mac only. This never changes your chat model.",cx))
            .child(panel(cx).p_4().gap_2().child(section(title_text)).child(caption(detail.to_string(),cx))
                .child(h_flex().flex_row_dir(cx).justify_flex_start().flex_wrap().gap_2()
                    .when_else(checking,|v|v.child(button("stop-apple-check","Cancel").on_click(cx.listener(|s,_,_,cx|{
                        s.model_view.server.cancel();cx.notify();
                    }))),|v|v.child(button("check-apple",if state.apple.is_none(){"Check now"}else{"Check again"}).disabled(busy)
                        .on_click(cx.listener(|s,_,w,cx|s.local_operation(Request::CheckApple,w,cx)))))));
        if let Some(session)=&state.session{body=self.ask_fields(body,session,cx);}
        page_scroll("apple-ask",&self.scroll,self.narrow,cx).child(body).into_any_element()
    }

    pub(super) fn local_session(&self,session:&Session,cx:&Context<Self>)->Div{
        let mut body=stack().gap_3().child(h_flex().flex_row_dir(cx).justify_flex_start()
            .child(button("ask-end","End & clear").ghost().icon(chevron(false,cx))
                .on_click(cx.listener(|s,_,_,cx|{
                    s.model_view.server.stop();
                    s.scroll.set_offset(point(px(0.),px(0.)));
                    cx.notify();
                }))))
            .child(title("Temporary Ask"));
        if let Target::Server{base,model}=&session.target{
            body=body.child(panel(cx).p_4().gap_2().child(section(model.clone()))
                .child(caption(format!("POST {base}/v1/chat/completions"),cx))
                .child(caption("This address is on this computer. The other app may save messages or forward them elsewhere.",cx))
                .when(!session.available(self,cx),|v|v.child(section("Strict offline has paused this conversation."))));
        }
        self.ask_fields(body,session,cx)
    }

    fn ask_fields(&self,body:Div,session:&Session,cx:&Context<Self>)->Div{
        let state=&self.model_view.server;
        let asking=state.asking();
        let n=session.exchanges.len();
        let empty=session.prompt.read(cx).value().trim().is_empty();
        let mut controls=h_flex().flex_row_dir(cx).justify_flex_start().flex_wrap().gap_2();
        if asking{
            controls=controls.child(button("ask-stop","Stop").on_click(cx.listener(|s,_,_,cx|{
                s.model_view.server.cancel();cx.notify();
            })));
        }else{
            let label=if session.target.server(){"Send to server"}else{"Ask Apple"};
            controls=controls.child(button("ask-submit",label).primary()
                    .disabled(empty||state.pending.is_some()||!session.available(self,cx))
                    .on_click(cx.listener(|s,_,w,cx|s.send_temporary_ask(w,cx))))
                .child(button("ask-review",if session.preview{"Hide request"}else{"Review request"}).selected(session.preview).disabled(empty)
                    .on_click(cx.listener(|s,_,_,cx|{
                        if let Some(session)=&mut s.model_view.server.session{session.preview=!session.preview;cx.notify();}
                    })))
                .when(n>0,|v|v.child(button("ask-fresh","Clear history").tooltip("Remove previous replies and keep the current draft")
                    .on_click(cx.listener(|s,_,_,cx|{
                        if let Some(session)=&mut s.model_view.server.session{
                            session.exchanges.clear();
                            session.error=None;
                            session.viewing=0;
                            s.reading.remove("ask-request");
                            cx.notify();
                        }
                    }))));
        }
        let summary=if n==0{"Only your question is included.".into()}else{
            format!("Follow-ups include {} on this page.",count(n,"earlier exchange","earlier exchanges"))
        };
        let mut body=body.child(panel(cx).gap_2().p_4()
            .child(caption(format!("{summary} No profile, files or other chats. Leaving this page clears the conversation."),cx))
            .child(Textarea::new(&session.prompt).aria_label("Temporary question").accessibility_id("temporary-question").readonly(asking))
            .child(controls)
            .when_some(session.error.clone(),|v,message|v.child(caption(message,cx))));
        if session.preview{
            let text=session.payload(cx).unwrap_or_else(|error|error);
            body=body.child(panel(cx).p_4().gap_2().child(section("Request body"))
                .child(self.text_sections("ask-request",&text,cx).text_left()));
        }
        if asking{
            return body.child(panel(cx).p_4().gap_2().child(section(if session.partial.is_empty(){"Waiting for a reply"}else{"Writing"}))
                .when(!session.partial.is_empty(),|v|v.child(self.text_sections("ask-partial",&session.partial,cx))));
        }
        if let Some((question,answer))=session.exchanges.get(session.viewing){
            let index=session.viewing;
            let turn=h_flex().flex_row_dir(cx).justify_between().w_full().flex_wrap().gap_2()
                .child(section(format!("Exchange {} of {}",number(index+1),number(n))).min_w_0().max_w_full())
                .child(h_flex().flex_row_dir(cx).gap_1()
                    .when(n>1,|v|v
                        .child(tool("ask-prev",chevron(false,cx),"Previous exchange").disabled(index==0)
                            .on_click(cx.listener(move|s,_,_,cx|s.view_exchange(index.saturating_sub(1),cx))))
                        .child(tool("ask-next",chevron(true,cx),"Next exchange").disabled(index+1==n)
                            .on_click(cx.listener(move|s,_,_,cx|s.view_exchange(index+1,cx)))))
                    .child(tool("ask-copy",Glyph::Copy,"Copy reply").on_click(cx.listener(move|s,_,_,cx|{
                        if let Some((_,answer))=s.model_view.server.session.as_ref().and_then(|a|a.exchanges.get(index)){
                            copy(answer.clone(),cx);s.notice("Copied the reply.",cx);
                        }
                    }))));
            body=body.child(panel(cx).p_4().gap_2().child(turn)
                .child(caption("You",cx)).child(self.text_sections("ask-question",question,cx))
                .child(divider(cx).mx_0()).child(caption("Reply",cx))
                .child(self.text_sections("ask-answer",answer,cx)));
        }
        body
    }

    fn view_exchange(&mut self,index:usize,cx:&mut Context<Self>){
        if let Some(session)=&mut self.model_view.server.session{
            session.viewing=index.min(session.exchanges.len().saturating_sub(1));
            self.reading.remove("ask-question");
            self.reading.remove("ask-answer");
            cx.notify();
        }
    }

    fn send_temporary_ask(&mut self,w:&mut Window,cx:&mut Context<Self>){
        let Some(session)=&self.model_view.server.session else{return;};
        if !session.available(self,cx)||session.prompt.read(cx).value().trim().is_empty(){return;}
        let payload=match session.payload(cx){
            Ok(content)=>content,
            Err(error)=>{self.notice(error,cx);return;}
        };
        self.reading.remove("ask-partial");
        self.local_operation(Request::Ask{target:session.target.clone(),payload},w,cx);
    }
}
