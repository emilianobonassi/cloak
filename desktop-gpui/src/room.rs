use crate::{Workspace,bio::{Collection,Editor},chat::fresh,library::source_file,project::hash,ui::*,yukon::stamp};
use chrono::Utc;
use cloak_core::{science,taskmarket as tm};
use serde::{Serialize,Deserialize};
use std::{collections::{HashMap,HashSet},path::Path,sync::Arc};

#[derive(Clone,Serialize,Deserialize,Default)]
pub struct Room{pub files:Vec<Arc<Version>>}

#[derive(Clone,Serialize,Deserialize)]
pub struct Version{
    key:String,document:String,name:String,revision:u64,when:String,
    bytes:u64,digest:String,origin:Origin,
}

#[derive(Clone,Serialize,Deserialize)]
enum Origin{
    Local{hidden:Option<usize>,metadata:String},
    Listed{room:String,lab_id:String,reference:String,visibility:String},
}
impl Version{
    fn label(&self)->&'static str{
        match &self.origin{
            Origin::Local{..}=>"Checked locally",
            Origin::Listed{visibility,..}=>match visibility.as_str(){
                "public"=>"Listed as public",
                "private"|"privateencryptedlocally"=>"Listed as private · encryption unverified",
                _=>"Visibility unknown",
            }
        }
    }
    fn description(&self)->String{
        match &self.origin{
            Origin::Local{hidden,metadata}=>{
                let scan=hidden.map(|n|format!("{} in plain text. Review manually before sharing.",count(n,"possible private detail","possible private details")))
                    .unwrap_or_else(||"Binary document. Private text couldn’t be checked.".into());
                format!("Local review · Nothing uploaded.\n{scan}\n{metadata}")
            }
            Origin::Listed{room,lab_id,reference,visibility}=>{
                let label=match visibility.as_str(){
                    "public"=>"The list reports public access. The current remote state is unknown.",
                    "private"|"privateencryptedlocally"=>"The list reports private access. Cloak cannot verify the encryption, keys or recipients.",
                    _=>"The listing provides no reliable visibility information. Keep this document confidential.",
                };
                format!("{room}\nLab ID · {lab_id}\n{reference}\n{label}\nThis fingerprint came from a file list. Compare the actual document to check its bytes.")
            }
        }
    }
}
struct Candidate{
    version:Version,
    original:Option<Arc<Version>>,
    cleaned:Option<Arc<Vec<u8>>>,
}
type Revisions=HashSet<(String,u64)>;

fn conflicts<'a>(files:impl Iterator<Item=&'a Arc<Version>>)->Revisions{
    let mut seen=HashMap::new();
    let mut conflicts=HashSet::new();
    for v in files{
        let Origin::Listed{visibility,..}=&v.origin else{continue};
        let key=(&v.document,v.revision);
        let details=(&v.digest,v.bytes,visibility,&v.name);
        if let Some(first)=seen.insert(key,details)&&first!=details{conflicts.insert((v.document.clone(),v.revision));}
    }
    conflicts
}

enum Pending{File(Candidate),List(Vec<Arc<Version>>,Revisions)}
pub struct Review{
    browse:Browse,selected:Option<String>,conflicts:Revisions,removed:Option<(usize,Arc<Version>)>,
    job:Option<Task<()>>,pending:Option<Pending>,error:Option<String>,
}
impl Review{
    pub fn unfinished(&self)->bool{self.job.is_some()||self.pending.is_some()}
    pub fn stop(&mut self){self.job=None;}
    pub fn new(room:&Room,w:&mut Window,cx:&mut Context<Workspace>)->Self{
        Self{browse:Browse::new(w,cx),selected:None,removed:None,conflicts:conflicts(room.files.iter()),job:None,pending:None,error:None}
    }
}

#[derive(Deserialize)]
#[serde(rename_all="camelCase")]
struct Listing{
    name:String,lab_id:String,files:Vec<Listed>,
    chain_id:Option<u64>,contract_address:Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all="camelCase")]
struct Listed{file_id:String,path:String,version:u64,size_bytes:u64,content_sha256:String,visibility:Option<String>}

