use super::*;
use gpui_kit::component::input::{Textarea,TextareaState};
use crate::{apps::Server,cloud,profile::SaveState};
use cloak_core::trust_bundle::{self as trust, BuildPosture, FormalVerificationCatalog, ReceiptBundle, ReceiptBundleCheck, ReceiptTime};
use std::{env::consts::{ARCH,OS},sync::LazyLock};

static CATALOG:LazyLock<FormalVerificationCatalog>=LazyLock::new(trust::formal_verification_catalog);

fn build_name()->String{
    format!("{} {}",crate::APP_NAME,env!("CARGO_PKG_VERSION"))
}

struct Snapshot{
    binary:String,
    json:String,
}

impl Snapshot{
    async fn make(profile:SecurityProfile)->Result<Self,&'static str>{
        // Identify the app file on disk. No signed claims or invented request records.
        use smol::io::AsyncReadExt;
        let message="Couldn’t read the app file. Reopen Cloak and try again.";
        let path=std::env::current_exe().and_then(std::fs::canonicalize).map_err(|_|message)?;
        let (file,meta)=storage::open_regular_file_no_follow(&path,"app").map_err(|_|message)?.ok_or(message)?;
        let mut stream=smol::Unblock::new(file);
        let mut block=vec![0;1<<20];
        let mut hash=ring::digest::Context::new(&ring::digest::SHA256);
        let mut size=0;
        loop{
            let bytes=stream.read(&mut block).await.map_err(|_|message)?;
            if bytes==0{break;}
            size+=bytes as u64;
            hash.update(&block[..bytes]);
        }
        let after=path.metadata().map_err(|_|message)?;
        if size!=meta.len()||after.len()!=size||after.modified().ok()!=meta.modified().ok(){
            return Err("The app file changed while it was being read. Reopen Cloak and try again.");
        }
        let binary=hex::encode(hash.finish().as_ref());
        let posture=BuildPosture{binary_sha256:Some(binary.clone()),release:build_name(),
            security_profile:profile.as_str().into(),apple_cd_hash:None,apple_team_id:None,pq_key_fingerprint:None};
        let bytes=ReceiptBundle::build(vec![],posture,None,chrono::Utc::now()).and_then(|b|b.to_mac_pretty_json())
            .map_err(|_|"Couldn’t format this build snapshot.")?;
        if !trust::verify_receipt_bundle_bytes(&bytes).is_intact(){return Err("This snapshot failed its own checksum.");}
        Ok(Self{binary,json:String::from_utf8(bytes).map_err(|_|"Couldn’t read the formatted snapshot.")?})
    }
}

struct Checked{
    binary:Option<String>,
    checksum:String,
    version:i64,
    time:ReceiptTime,
    entries:usize,
    same_release:bool,
    policy:Option<SecurityProfile>,
}

