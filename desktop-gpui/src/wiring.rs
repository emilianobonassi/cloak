use crate::{Desk,Workspace,Area,project::{Change,Project,Content,hash},library::Library,ui::*};
use anyhow::{Context as _,Result,bail};
use cloak_core::{ConnectedAppRecord,ConnectedAppModelSpec,generate_app_api_key,storage,
    agents::{AgentAutoWirer as Wire,DetectedCodingTool,TargetShell,LocalToolDetector as Detector},
    hermes::{self,HermesWireOptions}};
use serde::{Serialize,Deserialize};
use std::{path::{Path,PathBuf},collections::BTreeMap};
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Clone,PartialEq,Eq,Serialize,Deserialize)]
pub struct Target{client:String,profile:Option<String>}
#[derive(Default)]
pub struct Setup{
    pub links:BTreeMap<Uuid,Target>,
    tools:Option<Vec<Target>>,
    busy:Option<String>,
    pub note:Option<String>,
}
#[derive(Serialize,Deserialize)]
struct Snapshot{target:Target,directory:String,original:Option<Content>,installed:String}

fn client_home(_root:&Path)->Option<PathBuf>{
    directories::BaseDirs::new().map(|b|b.home_dir().to_owned())
}

impl Target{
    pub fn name(&self)->String{
        let label=match self.client.as_str(){
            "codex"=>"Codex CLI",
            other=>Detector::spec_by_id(other).map(|s|s.name).unwrap_or("App")
        };
        self.profile.as_ref().map_or_else(||label.to_owned(),|p|format!("{label} · {p}"))
    }
    fn file(&self)->Option<PathBuf>{
        Some(match self.client.as_str(){
            "claude-code"=>".claude/settings.json",
            "opencode"=>".config/opencode/opencode.json",
            "pi"=>".pi/agent/models.json",
            "prime-agent"=>".prime/agent/models.json",
            "goose"=>".config/goose/config.yaml",
            "codex"=>".codex/config.toml",
            "fx"=>".fx/settings.json",
            "antigravity"=>".gemini/config/mcp_config.json",
            "grok-build"=>".cursor/mcp.json",
            "cline"=>".cline/mcp_settings.json",
            "hermes"=>return Some(hermes::hermes_home_for_profile(Path::new(""),Some(self.profile.as_deref()?)).join("config.yaml")),
            _=>return None,
        }.into())
    }
    fn description(&self)->&'static str{match self.client.as_str(){
        "hermes"=>"Add Cloak and Context MCP to this profile. Keep its current model and plugins.",
        "opencode"=>"Add the Cloak provider and Context MCP. Keep the current model.",
        "codex"=>"Add Cloak under model providers and Context MCP. Set CLOAK_CODEX_API_KEY separately.",
        "fx"=>"Add the Cloak provider. Set CLOAK_FX_API_KEY separately.",
        "claude-code"=>"Route Claude Code through the local API and disable optional telemetry.",
        "goose"=>"Switch Goose to the local OpenAI endpoint.",
        "pi"|"prime-agent"=>"Add the Cloak provider and local model details.",
        "antigravity"|"cline"|"grok-build"=>"Add Context MCP. Personal data still needs your permission.",
        _=>"Create a separate key and paste it into the app’s OpenAI settings.",
    }}
    pub fn next(&self)->&'static str{match self.client.as_str(){
        "codex"=>"Set CLOAK_CODEX_API_KEY and start Codex with -c model_provider=cloak. To replace a lost key, reconnect.",
        "fx"=>"Set CLOAK_FX_API_KEY and start fx with --provider cloak. To replace a lost key, reconnect.",
        "hermes"=>"Select Regents Cloak in Hermes Desktop or run hermes model.",
        "opencode"=>"Restart OpenCode and select the Cloak provider.",
        "pi"|"prime-agent"=>"Select the Cloak provider in the model picker.",
        "antigravity"|"cline"|"grok-build"=>"Restart the app and look for Cloak under MCP servers.",
        _=>"Restart the app to use the local API.",
    }}
    fn stage(&self,folder:&Path,url:&str,key:&str,spec:Option<&ConnectedAppModelSpec>)->Result<()>{
        let context=format!("{url}/v1/context/mcp");
        let base=format!("{url}/v1");
        let tool=DetectedCodingTool{id:self.client.clone(),name:self.name(),path:String::new(),wired:false,wsl:false};
        match self.client.as_str(){
            "hermes"=>{
                let opts=HermesWireOptions{profile_name:Some("default".to_owned()),switch_active_model:false,
                    wire_context_mcp:true,local_aux_enabled:false,install_plugin:false};
                hermes::wire_hermes(&opts,url,&base,&context,key,folder,None,TargetShell::Fish,spec)?;
            }
            "antigravity"|"cline"|"grok-build"=>{}
            _=>{Wire::wire_with_model_spec(&tool,url,&base,key,folder,None,TargetShell::Fish,spec)?;}
        }
        if matches!(self.client.as_str(),"opencode"|"codex"|"antigravity"|"cline"|"grok-build"){
            Wire::wire_context_mcp(&tool.id,&tool.name,&context,key,folder,None)?;
        }
        Ok(())
    }
    fn prepare(&self,home:PathBuf,url:String,key:&str,spec:Option<ConnectedAppModelSpec>,id:Uuid,db:&mut Library)->Result<(Project,Change)>{
        let rel=self.file().context("Manual setup")?;
        let dir=home.join(rel.parent().unwrap());
        storage::reject_symlink_path(&dir)?;
        let mut create=std::fs::DirBuilder::new();
        #[cfg(unix)] {use std::os::unix::fs::DirBuilderExt;create.mode(0o700);}
        create.recursive(true).create(&dir)?;
        let project=Project::open(dir)?;
        let path=rel.file_name().unwrap().to_string_lossy().into_owned();
        let before=project.read(&path)?;
        let tmp=tempfile::tempdir()?;
        let dest=if self.client=="hermes"{tmp.path().join(".hermes/config.yaml")}else{tmp.path().join(&rel)};
        if let Some(content)=&before{
            valid(&path,&content.text,&self.client)?;
            storage::make_owner_only_dir(dest.parent().unwrap())?;
            storage::write_owner_only_atomically(&dest,content.text.as_bytes())?;
        }
        self.stage(tmp.path(),&url,key,spec.as_ref())?;
        let text=std::fs::read_to_string(dest)?;
        valid(&path,&text,&self.client)?;
        let snapshot=Snapshot{target:self.clone(),directory:project.identity.clone(),original:before.clone(),installed:hash(&text)};
        let change=Change{path,destination:None,before,after:Some(Content{text,mode:0o600}),selected:true};
        project.preflight(&change)?;
        db.write("connections",&id.to_string(),&snapshot)?;
        Ok((project,change))
    }
    fn restore(&self,home:PathBuf,id:Uuid,db:&mut Library)->Result<()>{
        let data=db.read::<Snapshot>("connections",&id.to_string())?;
        if data.target!=*self{bail!("Choose the original connection.");}
        let rel=self.file().context("Manual setup")?;
        let project=Project::open(home.join(rel.parent().unwrap()))?;
        if data.directory!=project.identity{bail!("The client folder moved.");}
        let path=rel.file_name().unwrap().to_string_lossy().into_owned();
        let before=project.read(&path)?;
        if data.original==before{return Ok(());}
        if !before.as_ref().is_some_and(|c|c.mode==0o600&&hash(&c.text)==data.installed){bail!("The file changed.");}
        project.apply_one(&Change{path,destination:None,before,after:data.original,selected:true})
    }
}