fn read_index(path:&Path,existing:&[Arc<Version>])->Result<Pending,String>{
    let raw=source_file(path,4<<20,&["json"]).map_err(|_|"Choose a JSON listing up to 4 MiB.")?;
    let listing:Listing=serde_json::from_slice(&raw).map_err(|_|"This JSON doesn’t contain the required lab and file details.")?;
    let mut known=existing.iter().map(|v|v.key.clone()).collect::<HashSet<_>>();
    let mut entries=Vec::new();
    if listing.name.trim().is_empty()||listing.lab_id.trim().is_empty()||listing.name.len()>400||listing.lab_id.len()>256{return Err("Use a lab name up to 400 bytes and a lab ID up to 256 bytes.".into());}
    let reference=match (listing.chain_id,listing.contract_address.as_deref()){
        (Some(chain),Some(address))=>match science::verify_manifest_contract(chain,address,false){
            Ok(c)=>format!("{} · Chain {} · {}\nAddress matches Cloak’s bundled record. No live check.",c.name,chain,c.address),
            Err(_)=>"No matching chain and contract in Cloak’s bundled list.".into(),
        },
        _=>"No contract details supplied.".into(),
    };
    let now=Utc::now().to_rfc3339();
    for f in listing.files{
        if f.file_id.trim().is_empty()||f.path.trim().is_empty()||f.content_sha256.len()!=64||!f.content_sha256.bytes().all(|c|c.is_ascii_hexdigit()){
            return Err("Every entry needs a file ID, path and complete SHA-256 fingerprint. Nothing was added.".into());
        }
        let digest=f.content_sha256.to_ascii_lowercase();
        let document=hash(serde_json::to_vec(&(&listing.lab_id,&f.file_id)).map_err(|_|"Couldn’t read the file ID.")?);
        let visibility=f.visibility.unwrap_or_default().to_ascii_lowercase();
        let key=hash(serde_json::to_vec(&(&document,f.version,&digest,&visibility,&f.path,f.size_bytes,&reference,&listing.name)).map_err(|_|"Couldn’t read the listing.")?);
        if !known.insert(key.clone()){continue;}
        entries.push(Arc::new(Version{key,document,name:f.path,revision:f.version,bytes:f.size_bytes,digest,when:now.clone(),origin:Origin::Listed{
            room:listing.name.clone(),lab_id:listing.lab_id.clone(),reference:reference.clone(),visibility,
        }}));
    }
    if entries.is_empty(){return Err("This listing adds no new records.".into());}
    let disputed=conflicts(existing.iter().chain(entries.iter()));
    Ok(Pending::List(entries,disputed))
}

fn inspect(root:&Path,path:&Path,original:Option<Arc<Version>>)->Result<Pending,String>{
    let name=path.file_name().and_then(|n|n.to_str()).ok_or("Choose a file with a readable name.")?.to_owned();
    let (_,bytes)=tm::read_safe_mcp_staging_bytes(root,path,science::MAX_LOCAL_SCIENCE_STAGE_BYTES,false).map_err(|_|"Choose a readable document up to 32 MiB.")?;
    let privacy=tm::scan_for_disclosure(&bytes,&[],&[]);
    let hidden=(!privacy.binary_unscanned).then_some(privacy.secret_count+privacy.pii_count);
    let (copy,report)=tm::scrub_deliverable_metadata(&bytes,"",&name);
    let cleaned=(report.scrubbed&&copy!=bytes).then(||Arc::new(copy));
    let metadata=if cleaned.is_some(){format!("Metadata removed from a separate copy · {}",report.removed_fields.join(", "))}
        else{report.warning.unwrap_or_else(||"No metadata changes made.".into())};
    let version=Version{key:fresh(),document:original.as_ref().map_or_else(fresh,|v|v.document.clone()),
        name,revision:original.as_ref().map_or(1,|v|v.revision.saturating_add(1)),when:Utc::now().to_rfc3339(),
        bytes:bytes.len() as u64,digest:hash(&bytes),origin:Origin::Local{hidden,metadata}};
    Ok(Pending::File(Candidate{version,original,cleaned}))
}
impl Workspace{
    pub fn openlabs(&self,cx:&Context<Self>)->Div{
        let mut body=stack().child(section("OpenLabs directory"))
            .child(caption("These examples come with Cloak. A new collection starts with an empty reading list. Publication counts below haven’t been checked online.",cx));
        let mut list=panel(cx);
        for (i,p)in science::baseline_openlabs_catalog().into_iter().enumerate(){
            if i>0{list=list.child(divider(cx));}
            let title=p.title.clone();let id=p.project_id;
            list=list.child(row(p.title,format!("{} listed references · {}",p.citation_count,id),button(("follow-lab",i),"Start collection").on_click(cx.listener(move|s,_,w,cx|{
                s.open_references(Collection{name:title.clone(),notes:format!("OpenLabs example · {id}"),..Default::default()},w,cx);
            })),self.narrow,cx));
        }
        body=body.child(list).child(section("Molecule registry"))
            .child(caption("Bundled public contract references. Cloak does not assess ownership or legal rights.",cx));
        let mut rows=panel(cx);
        for (i,r)in science::COMPILED_SCIENCE_CONTRACTS.iter().filter(|v|matches!(v.protocol,"base-labs"|"legacy-ipnft")).enumerate(){
            if i>0{rows=rows.child(divider(cx));}
            let address=r.address;
            rows=rows.child(row(r.name,format!("Chain {} · {}\n{}",r.chain_id,r.protocol,middle(address,29)),
                button(("lab-address",i),"Copy address").on_click(cx.listener(move|s,_,_,cx|{copy(address,cx);s.notice("Registry address copied.",cx);})),self.narrow,cx));
        }
        body.child(rows)
    }