impl Checked{
    fn file(path:&Path)->Result<Self,String>{
        #[derive(Deserialize)]
        #[serde(rename_all="camelCase")]
        struct Header{
            schema_version:i64,
            exported_at:ReceiptTime,
            build:AppFile,
        }
        #[derive(Deserialize)]
        struct AppFile{#[serde(rename="binarySHA256")] binary_sha256:Option<String>}
        let bytes=crate::library::source_file(path,trust::MAX_RECEIPT_FILE_BYTES,&["json"])
            .map_err(|_|"Choose a visible JSON file up to 25 MiB.")?;
        match trust::verify_receipt_bundle_bytes(&bytes){
            ReceiptBundleCheck::Intact{bundle_sha256,entry_count,security_profile,release,..}=>{
                let header=serde_json::from_slice::<Header>(&bytes).map_err(|_|"Couldn’t read the bundle header.")?;
                let binary=header.build.binary_sha256.filter(|s|s.len()==64&&s.bytes().all(|b|b.is_ascii_hexdigit()));
                let policy=SecurityProfile::ALL.into_iter().find(|p|p.as_str()==security_profile);
                // Keep the verified checksum and typed fields only. Discard all free-form values.
                Ok(Self{binary,checksum:bundle_sha256,entries:entry_count,version:header.schema_version,
                    time:header.exported_at,same_release:release==build_name(),policy})
            }
            ReceiptBundleCheck::Altered=>Err("The checksum doesn’t match. The covered data or its checksum changed.".into()),
            ReceiptBundleCheck::Unsupported{schema_version}=>Err(format!("This file uses version {schema_version}. Choose a version 1 or 2 file.")),
            ReceiptBundleCheck::Unreadable=>Err("Couldn’t read this JSON as a Cloak receipt bundle.".into()),
            ReceiptBundleCheck::TooLarge=>Err("Choose a file up to 25 MiB.".into()),
        }
    }
}

#[derive(Default)]
enum Readout<T>{
    #[default] Empty,
    Working{_task:Task<()>},
    Ready(T),
    Notice(String),
}

impl<T> Readout<T>{
    fn stop(&mut self){
        if matches!(self,Self::Working{..}){*self=Self::Notice("Stopped. No result was applied.".into());}
    }
}

pub(super) struct Evidence{
    snapshot:Readout<Snapshot>,
    checked:Readout<Checked>,
    expected:Option<Entity<TextareaState>>,
    show_json:bool,
    routes:bool,
    formal:bool,
    expanded:Option<&'static str>,
    browse:Browse,
}

impl Evidence{
    pub fn new(desk:&Entity<Desk>,w:&mut Window,cx:&mut Context<Workspace>)->Self{
        let mut old=desk.read(cx).prefs.network();
        cx.observe(desk,move|s,d,cx|{
            let now=d.read(cx).prefs.network();
            let snapshot=&mut s.preferences.evidence.snapshot;
            if now!=old&&matches!(snapshot,Readout::Working{..}|Readout::Ready(_)){
                *snapshot=Readout::Notice("The network policy changed. Create a fresh snapshot.".into());
                s.preferences.evidence.expected=None;
                cx.notify();
            }
            old=now;
        }).detach();
        Self{snapshot:Readout::Empty,checked:Readout::Empty,expected:None,show_json:false,routes:false,formal:false,expanded:None,browse:Browse::new(w,cx)}
    }
    pub fn stop(&mut self){
        self.snapshot.stop();
        self.checked.stop();
        self.expected=None;
    }
}

fn api(d:&Desk)->&'static str{
    match d.apps.server{
        Server::Off=>"Off",
        Server::Starting{..}=>"Starting",
        Server::On(_) if d.prefs.pause_apps=>"Running · Requests paused",
        Server::On(_)=>"Running · App permissions apply",
        Server::Stopping=>"Stopping",
    }
}

fn engine(d:&Desk)->&'static str{
    match d.engine.resident(){
        Some(info) if info.loaded_at.is_some()=>"Model in memory",
        Some(_)=>"Loading a model",
        None=>"No model loaded",
    }
}

fn store(state:SaveState)->&'static str{
    match state{
        SaveState::Loading=>"Loading",SaveState::Ready=>"Open",SaveState::Saving=>"Saving",
        SaveState::Failed(_)=>"Save failed",SaveState::Unavailable(_)=>"Unavailable",
    }
}

fn history(d:&Desk)->String{
    if d.chats.loading(){return "Loading".into();}
    let mut lines=vec![];
    if d.chats.failed()!=0{lines.push(count(d.chats.failed(),"read error","read errors"));}
    let failed=d.chats.items.values().filter(|c|c.save_issue.is_some()).count();
    if failed!=0{lines.push(count(failed,"save error","save errors"));}
    if lines.is_empty(){"Open".into()}else{lines.join(" · ")}
}

fn downloads(d:&Desk)->&'static str{
    if d.catalog.active.as_ref().is_some_and(|j|j.network&&j.stopping())||d.packs.active.as_ref().is_some_and(|j|j.network&&j.stopping()){
        "Stopping"
    }else if d.catalog.active.as_ref().is_some_and(|j|j.network)||d.packs.active.as_ref().is_some_and(|j|j.network){
        "In progress"
    }else if crate::catalog::downloads(&d.prefs){"Allowed · Idle"}else{"Blocked"}
}