fn valid(path:&str,text:&str,client:&str)->Result<()>{
    if text.trim().is_empty(){return Ok(());}
    if path.ends_with(".toml"){toml::from_str::<toml::Table>(text)?;}
    else if path.ends_with(".yaml"){serde_saphyr::from_str::<BTreeMap<String,serde_json::Value>>(text)?;}
    else{
        let root=serde_json::from_str::<serde_json::Map<String,serde_json::Value>>(text)?;
        let sections:&[&str]=match client{
            "claude-code"=>&["env"],"opencode"=>&["provider","mcp"],
            "pi"|"prime-agent"|"fx"=>&["providers"],_=>&["mcpServers"],
        };
        if sections.iter().any(|k|root.get(*k).is_some_and(|v|!v.is_object())){bail!("Expected a settings section.");}
    }
    Ok(())
}

fn installed(home:PathBuf)->Vec<Target>{
    let dirs=Detector::default_search_directories(&home);
    Detector::KNOWN_SPECS.iter().filter_map(|s|{
        Detector::first_match(s,&dirs,&home,true)?;
        let profile=if s.id=="hermes"{
            let active=home.join(".hermes/active_profile");
            storage::reject_symlink_path(&active).ok()?;
            let bytes=storage::read_bounded_regular_file_if_present(&active,512,"Hermes profile").ok()?.unwrap_or_default();
            let name=std::str::from_utf8(&bytes).ok()?.trim();
            if name.len()>64||!name.chars().all(|c|c.is_ascii_alphanumeric()||matches!(c,'-'|'_')){return None;}
            Some(if name.is_empty(){"default"}else{name}.to_owned())
        }else{None};
        Some(Target{client:s.id.to_string(),profile})
    }).collect()
}
impl Desk{
    fn discover(&mut self,cx:&mut Context<Self>){
        if self.apps.setup.busy.is_some(){return;}
        let home=client_home(&self.host.root);
        self.apps.setup.busy=Some("Looking for installed clients…".into());
        self.apps.setup.note=None;
        cx.notify();
        cx.spawn(async move|weak,cx|{
            let tools=smol::unblock(move||home.map(installed)).await;
            let _=weak.update(cx,|d,cx|{
                d.apps.setup.busy=None;
                if tools.is_none(){d.apps.error=Some("Can’t find your home folder.".into());}
                d.apps.setup.tools=tools;
                cx.notify();
            });
        }).detach();
    }

