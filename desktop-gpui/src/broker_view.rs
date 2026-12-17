use crate::{Area,Workspace,broker::{Kind,public_host},ui::*};
use std::cell::Cell;

impl Workspace {
    pub fn secrets_page(&self,cx:&Context<Self>)->AnyElement{
        let page=page_scroll("secrets",&self.scroll,self.narrow,cx);
        let d=self.desk.read(cx);
        let b=&d.broker;
        let p=&b.policy;
        let current=self.route.detail.as_deref().unwrap_or("policy");
        let running=b.service.is_running();
        let paused=d.prefs.pause_apps;
        let state=if running{"Listening on this device"}else if paused{"Connected apps paused"}else{"Stopped"};
        let mut body=stack().child(title("Secrets & SSH"))
            .child(h_flex().gap_1().flex_wrap().children([("policy","Access"),("hosts","Hosts"),("active","Approvals"),("log","History")].into_iter().map(|(id,text)|{
                let dest=Area::Local.at("secrets");
                self.link(SharedString::from(format!("broker-{id}")),text,if id=="policy"{dest}else{dest.detail(id)},cx)
                    .when_else(id==current,|b|b.primary(),|b|b.ghost()).aria_selected(id==current)
            })));
        let action=if running{
            button("broker-stop","Stop").on_click(cx.listener(|s,_,_,cx|s.desk.update(cx,|d,cx|{d.broker.stop();cx.notify();})))
        }else if paused{
            self.link("broker-connection","Review",Area::Settings.at("advanced"),cx)
        }else{
            button("broker-start","Start").disabled(p.error.is_some()||!cfg!(target_os="macos"))
                .on_click(cx.listener(|s,_,_,cx|s.desk.update(cx,|d,cx|{d.broker.start();cx.notify();})))
        };
        let why=if !cfg!(target_os="macos"){"Device approvals aren’t connected on this platform."}
            else if running{"Stop to close both local connections and end timed approvals."}
            else{"Use 1Password for requests you approve. Add names only. Never paste passwords, tokens or private keys here."};
        body=body.child(panel(cx).child(row(state,why,action,self.narrow,cx)));
        if let Some(error)=p.error.as_ref().or(b.error.as_ref()){
            let file=b.service.policy_path();
            let explanation=if p.error.is_some(){"Cloak couldn’t read the access rules, so no vaults or keys are available. Correct the saved policy and try again.".into()}else{brief(error,180)};
            body=body.child(panel(cx).p_4().gap_2().child(section(if p.error.is_some(){"Access policy unavailable"}else{"Change couldn’t be applied"}))
                .child(caption(explanation,cx))
                .child(h_flex().gap_2().flex_wrap().when(p.error.is_some(),|el|el.child(button("policy-file","Show file").on_click(move|_,_,cx|cx.reveal_path(&file)))).child(button("reload-policy","Read again").on_click(cx.listener(|s,_,_,cx|s.desk.update(cx,|d,cx|{d.broker.error=None;d.broker.reload();cx.notify();}))))));
            if p.error.is_some(){return page.child(body).into_any_element();}
        }
        match current{
            "active"=>{
                body=body.child(section(count(b.active.len(),"active approval","active approvals")));
                if b.active.is_empty(){body=body.child(caption("Timed SSH access appears here until it ends. Policy edits end active approvals.",cx));}
                else{
                    body=body.child(h_flex().child(button("revoke-all","End all").on_click(cx.listener(|s,_,_,cx|{s.desk.read(cx).broker.service.revoke_all_approvals();}))));
                    for (i,a) in b.active.iter().enumerate(){
                        let id=a.id.clone();
                        body=body.child(panel(cx).child(row(a.hosts.join(", "),format!("{} · {} · {}:{:02} left",a.keys.join(", "),a.why,a.seconds_left/60,a.seconds_left%60),
                            button(("end-ssh",i),"End").on_click(cx.listener(move|s,_,_,cx|{s.desk.read(cx).broker.service.revoke_approval(&id);})),self.narrow,cx)));
                    }
                }
            }
            "log"=>{
                let q=self.audit.query(cx);
                let entries=b.history.iter().filter(|entry|q.is_empty()||[&entry.host,&entry.summary,&entry.kind,&entry.decision].iter().any(|field|field.to_lowercase().contains(&q))).collect::<Vec<_>>();
                body=body.child(section("Recent local requests")).child(caption("Review the latest 250 requests by host or decision. Values stay out of this list.",cx));
                if b.history.is_empty(){body=body.child(caption("No requests recorded.",cx));}
                else{
                    let (filter,entries)=self.audit.page(&entries,self.narrow,cx);
                    body=body.child(filter);
                    for a in entries{
                        body=body.child(panel(cx).gap_1().p_3().child(section(format!("{} · {}",a.kind,a.decision)))
                            .child(div().text_sm().child(brief(&a.summary,160))).child(caption(format!("{} · {}",a.host,a.ts),cx)));
                    }
                }
            }
            "hosts"=>{
                body=body.child(section("Pinned hosts"))
                    .child(caption("Add a public ED25519 key supplied by the host owner. Compare the fingerprint before saving. Cloak uses its own host list.",cx))
                    .child(h_flex().child(self.add_policy_button("pin-host","Add host…",Kind::Host,cx)));
                let q=self.pins.query(cx);
                let hosts=b.hosts.iter().filter(|h|q.is_empty()||h.alias.to_lowercase().contains(&q)||h.fingerprint.to_lowercase().contains(&q)).collect::<Vec<_>>();
                let (tools,records)=self.pins.page(&hosts,self.narrow,cx);
                if b.hosts.len()>12||!q.is_empty(){body=body.child(tools);}
                for (i,host) in records.iter().enumerate(){
                    let fp=host.fingerprint.clone();
                    body=body.child(panel(cx).p_4().gap_2().child(section(middle(&host.alias,if self.narrow{32}else{92})))
                        .when(host.alias.chars().count()>if self.narrow{32}else{92},|c|{
                            let alias=host.alias.clone();
                            c.child(h_flex().child(button(("copy-alias",i),"Copy full alias").on_click(cx.listener(move|s,_,_,cx|{copy(alias.clone(),cx);s.notice("Copied the full alias.",cx);}))))
                        })
                        .child(self.text_sections(&format!("host-pin-{i}"),&fp,cx))
                        .child(h_flex().gap_2().flex_wrap().child(button(("copy-fp",i),"Copy").on_click(cx.listener(move|s,_,_,cx|{copy(fp.clone(),cx);s.notice("Copied public fingerprint.",cx);})))
                            .child(self.remove_policy_button(i,Kind::Host,&host.alias,cx))));
                }
            }
            _=>{
                let q=self.rules.query(cx);
                let rules=p.allowed_vaults.iter().map(|n|(Kind::Vault,n)).chain(p.ssh_keys.iter().map(|n|(Kind::Key,n)))
                    .filter(|(_,n)|q.is_empty()||n.to_lowercase().contains(&q)).collect::<Vec<_>>();
                let (tools,records)=self.rules.page(&rules,self.narrow,cx);
                if p.allowed_vaults.len()+p.ssh_keys.len()>12||!q.is_empty(){body=body.child(tools);}
                let mut access=panel(cx).p_4().gap_3().child(section("1Password vaults"))
                    .child(caption("Only listed vaults can receive a request. Each request needs your approval.",cx));
                for (i,&(_,vault)) in records.iter().filter(|(k,_)|*k==Kind::Vault).enumerate(){
                    access=access.child(row(middle(vault,if self.narrow{35}else{90}),"",self.remove_policy_button(i,Kind::Vault,vault,cx),self.narrow,cx));
                }
                body=body.child(access.child(h_flex().child(self.add_policy_button("add-vault","Add vault…",Kind::Vault,cx))));
                let mut keys=panel(cx).p_4().gap_2().child(section("Allowed SSH keys"))
                    .child(caption("Match a key title in 1Password. A signing-only key can’t be used to log in.",cx));
                for (i,&(_,key)) in records.iter().filter(|(k,_)|*k==Kind::Key).enumerate(){
                    let signing=p.key_settings.get(key).is_some_and(|k|k.git_signing_only);
                    keys=keys.child(row(middle(key,if self.narrow{35}else{90}),if signing{"Git signing only"}else{"SSH access"},self.remove_policy_button(i,Kind::Key,key,cx),self.narrow,cx));
                }
                body=body.child(keys.child(h_flex().gap_2().flex_wrap()
                    .child(self.add_policy_button("add-signing","Git signing…",Kind::Signing,cx))
                    .child(self.add_policy_button("add-ssh","SSH key…",Kind::Key,cx))));
                body=body.child(panel(cx).gap_2().p_4().child(section("Maximum SSH approval"))
                    .child(caption("Editing the policy ends current approvals. Timed access is off by default.",cx))
                    .child(h_flex().flex_wrap().gap_1().children([0usize,5,15,30,60].into_iter().map(|n|{
                        let selected=p.ssh_approval_max_minutes==n;
                        button(("ssh-time",n),if n==0{"Off".into()}else{format!("{n} min")}).aria_selected(selected).when(selected,|b|b.primary())
                            .on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|{
                                if d.broker.policy.ssh_approval_max_minutes!=n{d.broker.update(|p|p.ssh_approval_max_minutes=n);cx.notify();}
                            })))
                    }))));
                if running{
                    let folder=b.service.base_dir.clone();
                    body=body.child(panel(cx).child(row("Local sockets","Available until you stop or quit Cloak.",button("broker-folder","Show folder").on_click(move|_,_,cx|cx.reveal_path(&folder)),self.narrow,cx)));
                }
            }
        }
        page.child(body).into_any_element()
    }
    fn add_policy_button(&self,id:&'static str,label:&'static str,kind:Kind,cx:&Context<Self>)->Button{
        button(id,label).on_click(cx.listener(move|s,_,w,cx|s.edit_policy(kind,w,cx)))
    }
    fn remove_policy_button(&self,i:usize,kind:Kind,name:&str,cx:&Context<Self>)->Button{
        let name=name.to_owned();
        let group=match kind{Kind::Host=>"forget-host",Kind::Vault=>"forget-vault",_=>"forget-key"};
        tool((group,i),Glyph::Trash,format!("Remove {name}")).on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|{
            d.broker.remove(kind,&name);
            cx.notify();
        })))
    }
    fn edit_policy(&self,kind:Kind,w:&mut Window,cx:&mut Context<Self>){
        let desk=self.desk.clone();
        desk.update(cx,|d,_|d.broker.error=None);
        let (label,title)=match kind{
            Kind::Vault=>("Vault name","Add a vault"), Kind::Host=>("Host alias","Pin a host"),
            Kind::Signing=>("Key title","Git signing only"), Kind::Key=>("Key title","Add an SSH key")
        };
        let name=cx.new(|cx|InputState::new(w,cx).placeholder(label));
        let key=cx.new(|cx|InputState::new(w,cx).placeholder("ssh-ed25519 …"));
        let first=Cell::new(true);
        w.open_dialog(cx,move |dialog,w,cx|{
            if first.replace(false){name.update(cx,|f,cx|f.focus(w,cx));}
            let name_text=name.read(cx).value().trim().to_owned();
            let b=&desk.read(cx).broker;
            let host=kind==Kind::Host;
            let raw=key.read(cx).value();
            let preview=public_host(&raw);
            let mut form=v_flex().gap_2().child(caption(if host{"Enter one alias and the public host key."}else{"Enter the exact name from 1Password. Never paste a secret."},cx))
                .child(Input::new(&name).id("access-name").aria_label(label));
            if host{
                form=form.child(Input::new(&key).id("host-public").aria_label("Public host key"));
                if let Some((_,fp))=&preview{form=form.child(section("Compare this fingerprint")).child(caption(fp.clone(),cx));}
            }
            let issue=if b.policy.error.is_some(){Some("Reload the policy first.")}
                else if b.contains(kind,&name_text){Some("This name is already listed.")}
                else if host&&!name_text.bytes().all(|c|c.is_ascii_alphanumeric()||b".-_".contains(&c)){Some("Use a single host alias.")}
                else if host&&!raw.is_empty()&&preview.is_none(){Some("Enter one public ED25519 host key.")}
                else{None};
            if let Some(hint)=issue.or(b.error.as_deref()){form=form.child(caption(hint.to_string(),cx));}
            let invalid=issue.is_some()||name_text.is_empty()||host&&preview.is_none();
            let key_text=preview.map(|x|x.0).unwrap_or_default();
            let desk=desk.clone();
            let actions=h_flex().flex_row_dir(cx).justify_end().gap_2().flex_wrap()
                .child(button("cancel-policy","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                .child(button("save-policy",if host{"Pin"}else{"Add"}).primary().disabled(invalid).on_click(move|_,w,cx|{
                    desk.update(cx,|d,cx|{
                        d.broker.add(kind,name_text.clone(),key_text.clone());
                        cx.notify();
                    });
                    if desk.read(cx).broker.error.is_none(){w.close_dialog(cx);}
                }));
            dialog.w((w.viewport_size().width-px(24.)).min(px(465.))).p(px(14.)).close_button(false).title(title).child(form.flex_shrink_0()).footer(actions)
        });
    }
}