// Support reports contain only fixed labels, non-identifying counts and current app states.
// No arbitrary errors, addresses, model names, host details, accounts or conversation content.
pub(super) fn diagnostic_report(d:&Desk)->String{
    let local=store(d.files.state);
    let profile=store(d.profile.state);
    let notes=store(d.studio.state);
    format!("Cloak diagnostics v1\n{} · {OS} {ARCH}\n\
        Connections · {}\nTor · {}\nLocal API · {}\nModel and pack downloads · {}\n\
        Local runtime · {} · {} · {}\nOffline packs · {}\nOffline guide · {}\n\
        Preferences · {}\nHistory · {}\nFiles · {local}\nAI profile · {profile}\nNotebooks · {notes}\n",
        build_name(),d.prefs.network(),if d.cloud.tor.ready(){"Ready"}else{"Not ready"},api(d),downloads(d),
        d.models.backend.label(),engine(d),count(d.models.ready().count(),"model available","models available"),
        count(d.packs.installed.len(),"file installed","files installed"),count(d.guide.pages.len(),"page","pages"),
        if d.settings_file.issue.is_some(){"Session only"}else{"No warning"},history(d))
}

impl Workspace{
    fn capture_build(&mut self,cx:&mut Context<Self>){
        let p=&self.desk.read(cx).prefs;
        let (policy,mode)=(p.effective(),p.network());
        let snapshot=cx.background_executor().spawn(Snapshot::make(policy));
        let _task=cx.spawn(async move|weak,cx|{
            let result=snapshot.await;
            let _=weak.update(cx,|s,cx|{
                if s.desk.read(cx).prefs.network()==mode{
                    s.preferences.evidence.snapshot=match result{
                        Ok(result)=>Readout::Ready(result),
                        Err(text)=>Readout::Notice(text.into()),
                    };
                    cx.notify();
                }
            });
        });
        self.preferences.evidence.snapshot=Readout::Working{_task};
        self.preferences.evidence.show_json=false;
        self.preferences.evidence.expected=None;
        cx.notify();
    }

    fn check_bundle(&mut self,cx:&mut Context<Self>){
        let picker=select_json("Check receipt file",cx);
        let _task=cx.spawn(async move|weak,cx|{
            let result=match picker.await{
                Ok(Some(path))=>match smol::unblock(move||Checked::file(&path)).await{
                    Ok(summary)=>Readout::Ready(summary),
                    Err(text)=>Readout::Notice(text),
                },
                Ok(None)=>Readout::Empty,
                Err(message)=>Readout::Notice(message.into()),
            };
            let _=weak.update(cx,|s,cx|{s.preferences.evidence.checked=result;cx.notify();});
        });
        self.preferences.evidence.checked=Readout::Working{_task};
        cx.notify();
    }

    pub(super) fn status_settings(&self,key:&str,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let narrow=self.narrow;
        match key{
            "posture"=>self.privacy_status(cx),
            "traffic"=>self.network_activity(cx),
            "proofs"=>self.proof_files(cx),
            "formal"=>self.formal_catalog(cx),
            "build"=>panel(cx)
                .child(row(build_name(),format!("{} · {ARCH} · Installed locally. No update check requested.",match OS{"macos"=>"macOS","windows"=>"Windows","linux"=>"Linux",os=>os}),
                    self.link("open-notices","Licenses",Area::Help.at("cloak/licenses"),cx),narrow,cx))
                .child(divider(cx))
                .child(row("App fingerprint","Create or compare a SHA-256 snapshot without connecting to a service.",
                    button("dev-build","Proof files").on_click(cx.listener(|s,_,w,cx|s.open_setting("status","proofs",w,cx))),narrow,cx)),
            "runtime"=>panel(cx)
                .child(row("Inference",format!("{} · {} · {}",d.models.backend.label(),engine(d),count(d.models.ready().count(),"model available","models available")),
                    self.link("dev-models","Models",Area::Local.at("models"),cx),narrow,cx))
                .child(divider(cx))
                .child(row("Offline data",format!("{} · {}",count(d.packs.installed.len(),"file installed","files installed"),count(d.guide.pages.len(),"guide page","guide pages")),
                    self.link("dev-packs","Packs",Area::Local.at("offline"),cx),narrow,cx))
                .child(divider(cx))
                .child(row("Local library",format!("History · {}\nFiles · {}\nAI profile · {}\nNotebooks · {}",history(d),store(d.files.state),store(d.profile.state),store(d.studio.state)),
                    self.link("dev-backups","Backups",Area::Local.at("archive"),cx),narrow,cx)),
            "report"=>{
                let text=diagnostic_report(d);
                let bytes=text.as_bytes().to_vec();
                panel(cx).p_4().gap_3()
                    .child(caption("Preview the exact text. It excludes your paths, addresses and conversations.",cx))
                    .child(self.text_sections("settings-diagnostic-report",&text,cx).text_align(TextAlign::Left))
                    .child(h_flex().flex_wrap().gap_2()
                        .child(button("diagnostics","Copy report").on_click(cx.listener(move|s,_,_,cx|{
                            copy(text.clone(),cx);s.notice("Diagnostics copied.",cx);
                        })))
                        .child(button("save-diagnostics","Save file…").on_click(cx.listener(move|s,_,_,cx|{
                            s.save_export("Cloak Diagnostics.txt",bytes.clone(),cx);
                        }))))
            }
            _=>div(),
        }
    }