    fn app_model(&self)->Option<ConnectedAppModelSpec>{
        let id=self.local_default();
        let item=self.models.ready().find(|m|m.spec.id==id)?;
        let structured=self.models.structured(&id);
        let mut inputs=vec!["text".to_owned()];
        if item.mmproj_path.is_some(){inputs.push("image".into());}
        Some(ConnectedAppModelSpec{
            model_id:"cloak".into(),display_name:item.spec.display_name.clone(),artifact_id:id,
            source_revision:None,context_window:item.spec.context_tokens,max_output_tokens:item.spec.context_tokens.min(8192),
            input_modalities:inputs,supports_tool_use:structured,supports_json_schema:structured,verified_checks:vec![],
            evidence_note:"Installed local worker".into(),
        })
    }

    fn forget_setup(&mut self,id:Uuid,cx:&mut Context<Self>){
        let Some(target)=self.apps.setup.links.remove(&id)else{return;};
        if !self.apps.save(self.apps.door.app_records()){
            self.apps.setup.links.insert(id,target);
            return;
        }
        let done=self.archive.run(move|db|db.remove("connections",&id.to_string()));
        cx.spawn(async move|weak,cx|{
            if !matches!(done.recv().await,Ok(Ok(()))){
                let _=weak.update(cx,|d,cx|{d.apps.error=Some("Couldn’t delete the encrypted file copy.".into());cx.notify();});
            }
        }).detach();
    }

    fn install(&mut self,tool:Target,cx:&mut Context<Self>)->Option<smol::channel::Receiver<(Uuid,Option<Zeroizing<String>>)>>{
        let home=client_home(&self.host.root)?;
        let url=self.apps.url()?;
        if self.apps.setup.busy.is_some()||self.apps.setup.links.values().any(|t|t==&tool){return None;}
        let key=Zeroizing::new(generate_app_api_key());
        let mut client=ConnectedAppRecord::new(tool.name(),&key);
        client.policy.local_only=true;
        let id=client.id;
        let spec=self.app_model();
        let target=tool.clone();
        let (tx,rx)=smol::channel::bounded(1);
        self.apps.setup.note=None;
        self.apps.setup.busy=Some(format!("Setting up {}…",tool.name()));
        let staged=self.archive.run(move|db|{
            target.prepare(home,url,&key,spec,id,db).map(|(dir,edit)|(dir,edit,key))
        });
        cx.notify();
        cx.spawn(async move|weak,cx|{
            let Ok(Ok((dir,change,key)))=staged.recv().await else{
                let _=weak.update(cx,|d,cx|{
                    d.apps.setup.busy=None;
                    d.apps.error=Some("Setup stopped. Check that the client file is valid, writable and under 1 MB, and that Cloak can save its encrypted copy.".into());
                    cx.notify();
                });
                return;
            };
            // Save the undo reference before touching the client. An interrupted setup can still be undone.
            let saved=weak.update(cx,|d,cx|{
                d.apps.setup.links.insert(id,tool.clone());
                let mut rows=d.apps.door.app_records();
                rows.push(client.clone());
                if !d.apps.save(rows){
                    d.apps.setup.links.remove(&id);
                    d.apps.setup.busy=None;
                    d.archive.run(move|db|db.remove("connections",&id.to_string()));
                    cx.notify();
                    return false;
                }
                d.apps.door.insert_app_record(client);
                true
            });
            if !matches!(saved,Ok(true)){return;}
            let applied=smol::unblock(move||dir.apply_one(&change)).await;
            let _=weak.update(cx,|d,cx|{
                d.apps.setup.busy=None;
                if applied.is_ok(){
                    let copy=matches!(tool.client.as_str(),"codex"|"fx").then_some(key);
                    let _=tx.try_send((id,copy));

                }else if d.apps.remove(id){
                    d.forget_setup(id,cx);
                    d.apps.error=Some("Couldn’t save the setup. Check the file for changes and try again.".into());
                }
                cx.notify();
            });
        }).detach();
        Some(rx)
    }

