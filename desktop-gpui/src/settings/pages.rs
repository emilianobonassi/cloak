use super::*;
use cloak_core::spend_guard::format_micro_usd as usd;

impl Workspace{
    pub(crate) fn toggle(&self,id:&'static str,label:&'static str,note:impl Into<SharedString>,
         value:fn(&mut Settings)->&mut bool,cx:&Context<Self>)->Div{
        let checked=*value(&mut self.desk.read(cx).prefs.clone());
        let control=Switch::new(id).small().checked(checked).accessibility_label(label)
            .on_change(cx.listener(move|s,&on,w,cx|s.change(w,cx,|p|*value(p)=on)));
        row(label,note,control,self.narrow,cx)
    }

    pub(super) fn setting_group(&self,key:&str,cx:&mut Context<Self>)->Div{
        let narrow=self.narrow;
        let d=self.desk.read(cx);
        let p=&d.prefs;
        match key{
            "network"=>self.network_settings(cx),
            "startup"=>self.startup_options(cx),
            "chat"=>{
                let model=d.local_default();
                let status=match d.models.get(&model){
                    Some(item) if d.models.runnable(item)=>item.spec.display_name.clone(),
                    _ if model.is_empty()=>"No local model chosen".to_owned(),
                    _=>"The selected model isn’t available".to_owned(),
                };
                panel(cx)
                    .child(self.toggle("save-history","Save new chats","Keep conversations and drafts on this device. Existing chats keep their own setting.",|s|&mut s.save_chats,cx))
                    .child(divider(cx))
                    .child(self.toggle("enter-send","Send with Return","Shift + Return always starts a new line.",|s|&mut s.enter_to_send,cx))
                    .child(divider(cx))
                    .child(row("Local model",status,self.link("chat-model","Models",Area::Local.at("models"),cx),narrow,cx))
                    .child(divider(cx))
                    .child(v_flex().w_full().min_w_0().px_4().py_3().gap_2()
                        .child(section("Unload the local model"))
                        .child(caption("Free memory after a reply or a period of inactivity. Running requests finish first. Model files and saved chats stay on disk.",cx))
                        .child(h_flex().flex_row_dir(cx).w_full().flex_wrap().gap_1().children(
                            crate::inference::Retention::CHOICES.into_iter().enumerate().map(|(i,choice)|
                                button(("idle",i),choice.label()).selected(choice==p.model_retention).when(choice==p.model_retention,|b|b.primary())
                                    .on_click(cx.listener(move|s,_,w,cx|s.change(w,cx,|p|p.model_retention=choice)))
                            ))))
            }
            "quick"=>self.quick_options(cx),
            "text"=>panel(cx).child(row("Size in every window","Reset by choosing the percentage.",
                h_flex().gap_2().min_w_0().flex_wrap()
                    .child(tool("smaller",Glyph::Minus,"Smaller text").disabled(p.zoom==80).on_click(cx.listener(|s,_,w,cx|s.zoom(-10,w,cx))))
                    .child(button("actual",format!("{}%",p.zoom)).tooltip("Reset to 100%").on_click(cx.listener(|s,_,w,cx|s.zoom(0,w,cx))))
                    .child(tool("larger",Glyph::Plus,"Larger text").disabled(p.zoom==200).on_click(cx.listener(|s,_,w,cx|s.zoom(10,w,cx)))),narrow,cx)),
            "navigation"=>panel(cx)
                .child(self.toggle("show-labels","Show navigation labels","Show names under workspace icons when there’s room.",|s|&mut s.show_labels,cx))
                .child(divider(cx))
                .child(self.toggle("show-details","Show action details","Include the page identifier and a copy button in the toolbar.",|s|&mut s.show_details,cx)),
            "appearance"=>panel(cx)
                .child(row("Color scheme",format!("System follows your device. {} mode is active.",if cx.theme().is_dark(){"Dark"}else{"Light"}),
                    h_flex().flex_wrap().min_w_0().gap_1().children([Appearance::System,Appearance::Light,Appearance::Dark].map(|mode|{
                        let label=format!("{mode:?}");
                        let selected=mode==p.appearance;
                        button(label.clone(),label).aria_selected(selected).when(selected,|b|b.primary())
                            .on_click(cx.listener(move|s,_,w,cx|s.change(w,cx,|p|p.appearance=mode)))
                    })),narrow,cx))
                .child(divider(cx))
                .child(self.toggle("high-contrast","Increase contrast","Strengthen separators and secondary text.",|s|&mut s.contrast,cx)),
            "colors"=>self.palette_settings(cx),
            "navigate"|"areas"|"windows"=>self.shortcut_list(key,cx),
            "activity"|"categories"|"recent"=>self.notification_settings(key,cx),
            "apps"=>panel(cx)
                .child(self.toggle("apps-paused","Pause connected apps",if d.apps.running(){
                    "Stop new requests and cancel work in progress."
                }else{
                    "The local service is off. This preference applies when you start it."
                },|s|&mut s.pause_apps,cx))
                .child(divider(cx))
                .child(row("App permissions","Review access separately for each connected app.",
                    self.link("settings-permissions","Review",Area::Apps.at("permissions"),cx),narrow,cx))
                .child(divider(cx))
                .child(row("Local API","Manage the on-device connection and its port.",
                    self.link("settings-local-api","Open",Area::Apps.at("api"),cx),narrow,cx)),
            "budget"=>{
                let policy=&p.cloud.spend;
                let detail=if policy.enabled{
                    let mut info=format!("{} per request · {} daily",usd(policy.per_call_limit_micro_usd),usd(policy.daily_limit_micro_usd));
                    if let Some(monthly)=policy.monthly_limit_micro_usd{info.push_str(&format!(" · {} monthly",usd(monthly)));}
                    info
                }else{"Local spending limits are off.".into()};
                panel(cx).child(row("Cloud requests",detail,self.link("cloud-limits","Usage",Area::Cloud.at("usage"),cx),narrow,cx))
            }
            "storage"=>panel(cx)
                .child(row("Backup and restore","Save an encrypted copy or open one as a separate workspace.",
                    self.link("settings-backup","Backups",Area::Local.at("archive"),cx),narrow,cx))
                .child(divider(cx))
                .child(row("Import older chats","Preview conversations from a local export before saving a copy.",
                    self.link("settings-legacy","Import",Area::Local.at("legacy"),cx),narrow,cx))
                .child(divider(cx))
                .child(row("Offline packs",count(d.packs.installed.len(),"file installed","files installed"),
                    self.link("settings-packs","Manage",Area::Local.at("offline"),cx),narrow,cx)),
            "hosts"=>self.host_settings(cx),
            "feedback"=>self.feedback_settings(cx),
            _=>self.status_settings(key,cx),
        }
    }