    fn privacy_status(&self,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let p=&d.prefs;
        let allowed=cloud::routes().filter(|r|p.effective().allows_route(*r)).count();
        let needs_tor=cloud::routes().filter(|r|p.effective().allows_route(*r)&&p.require_tor(*r)).count();
        let routes=self.preferences.evidence.routes;
        let details=if allowed==0{"Cloud requests are blocked.".into()}
            else{format!("{} permitted · Tor required for {needs_tor}.",count(allowed,"cloud route","cloud routes"))};
        panel(cx)
            .child(row(p.network(),format!("{details} Tor is {}.",if d.cloud.tor.ready(){"ready"}else{"not ready"}),
                self.link("status-connections","General",Area::Settings.at("general"),cx),self.narrow,cx))
            .child(divider(cx))
            .child(row("Local API",api(d),self.link("status-apps","Manage",Area::Apps.at("api"),cx),self.narrow,cx))
            .child(divider(cx))
            .child(row("Model and pack downloads",downloads(d),self.link("status-packs","Packs",Area::Local.at("offline"),cx),self.narrow,cx))
            .child(divider(cx))
            .child(row("Cloud routes","Permissions only. Availability also depends on each provider.",
                button("status-routes",if routes{"Hide"}else{"Review"}).on_click(cx.listener(|s,_,_,cx|{
                    let v=&mut s.preferences.evidence;v.routes=!v.routes;cx.notify();
                })),self.narrow,cx))
            .when(routes,|v|v.children(cloud::routes().map(|r|{
                let mode=if !p.effective().allows_route(r){"Blocked"}else if p.require_tor(r){"Tor required"}else{"Direct allowed"};
                v_flex().child(divider(cx)).child(row(cloud::title(r),mode,
                    self.link(format!("policy-{}",r.as_str()),"View",Area::Cloud.at(r.as_str()),cx),self.narrow,cx))
            })))
    }