    pub fn detach_client(&mut self,id:Uuid,restore:bool,cx:&mut Context<Self>){
        if self.apps.setup.busy.is_some()&&self.apps.setup.links.contains_key(&id){return;}
        if !self.apps.remove(id){cx.notify();return;}
        self.apps.setup.note=None;
        if let Some(target)=self.apps.setup.links.get(&id).cloned(){
            if restore{
                let home=client_home(&self.host.root);
                self.apps.setup.busy=Some("Restoring the original file…".into());
                let done=self.archive.run(move|db|target.restore(home.context("Home folder")?,id,db));
                cx.spawn(async move|weak,cx|{
                    let restored=matches!(done.recv().await,Ok(Ok(())));
                    let _=weak.update(cx,|d,cx|{
                        d.apps.setup.busy=None;
                        if restored{
                            d.forget_setup(id,cx);
                            d.apps.setup.note=Some("Original settings restored.".into());
                        }else{
                            d.apps.error=Some("Access revoked. The file changed or can’t be opened. Your current file and encrypted original are both preserved. Return to All apps for options.".into());
                        }
                        cx.notify();
                    });
                }).detach();
            }else{
                self.forget_setup(id,cx);
                self.apps.setup.note=Some("Access revoked. Client file kept as it is.".into());
            }
        }
        cx.notify();
    }
}
impl Setup{
    pub fn open(links:BTreeMap<Uuid,Target>)->Self{Self{links,..Default::default()}}
    pub fn status(&self)->Option<&str>{self.busy.as_deref().or(self.note.as_deref())}
    pub fn busy(&self)->bool{self.busy.is_some()}
}
impl Target{
    pub fn address(&self)->String{self.file().map(|p|format!("~/{}",p.display())).unwrap_or_default()}
}

impl Workspace{
    pub fn client_setup(&self,hermes:bool,cx:&Context<Self>)->Div{
        let a=&self.desk.read(cx).apps;
        let setup=&a.setup;
        let clients=a.door.list_apps();
        let busy=setup.busy();
        let mut body=stack();
        for (i,(id,target)) in setup.links.iter().enumerate(){
            if hermes&&target.client!="hermes"{continue;}
            let id=*id;
            let name=target.name();
            if !clients.iter().any(|c|c.id==id){
                body=body.child(panel(cx).child(row(format!("{name} · Disconnected"),format!("Original saved for {}",target.address()),
                    button(("restore-client",i),"Review").disabled(busy).on_click(cx.listener(move|s,_,w,cx|s.disconnect_app(id,name.clone(),w,cx))),self.narrow,cx)));
            }else if hermes{
                body=body.child(panel(cx).child(row(name,target.next(),self.link(("hermes-setup",i),"Manage",Area::Apps.home().detail(id.to_string()),cx),self.narrow,cx)));
            }
        }
        let found=setup.tools.is_some();
        let desc=if hermes{"Use a local model in the active Hermes profile. Context access requires separate approval."}
            else{"Look for supported clients on this device. You’ll review each change before setup."};
        let label=if found{"Scan again"}else if hermes{"Find Hermes"}else{"Find clients"};
        body=body.child(panel(cx).child(row(if hermes{"Hermes profiles"}else{"Coding clients"},desc,
            button("find-clients",label).disabled(busy).on_click(cx.listener(|s,_,_,cx|s.desk.update(cx,|d,cx|d.discover(cx)))),self.narrow,cx)));
        if let Some(ref items)=setup.tools{
            let mut list=panel(cx);
            let mut shown=0usize;
            for target in items{
                if hermes&&target.client!="hermes"{continue;}
                let ready=setup.links.iter().find(|(_,t)|*t==target);
                if hermes&&ready.is_some(){continue;}
                if shown!=0{list=list.child(divider(cx));}
                let action=if let Some((id,_))=ready{
                    if clients.iter().any(|c|c.id==*id){self.link(("manage-tool",shown),"Manage",Area::Apps.home().detail(id.to_string()),cx)}
                    else{button(("manage-tool",shown),"Saved copy").disabled(true)}
                }else{
                    let target=target.clone();
                    let native=target.file().is_some();
                    button(("setup-client",shown),if native{"Review"}else{"Add key"}).disabled(busy)
                        .on_click(cx.listener(move|s,_,w,cx|{
                            if native{s.review_setup(target.clone(),w,cx);}else{s.new_client(&target.name(),w,cx);}
                        }))
                };
                list=list.child(row(target.name(),target.description(),action,self.narrow,cx));
                shown+=1;
            }
            if shown!=0{body=body.child(list);}
            else if !hermes||!items.iter().any(|t|t.client=="hermes"){
                body=body.child(caption(if hermes{"No Hermes installation found."}else{"No supported clients found. Use Add app for manual setup."},cx));
            }
        }
        body.child(caption("Cloak controls requests sent to its local API. Other connections and actions in the client remain outside Cloak.",cx))
    }