    fn network_settings(&self,cx:&Context<Self>)->Div{
        let p=&self.desk.read(cx).prefs;
        let narrow=self.narrow;
        let offline_note=if p.offline {
            let resume=match p.profile{SecurityProfile::LocalOnly=>"Local only",SecurityProfile::AnonCloud=>"Tor only",SecurityProfile::PrivateCloud=>"Allow cloud"};
            format!("Your network choice is paused. Turning this off restores “{resume}”.")
        }else{"Pause online features across all windows. Local models and file imports still work.".into()};
        let profiles=[
            (SecurityProfile::LocalOnly,"Local only","Use local models and files. Network downloads stay off."),
            (SecurityProfile::AnonCloud,"Tor only","Use local models or zkAPI when Tor and its required privacy features are available."),
            (SecurityProfile::PrivateCloud,"Allow cloud","Let each chat use its chosen provider. Allow downloads and online imports."),
        ];
        v_flex().gap_3().w_full().min_w_0()
            .child(panel(cx).children(profiles.into_iter().enumerate().map(|(i,(profile,label,note))|{
                let selected=profile==p.profile;
                let choice=button(("profile",i),if selected{if p.offline{"Paused"}else{"Selected"}}else{"Choose"})
                    .accessibility_label(format!("{label}{}",if selected{", selected"}else{""}))
                    .aria_selected(selected)
                    .when(selected,|b|b.ghost().icon(Glyph::Check).text_color(cx.theme().link))
                    .disabled(p.offline)
                    .on_click(cx.listener(move|s,_,w,cx|if !s.desk.read(cx).prefs.offline{s.change(w,cx,|p|p.profile=profile)}));
                v_flex().when(i!=0,|v|v.child(divider(cx))).child(row(label,note,choice,narrow,cx))
            })))
            .child(panel(cx).child(self.toggle("offline","Strict offline",offline_note,|s|&mut s.offline,cx)))
            .when(p.effective()!=SecurityProfile::LocalOnly,|v|v.child(self.tor_panel(cx)))
    }