    fn proof_files(&self,cx:&Context<Self>)->Div{
        let view=&self.preferences.evidence;
        let snapshot=matches!(view.snapshot,Readout::Ready(_));
        let building=matches!(view.snapshot,Readout::Working{..});
        let checking=matches!(view.checked,Readout::Working{..});
        let build=button("proof-capture",if building{"Stop"}else if snapshot{"Refresh"}else{"Create"})
            .on_click(cx.listener(move|s,_,_,cx|{
                if building{s.preferences.evidence.snapshot.stop();cx.notify();}else{s.capture_build(cx);}
            }));
        let file=button("proof-open",if checking{"Stop"}else{"Choose…"})
            .on_click(cx.listener(move|s,_,_,cx|{
                if checking{s.preferences.evidence.checked.stop();cx.notify();}else{s.check_bundle(cx);}
            }));
        let mut body=panel(cx).child(row("Build snapshot",if building{"Reading the app file…"}
            else{"SHA-256 of this app file and the effective policy. The file contains no request receipts."},build,self.narrow,cx));
        match &view.snapshot{
            Readout::Ready(b)=>{
                let show=view.show_json;
                body=body.child(v_flex().gap_2().min_w_0().px_4().pb_3()
                    .child(caption(if self.desk.read(cx).prefs.offline{
                        "Checksum matches · Strict offline uses the Local only policy.\nApp file SHA-256"
                    }else{"Checksum matches · App file SHA-256"},cx))
                    .child(self.text_sections("app-file-sha256",&b.binary,cx).text_align(TextAlign::Left))
                    .child(h_flex().flex_wrap().gap_2()
                        .child(button("proof-json",if show{"Hide JSON"}else{"View JSON"}).on_click(cx.listener(|s,_,_,cx|{
                            let v=&mut s.preferences.evidence;v.show_json=!v.show_json;cx.notify();
                        })))
                        .child(button("proof-compare",if view.expected.is_some(){"Done"}else{"Compare"}).on_click(cx.listener(|s,_,w,cx|{
                            let view=&mut s.preferences.evidence;
                            if view.expected.take().is_none(){
                                let field=cx.new(|cx|TextareaState::new(w,cx).auto_grow(1,6).placeholder("Expected SHA-256"));
                                cx.subscribe(&field,|_,_,e,cx|if matches!(e,InputEvent::Change){cx.notify();}).detach();
                                field.update(cx,|f,cx|f.focus(w,cx));
                                view.expected=Some(field);
                            }else{w.focus(&s.focus,cx);}
                            cx.notify();
                        })))
                        .child(button("proof-copy","Copy hash").on_click(cx.listener(|s,_,_,cx|{
                            if let Readout::Ready(b)=&s.preferences.evidence.snapshot{
                                copy(b.binary.clone(),cx);s.notice("App file hash copied.",cx);
                            }
                        })))
                        .child(button("proof-save","Save JSON…").on_click(cx.listener(|s,_,_,cx|{
                            if let Readout::Ready(b)=&s.preferences.evidence.snapshot{
                                s.save_export("Cloak Build.json",b.json.as_bytes().to_vec(),cx);
                            }
                        }))))
                    .when_some(view.expected.as_ref(),|v,field|{
                        let hash=field.read(cx).value();
                        let hash=hash.trim();
                        let note=if hash.is_empty(){"Enter the app file hash from an independent source."}
                            else if hash.len()!=64||!hash.bytes().all(|b|b.is_ascii_hexdigit()){"Enter exactly 64 hexadecimal characters."}
                            else if b.binary.eq_ignore_ascii_case(hash){"The app file matches the value you entered."}
                            else{"The value you entered differs from this app file."};
                        v.child(Textarea::new(field).text_align(TextAlign::Left).accessibility_id("proof-expected").aria_label("Expected app file SHA-256"))
                            .child(section(note))
                    })
                    .when(show,|v|v.child(self.text_sections("app-file-json",&b.json,cx).text_align(TextAlign::Left))));
            }
            Readout::Notice(text)=>body=body.child(caption(text.clone(),cx).px_4().pb_3()),
            _=>{}
        }
        body=body.child(divider(cx)).child(row("Check a receipt file",if checking{"Checking the file on this device…"}
            else{"Choose a Cloak bundle in JSON format, up to 25 MiB. Cloak checks the file locally."},file,self.narrow,cx));
        match &view.checked{
            Readout::Ready(found)=>{
                let comparison=match (&found.binary,&view.snapshot){
                    (None,_)=>"No usable app hash in this file.",
                    (Some(hash),Readout::Ready(b)) if hash.eq_ignore_ascii_case(&b.binary)=>"App file matches your snapshot.",
                    (Some(_),Readout::Ready(_))=>"App file differs from your snapshot.",
                    _=>"Create a snapshot to compare app files.",
                };
                let version=if found.same_release{"Same version label"}else{"Different version label"};
                let profile=found.policy.map_or("Other policy label",|p|p.title());
                let date=found.time.as_datetime().format("%Y-%m-%d %H:%M:%S UTC");
                body=body.child(v_flex().gap_2().min_w_0().px_4().pb_3()
                    .child(section(format!("Checksum matches · {}",count(found.entries,"receipt","receipts"))))
                    .child(caption(format!("Format v{} · {date}\n{version} · {profile}\n{comparison}",found.version),cx))
                    .child(caption("Bundle SHA-256",cx))
                    .child(self.text_sections("checked-bundle",&found.checksum,cx).text_align(TextAlign::Left))
                    .child(h_flex().child(button("proof-clear","Clear result").on_click(cx.listener(|s,_,_,cx|{
                        s.preferences.evidence.checked=Readout::Empty;cx.notify();
                    })))));
            }
            Readout::Notice(text)=>body=body.child(caption(text.clone(),cx).px_4().pb_3().text_color(cx.theme().foreground)),
            _=>{}
        }
        body.child(divider(cx)).child(row("What the checksum covers",
            "The build, recognized receipt fields, format, export time and included attestation. Anyone can recompute it. A match cannot prove who created the file or how a provider handled a request.",
            self.link("proof-guide","Guide",Area::Help.at("cloak/trust-and-receipts"),cx),self.narrow,cx))
    }