    fn review_setup(&mut self,target:Target,w:&mut Window,cx:&mut Context<Self>){
        let weak=cx.weak_entity();
        w.open_dialog(cx,move|dialog,w,cx|{
            let action=weak.clone();
            let tool=target.clone();
            let Some(window)=weak.upgrade()else{return dialog;};
            let desk=&window.read(cx).desk;
            let ready=desk.read(cx).apps.url().is_some();
            let busy=desk.read(cx).apps.setup.busy();
            let paused=desk.read(cx).prefs.pause_apps;
            let running=desk.read(cx).apps.running();
            let content=v_flex().gap_3().child(section(target.name()))
                .child(caption(target.address(),cx)).child(divider(cx)).child(section(target.description()))
                .child(caption(if matches!(target.client.as_str(),"codex"|"fx"){
                    "You’ll get a one-time key to copy. Shell settings stay unchanged."
                }else{
                    "A new key for local models will be stored in this file, readable only by your account."
                },cx))
                .child(caption("Cloak keeps an encrypted copy for undo. Quit the client before connecting.",cx))
                .when(!ready,|v|v.child(caption(if paused{"Start the local API and resume connected apps to reserve this address."}else{"Start the local API to reserve the address for this client."},cx)))
                .when(ready&&(!running||paused),|v|v.child(caption("Access will stay paused until you resume the local API.",cx)))
                .child(h_flex().flex_wrap().gap_2().justify_end().child(button("cancel","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                    .child(button("setup-confirm",if ready{"Connect"}else if paused{"Start & resume"}else{"Start API"}).primary().disabled(busy).on_click(move|_,w,cx|{
                        let _=action.update(cx,|s,cx|{
                            if !ready{
                                s.desk.update(cx,|d,cx|if !d.apps.running(){d.toggle_server(cx);});
                                return;
                            }
                            w.close_dialog(cx);
                            let route=s.route.clone();
                            let Some(done)=s.desk.update(cx,|d,cx|d.install(tool.clone(),cx))else{
                                s.notice("Check the client list before trying again.",cx);
                                return;
                            };
                            cx.spawn_in(w,async move|weak,cx|{
                                let result=done.recv().await;
                                let _=weak.update_in(cx,|s,w,cx|{
                                    if let Ok((id,copy))=result{
                                        if s.route==route{
                                            s.go(Area::Apps.home().detail(id.to_string()),w,cx);
                                            if let Some(key)=copy{s.apps.created=Some((id,key));}
                                        }else{s.notice("Client connected. Review it in Apps & Rules.",cx);}
                                    }else if s.route==route{
                                        s.scroll.set_offset(point(px(0.),px(0.)));
                                    }
                                    cx.notify();
                                });
                            }).detach();
                        });
                    })));
            dialog.title(dialog_heading("Review setup")).w((w.viewport_size().width-px(24.)).min(px(452.))).child(sheet("setup-review",w).child(content))
        });
    }
}