    fn palette_settings(&self,cx:&Context<Self>)->Div{
        let p=&self.desk.read(cx).prefs;
        let render=|dark:bool|{
            let label=if dark{"Dark"}else{"Light"};
            let current=if dark{p.dark_tint}else{p.light_tint};
            let active=dark==cx.theme().is_dark();
            let [_,_,_,background,foreground,_,_]=current.palette(dark);
            v_flex().gap_3().min_w_0().px_4().py_3()
                .child(h_flex().min_w_0().gap_2().flex_wrap().child(section(format!("{label} mode")))
                    .when(active,|bar|bar.child(caption("Active",cx))))
                .child(h_flex().min_w_0().gap_2().flex_wrap().children([Tint::Blue,Tint::Iris,Tint::Forest,Tint::Clay].map(|tint|{
                    let selected=current==tint;
                    let swatch=tint.palette(dark)[0];
                    button(format!("tint-{label}-{tint:?}"),format!("{tint:?}"))
                        .aria_selected(selected)
                        .accessibility_label(format!("{label} mode, {tint:?}{}",if selected{", selected"}else{""}))
                        .child(div().size(px(15.)).rounded_full().bg(swatch)
                            .when(selected,|v|v.child(icon(Glyph::Check).size(px(14.)).text_color(white()))))
                        .when(selected,|b|b.border_color(cx.theme().link))
                        .on_click(cx.listener(move|s,_,w,cx|s.change(w,cx,|p|if dark{p.dark_tint=tint}else{p.light_tint=tint})))
                })))
                .child(h_flex().w_full().min_w_0().py_2().px_3().rounded(px(7.)).gap_2()
                    .bg(background).child(icon(Glyph::MessageSquare).text_color(foreground))
                    .child(div().flex_1().min_w_0().text_sm().text_color(foreground).child(format!("{current:?}"))))
        };
        panel(cx).child(render(false)).child(divider(cx)).child(render(true))
    }

    fn shortcut_list(&self,key:&str,cx:&Context<Self>)->Div{
        let rows=&self.preferences.shortcuts;
        v_flex().min_w_0().gap_3().child(panel(cx).children(
            rows.iter().filter(|entry|entry.group==key).enumerate().map(|(i,entry)|{
                let keys=h_flex().min_w_0().flex_wrap().gap_1().children(entry.bindings.iter().map(|value|Kbd::label(value.clone()).outline()));
                v_flex().when(i!=0,|v|v.child(divider(cx))).child(row(entry.name,"",keys,self.narrow,cx))
            })))
            .when(key=="navigate",|v|v.child(h_flex().flex_wrap().child(
                button("copy-shortcuts","Copy all shortcuts").icon(Glyph::Copy)
                    .on_click(cx.listener(|s,_,_,cx|{
                        let text=s.preferences.shortcuts.iter().map(|row|format!("{}\t{}",row.name,row.bindings.join(" / "))).collect::<Vec<_>>().join("\n");
                        copy(text,cx);s.notice("Keyboard shortcuts copied.",cx);
                    })))))
    }
}