    fn formal_catalog(&self,cx:&Context<Self>)->Div{
        let c=&*CATALOG;
        let view=&self.preferences.evidence;
        let browse=&view.browse;
        let total=c.state_machines.len()+c.containment_policies.len()+c.lean4_models.len();
        if total==0{return panel(cx).p_4().child(caption("No design specifications are bundled with this build.",cx));}
        let table=panel(cx).child(row(format!("{} · Catalog v{}",count(total,"specification","specifications"),c.schema_version),
            "These models describe design rules for several Cloak clients. They don’t certify this build or check live requests.",
            button("formal-browse",if view.formal{"Hide"}else{"Browse"}).on_click(cx.listener(|s,_,_,cx|{
                let v=&mut s.preferences.evidence;v.formal=!v.formal;cx.notify();
            })),self.narrow,cx));
        if !view.formal{return table;}
        let query=browse.query(cx);
        let rows=c.state_machines.iter().chain(&c.containment_policies).chain(&c.lean4_models).filter(|v|{
            if query.is_empty(){return true;}
            let text=format!("{} {} {} {} {} {} {} {}",v.title,v.name,v.engine,v.id,v.scope,v.summary,v.platforms.join(" "),v.invariants.join(" ")).to_lowercase();
            query.split_whitespace().all(|word|text.contains(word))
        }).collect::<Vec<_>>();
        let (controls,page)=browse.page(&rows,self,cx);
        table.child(controls.px_4().pb_3()).children(page.iter().map(|v|{
            let id=v.id.as_str();
            let expanded=view.expanded==Some(id);
            let title=if v.title.trim().is_empty(){if v.name.is_empty(){id}else{&v.name}}else{&v.title};
            let detail=format!("{} · {}",v.engine,v.scope);
            let compact=|text:&str|if expanded{text.to_owned()}else{middle(text,if self.narrow{44}else{94})};
            let status=match v.evidence_status.as_str(){
                "dev_only_modeled_and_ci_checked"=>"Development model checked",
                "machine_checked_abstract_model"=>"Abstract model checked",
                "modeled_and_ci_checked"=>"Model checked",
                "modeled_and_ci_checked_with_trace_conformance"=>"Model and example traces checked",
                _=>"No check recorded",
            };
            v_flex().min_w_0().child(divider(cx))
                .child(row(compact(title),compact(&detail),
                    button(format!("formal-{id}"),if expanded{"Close"}else{"Read"})
                        .accessibility_label(format!("{} {title}",if expanded{"Close"}else{"Read"}))
                        .on_click(cx.listener(move|s,_,_,cx|{
                            s.preferences.evidence.expanded=(!expanded).then_some(id);cx.notify();
                        })),self.narrow,cx))
                .when(expanded,|el|el.child(v_flex().min_w_0().px_4().pb_3().gap_2()
                    .when(!v.summary.is_empty(),|el|el.child(div().text_sm().child(v.summary.clone())))
                    .child(caption(format!("{} · {status}",v.name),cx))
                    .when(!v.invariants.is_empty(),|el|el.child(caption(format!("Rules · {}",v.invariants.join(" · ")),cx)))
                    .when(!v.mapped_code.is_empty(),|el|el.child(caption(format!("Referenced code · {}",v.mapped_code),cx)))))
        }))
    }
}