    fn inspect_document(&mut self,index:bool,previous:Option<Arc<Version>>,cx:&mut Context<Self>){
        let Some(id)=self.route.detail.clone()else{return;};
        let root=self.desk.read(cx).host.root.clone();
        let Some(a)=self.collection_mut()else{return;};
        let existing=a.data.room.files.clone();
        a.desk.error=None;a.desk.pending=None;
        let picker=cx.prompt_for_paths(PathPromptOptions{files:true,directories:false,multiple:false,prompt:Some("Review".into())});
        a.desk.job=Some(cx.spawn(async move|weak,cx|{
            let result=match picker.await{
                Ok(Ok(Some(paths))) if !paths.is_empty()=>Some(smol::unblock(move||{
                    if index{read_index(&paths[0],&existing)}else{inspect(&root,&paths[0],previous)}
                }).await),
                Ok(Ok(_))=>None,
                _=>Some(Err("The file picker couldn’t open.".into())),
            };
            let _=weak.update(cx,|s,cx|if let Some(a)=s.work.bio.books.get_mut(&id){
                a.desk.job=None;
                match result{Some(Ok(pending))=>a.desk.pending=Some(pending),Some(Err(error))=>a.desk.error=Some(error),None=>{}}
                if s.route.detail.as_ref()==Some(&id)&&s.collection().is_some_and(|b|b.page==crate::bio::Page::Room){
                    s.scroll.set_offset(point(px(0.),px(0.)));
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn file_preview(&self,p:&Pending,cx:&Context<Self>)->Div{
        let mut card=panel(cx).p_4().gap_3();
        match p{
            Pending::List(rows,disputed)=>{
                let n=rows.iter().filter(|v|disputed.contains(&(v.document.clone(),v.revision))).count();
                if n>0{
                    card=card.child(caption(format!("{} with conflicting details for the same version. All records will remain visible. Compare the files before relying on them.",count(n,"record","records")),cx).text_color(cx.theme().danger));
                }
                card=card.child(section(count(rows.len(),"new file record","new file records")))
                    .child(caption("Only the listing was opened. No file paths were followed. Verify a fingerprint by selecting a document after adding the list.",cx));
                for entry in rows.iter().take(5){
                    card=card.child(caption(format!("{} · {}",middle(&entry.name,70),entry.label()),cx));
                }
                if rows.len()>5{card=card.child(caption("Review the whole list before saving your collection.",cx));}
            }
            Pending::File(result)=>{
                let v=&result.version;
                card=card.child(section(middle(&v.name,84)))
                    .child(caption(format!("{} bytes · original SHA-256",number(v.bytes as usize)),cx))
                    .child(self.text_sections("room-review",&v.digest,cx));
                if let Some(old)=&result.original{
                    let matches=old.digest==v.digest&&old.bytes==v.bytes;
                    let label=if matches{"File size and fingerprint match"}else{"File size or fingerprint differs"};
                    card=card.child(section(label).when(!matches,|b|b.text_color(cx.theme().danger)))
                        .child(caption(format!("Compared with {} · {}\n{}",middle(&old.name,64),stamp(&old.when),old.digest),cx));
                }
                card=card.child(caption(v.description(),cx));
                if let Some(bytes)=&result.cleaned{
                    let copy=bytes.clone();
                    let name=format!("Reviewed {}",v.name);
                    card=card.child(caption(format!("Copy size · {} bytes. Its contents can still identify you.",number(bytes.len())),cx))
                        .child(h_flex().child(button("room-metadata","Save stripped copy…")
                            .on_click(cx.listener(move|s,_,_,cx|s.export_work(name.clone(),copy.clone(),cx)))));
                }
            }
        }
        card.child(caption("Add records keeps only names, references and review details in your draft. It leaves out document contents.",cx))
            .child(h_flex().gap_2().flex_wrap()
            .child(button("room-keep","Add records").primary().on_click(cx.listener(|s,_,w,cx|{
                if let Some(a)=s.collection_mut()&&let Some(pending)=a.desk.pending.take(){
                    let entries=&mut a.data.room.files;
                    match pending{
                        Pending::List(rows,disputed)=>{entries.splice(0..0,rows);a.desk.conflicts=disputed;}
                        Pending::File(mut result)=>{
                            result.version.revision=1+entries.iter().filter(|v|v.document==result.version.document&&matches!(v.origin,Origin::Local{..})).map(|v|v.revision).max().unwrap_or(0);
                            entries.insert(0,Arc::new(result.version));
                        }
                    }
                    a.desk.selected=None;a.desk.removed=None;a.desk.browse.reset();
                    a.desk.browse.field.update(cx,|i,cx|i.set_value("",w,cx));
                    s.notice("Added to this draft. Save a copy to keep it.",cx);
                }
            })))
            .child(button("room-dismiss","Cancel").on_click(cx.listener(|s,_,_,cx|if let Some(a)=s.collection_mut(){a.desk.pending=None;cx.notify();}))))
    }
    pub fn document_room(&self,a:&Editor,cx:&Context<Self>)->Div{
        let review=&a.desk;
        if let Some(pending)=&review.pending{return self.file_preview(pending,cx);}
        let busy=review.job.is_some();
        let controls=h_flex().flex_wrap().gap_2()
            .child(button("room-file","Check file…").primary().disabled(busy)
                .on_click(cx.listener(|s,_,_,cx|s.inspect_document(false,None,cx))))
            .child(button("room-list","Import list…").disabled(busy)
                .on_click(cx.listener(|s,_,_,cx|s.inspect_document(true,None,cx))));
        let mut body=stack().child(panel(cx).p_4().gap_2()
            .child(section("Local file history"))
            .child(caption("Check one document up to 32 MiB or import a Molecule file list. No uploads, sharing or changes to the original.",cx))
            .child(controls)
            .when(busy,|p|p.child(caption("Reading on this device…",cx)))
            .when_some(review.error.clone(),|p,e|p.child(caption(e,cx).text_color(cx.theme().danger))));
        if let Some((_,removed))=&review.removed{
            body=body.child(panel(cx).child(row("Removed from this draft",middle(&removed.name,64),button("room-undo-remove","Undo").disabled(busy)
                .on_click(cx.listener(|s,_,_,cx|{
                    if let Some(a)=s.collection_mut()&&let Some((position,file))=a.desk.removed.take(){
                        a.data.room.files.insert(position,file);
                        a.desk.conflicts=conflicts(a.data.room.files.iter());cx.notify();
                    }
                })),self.narrow,cx)));
        }
        if a.data.room.files.is_empty(){
            return body.child(section("Molecule JSON"))
                .child(caption("Use a JSON object with name, labId and files. Each file needs fileId, path, version, sizeBytes and contentSha256. Optional details include visibility, chainId and contractAddress. Imported labels and hashes are unverified.",cx));
        }
        let q=review.browse.query(cx);
        let all=&a.data.room.files;
        let conflict=|v:&Version|matches!(v.origin,Origin::Listed{..})&&review.conflicts.contains(&(v.document.clone(),v.revision));
        if !review.conflicts.is_empty(){
            body=body.child(caption("Some listed versions disagree. Search “conflict” to see the records together.",cx).text_color(cx.theme().danger));
        }
        let rows=all.iter().filter(|v|q.is_empty()||(q=="conflict"&&conflict(v))||v.name.to_lowercase().contains(&q)||v.digest.contains(&q)||v.label().to_lowercase().contains(&q)).collect::<Vec<_>>();
        let (bar,visible)=review.browse.page(&rows,self.narrow,cx);
        let mut list=panel(cx);
        for(i,row_)in visible.iter().enumerate(){
            if i>0{list=list.child(divider(cx));}
            let v=Arc::clone(row_);
            let key=v.key.clone();
            let open=review.selected.as_ref()==Some(&key);
            let version=if matches!(v.origin,Origin::Local{..}){"Check"}else{"Version"};
            let note=format!("{}{} · {version} {}\n{} · {} bytes",if conflict(&v){"Conflicting details · "}else{""},v.label(),v.revision,stamp(&v.when),v.bytes);
            list=list.child(row(middle(&v.name,if self.narrow{45}else{84}),note,button(("document-detail",i),if open{"Close"}else{"Details"})
                .on_click(cx.listener(move|s,_,_,cx|if let Some(a)=s.collection_mut(){a.desk.selected=(!open).then(||key.clone());cx.notify();})),self.narrow,cx));
            if open{
                let mut details=v_flex().min_w_0().w_full().gap_2().px_4().pb_4();
                let digest=v.digest.clone();let compared=v.clone();
                let mut actions=h_flex().gap_2().flex_wrap()
                    .child(button("room-compare","Compare file…").primary().disabled(busy)
                        .on_click(cx.listener(move|s,_,_,cx|s.inspect_document(false,Some(compared.clone()),cx))))
                    .child(button("room-hash","Copy SHA-256").on_click(cx.listener(move|s,_,_,cx|{copy(digest.clone(),cx);s.notice("Fingerprint copied.",cx);})));
                let key=v.key.clone();
                actions=actions.child(button("remove-review","Remove").ghost().disabled(busy).on_click(cx.listener(move|s,_,_,cx|{
                    if let Some(a)=s.collection_mut()&&let Some(i)=a.data.room.files.iter().position(|v|v.key==key){
                        a.desk.removed=Some((i,a.data.room.files.remove(i)));
                        a.desk.conflicts=conflicts(a.data.room.files.iter());a.desk.selected=None;cx.notify();
                    }
                })));
                details=details.child(actions).child(self.text_sections(&format!("room-version-{}",v.key),&format!("{}\n{}\n\n{}",v.name,v.digest,v.description()),cx));
                let mut related=all.iter().filter(|r|r.key!=v.key&&r.document==v.document).collect::<Vec<_>>();
                if !related.is_empty(){
                    related.sort_by_key(|prior|prior.revision!=v.revision);
                    details=details.child(section("Related records"));
                    for prior in related.iter().take(8){
                        let identical=prior.digest==v.digest&&prior.bytes==v.bytes;
                        let conflict=conflict(&v)&&matches!(prior.origin,Origin::Listed{..})&&prior.revision==v.revision;
                        let status=if conflict&&identical{"Same bytes · Check listing details"}else if conflict{"Conflicting version"}else if identical{"Same size and fingerprint"}else{"Different bytes"};
                        details=details.child(caption(format!("{status} · {} · {}",prior.label(),stamp(&prior.when)),cx).when(conflict,|el|el.text_color(cx.theme().danger)));
                    }
                    if related.len()>8{details=details.child(caption("Showing eight related records. Find earlier ones in file history.",cx));}
                }
                list=list.child(details);
            }
        }
        body=body.child(bar);
        body.when(!visible.is_empty(),|v|v.child(list))
    }
}
