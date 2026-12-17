use crate::{Area,Desk,Workspace,photo_files::Evidence,ui::*};
use base64::{Engine as _,engine::general_purpose::STANDARD};
use chrono::{DateTime,Utc};
use cloak_core::{SecurityProfile,poidh::{self as p, PoidhError as Error, PoidhRpcPolicy as Policy}};
pub use cloak_core::poidh::{PoidhCanonicalId as Id,PoidhFeedItem as Item,PoidhNetwork as Network,PoidhFeedSort as Order,PoidhChainVerification as Check};
use serde::{Serialize,Deserialize};
use serde_json::Value;
use std::{collections::{HashMap,HashSet},sync::Arc};

#[derive(Default)]
pub struct Feed{
    pub items:Vec<Arc<Item>>,pub next:Option<String>,pub seen:HashSet<String>,
    pub scanned:usize,pub skipped:usize,pub read:Option<DateTime<Utc>>,pub tor:bool,pub unchanged:bool,
}
pub struct Photos{
    pub list:Feed,pub browse:Browse,pub saved:Browse,pub network:Option<Network>,pub order:Order,pub solo:bool,pub no_claims:bool,
    pub via_tor:bool,pub message:Option<String>,pub action:&'static str,
    pub details:HashMap<String,Bounty>,pub local:Evidence,
}
impl Photos{
    pub fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        let browse=Browse::new(w,cx);
        cx.subscribe_in(&browse.field,w,|s,_,e:&InputEvent,w,cx|{
            match e{
                InputEvent::PressEnter{..}=>s.inspect_bounty_url(w,cx),
                InputEvent::Change=>s.work.photos.message=None,
                _=>{}
            }
        }).detach();
        Self{list:Default::default(),browse,saved:Browse::new(w,cx),network:None,order:Order::Newest,solo:false,no_claims:false,
            via_tor:false,message:None,action:"",details:HashMap::new(),local:Evidence::new(w,cx)}
    }
    pub fn policy(&self,d:&Desk)->Option<Policy>{
        if d.prefs.effective()!=SecurityProfile::PrivateCloud{return None;}
        let proxy=if self.via_tor{Some(d.cloud.tor.proxy()?)}else{None};
        Some(Policy{profile:d.prefs.effective(),offline:false,prefer_tor:self.via_tor,tor_socks_proxy:proxy,
            rpc_url_override:None,allow_loopback_rpc_for_test:false})
    }
    pub fn selected(&self,cx:&App)->Option<&Arc<Item>>{
        let input=self.browse.field.read(cx).value();
        let id=link(&input).ok()?;
        self.list.items.iter().find(|i|i.url==id.canonical_url)
    }
    pub fn matches(&self,cx:&App)->Vec<&Arc<Item>>{
        if let Some(loaded)=self.selected(cx){return vec![loaded];}
        let q=self.browse.query(cx);
        let mut list=self.list.items.iter().filter(|item|{
            self.network.is_none_or(|n|item.network==n)&&(!self.no_claims||!item.has_claims)&&(!self.solo||!item.is_multiplayer)
                &&(q.is_empty()||[&item.title,&item.description,&item.url,&item.issuer].iter().any(|v|v.to_lowercase().contains(&q)))
        }).collect::<Vec<_>>();
        let reward=|a:&&Arc<Item>,b:&&Arc<Item>|{
            let (x,y)=(a.amount_wei.trim_start_matches('0'),b.amount_wei.trim_start_matches('0'));
            y.len().cmp(&x.len()).then_with(||y.cmp(x))
        };
        list.sort_by(|a,b|match self.order{
            Order::Newest=>b.created_at_unix.cmp(&a.created_at_unix).then_with(||b.id.cmp(&a.id)),
            Order::HighestReward=>reward(a,b),
            Order::ZeroClaimsFirst=>a.has_claims.cmp(&b.has_claims).then_with(||reward(a,b)),
        });
        list
    }
}

#[derive(Clone,Serialize,Deserialize)]
pub struct Bookmark{
    pub item:Arc<Item>,pub opened:DateTime<Utc>,pub note:String,
    pub check:Option<Check>,
}
pub struct Bounty{
    pub data:Bookmark,
    pub claims:Option<Vec<Claim>>,
    pub claim_list:Browse,
    pub picture:Option<Picture>,
    pub draft:Evidence,
}
pub struct Picture{pub key:String,pub image:Arc<Image>,pub info:String}
pub struct Claim{
    pub id:String,pub who:String,pub title:String,pub text:String,pub accepted:bool,pub uri:Option<String>,
}
impl Claim{
    fn parse(v:&Value)->Option<Self>{
        let field=|key:&str|v[key].as_str().unwrap_or_default().trim().to_owned();
        Some(Self{
            id:v["claimId"].as_u64().map(|n|n.to_string()).or_else(||v["claimId"].as_str().map(str::to_string))?,
            who:v["issuerName"].as_str().filter(|s|!s.is_empty()).unwrap_or_else(||v["issuerAddress"].as_str().unwrap_or("Unknown contributor")).to_owned(),
            title:field("title"),text:field("description"),accepted:v["isAccepted"].as_bool().unwrap_or(false),
            uri:v["uri"].as_str().filter(|s|!s.trim().is_empty()).map(str::to_string)
        })
    }
}
fn link(input:&str)->Result<Id,Error>{
    if input.trim().starts_with("poidh.xyz/"){Id::parse_link(&format!("https://{}",input.trim()))}
    else{Id::parse_link(input)}
}
pub fn human_error(error:Error)->String{
    match error{
        Error::Blocked(_)=>"This connection is unavailable. Check your privacy profile and Tor connection.",
        Error::InvalidLink=>"Paste the complete https://poidh.xyz link to a bounty.",
        Error::RetiredNetwork=>"This network is retired.",
        Error::LegacyV2=>"This is an older bounty. Open a POIDH v3 link.",
        Error::UnsupportedNetwork=>"Use Ethereum, Base or Arbitrum.",
        Error::RpcDecode(_)=>"The service returned data Cloak couldn’t verify. Try again later.",
        Error::UnsafeProofUrl(_)=>"This proof link can’t be shown in Cloak.",
        Error::OversizedFile=>"The proof file is too large to display.",
        _=>"The public read didn’t finish. Check the connection and try again.",
    }.into()
}
fn describe(v:&Value,id:&Id)->Result<(Arc<Item>,Vec<Claim>),String>{
    let item=Item::from_active_data(v).ok_or("The bounty is closed, unavailable or missing an identity field.")?;
    if item.url!=id.canonical_url{return Err("POIDH returned a different bounty. The earlier information is unchanged.".into());}
    let claims=v["claims"].as_array().ok_or("The response didn’t contain a claims list.")?;
    Ok((Arc::new(item),claims.iter().filter_map(Claim::parse).collect()))
}

impl Workspace{
    pub fn photo_read<T:Send+'static,F:Future<Output=Result<T,String>>+Send+'static>(&mut self,action:&'static str,w:&mut Window,cx:&mut Context<Self>,
        read:impl FnOnce(Policy)->F,
        done:impl FnOnce(&mut Self,T,&mut Window,&mut Context<Self>)+'static)
    {
        let state=&mut self.work.photos;
        let Some(policy)=state.policy(self.desk.read(cx))else{self.notice("Check the connection settings first.",cx);return;};
        state.message=None;state.action=action;
        self.read_work(w,cx,read(policy),move|s,result,w,cx|match result{
            Ok(value)=>done(s,value,w,cx),
            Err(message)=>{s.work.photos.message=Some(message);s.scroll.set_offset(point(px(0.),px(0.)));cx.notify();}
        });
    }
    pub fn browse_bounties(&mut self,more:bool,w:&mut Window,cx:&mut Context<Self>){
        let cursor=if more{self.work.photos.list.next.clone()}else{None};
        let filter=p::PoidhFeedFilter{limit:Some(100),cursor:cursor.clone(),..Default::default()};
        self.photo_read(if more{"Loading more bounties…"}else{"Reading the public feed…"},w,cx,
            move|policy|async move{p::fetch_poidh_bounties_feed(&filter,&policy).await.map_err(human_error)},
            move|s,page,_,_|{
                let photos=&mut s.work.photos;
                let feed=&mut photos.list;
                if let Some(cursor)=cursor{feed.seen.insert(cursor);}
                else{*feed=Default::default();photos.browse.reset();}
                let mut keys:HashSet<_>=feed.items.iter().map(|r|(r.network,r.id)).collect();
                feed.items.extend(page.items.into_iter().filter(|v|keys.insert((v.network,v.id))).map(Arc::new));
                feed.next=page.next_cursor.filter(|v|!feed.seen.contains(v));
                feed.scanned+=page.total_scanned;feed.skipped+=page.skipped_legacy_or_invalid;
                feed.read=Some(Utc::now());feed.tor=page.verified_via_tor;feed.unchanged=page.cached_not_modified;
            });
    }
    pub fn open_bounty(&mut self,data:Bookmark,w:&mut Window,cx:&mut Context<Self>){
        let key=crate::chat::fresh();
        let draft=Evidence::new(w,cx);
        draft.note.update(cx,|f,cx|f.set_value(data.note.clone(),w,cx));
        self.work.photos.details.insert(key.clone(),Bounty{data,claims:None,picture:None,claim_list:Browse::new(w,cx),draft});
        self.work.photos.message=None;
        self.go(Area::Work.at("poidh").detail(key),w,cx);
    }

    pub fn inspect_bounty_url(&mut self,w:&mut Window,cx:&mut Context<Self>){
        let input=self.work.photos.browse.field.read(cx).value();
        if input.contains("://")||input.contains("poidh.xyz/"){
            self.work.stop();
            if self.work.photos.policy(self.desk.read(cx)).is_none()&&let Some(item)=self.work.photos.selected(cx){
                let data=Bookmark{item:item.clone(),opened:self.work.photos.list.read.unwrap_or_else(Utc::now),check:None,note:String::new()};
                self.open_bounty(data,w,cx);return;
            }
            match link(&input){
                Ok(id)=>self.read_bounty(id,None,w,cx),
                Err(err)=>{self.work.photos.message=Some(human_error(err));cx.notify();}
            }
        }
    }
    pub fn read_bounty(&mut self,id:Id,key:Option<String>,w:&mut Window,cx:&mut Context<Self>){
        self.photo_read("Reading public claims…",w,cx,move|policy|async move{
            let (data,_)=p::fetch_poidh_bounty_detail(&id,None,&policy).await.map_err(human_error)?;
            describe(&data,&id)
        },move|s,(item,claims),w,cx|{
            let key=if let Some(key)=key{key}else{
                s.open_bounty(Bookmark{item:item.clone(),check:None,note:String::new(),opened:Utc::now()},w,cx);
                let Some(key)=s.route.detail.clone()else{return;};key
            };
            if let Some(current)=s.work.photos.details.get_mut(&key){
                if current.data.item!=item{current.data.check=None;}
                current.data.item=item;current.data.opened=Utc::now();
                current.claims=Some(claims);current.picture=None;
                current.claim_list.reset();
            }
        });
    }

    pub fn verify_bounty(&mut self,key:String,id:Id,item:&Item,w:&mut Window,cx:&mut Context<Self>){
        let expected=p::PoidhExpectedSnapshot{issuer:Some(item.issuer.clone()),amount_wei:Some(item.amount_wei.clone()),
            stage:Some(if item.is_voting{"voting"}else{"open"}.into())};
        self.photo_read("Comparing with the public contract…",w,cx,move|policy|async move{
            p::verify_bounty_on_chain(&id,Some(&expected),&policy).await.map_err(human_error)
        },move|s,check,_,_|{
            if let Some(b)=s.work.photos.details.get_mut(&key){b.data.check=Some(check);}
        });
    }
    pub fn load_claim_image(&mut self,key:String,claim:String,uri:String,w:&mut Window,cx:&mut Context<Self>){
        self.photo_read("Loading one public claim image…",w,cx,move|policy|async move{
            let media=p::fetch_poidh_claim_media(&uri,&policy).await.map_err(human_error)?;
            let data=STANDARD.decode(media.image_base64).map_err(|_|"Couldn’t decode that image.")?;
            let image=raster(&data).ok_or("Only supported still images can be shown.")?;
            Ok(Picture{key:claim,image,info:format!("{} · {} bytes · {}",media.mime_type,number(media.byte_count),if media.verified_via_tor{"Tor"}else{"Direct"})})
        },move|s,picture,_,_|if let Some(b)=s.work.photos.details.get_mut(&key){b.picture=Some(picture);});
    }
}
pub fn raster(bytes:&[u8])->Option<Arc<Image>>{
    let format=match p::sniff_safe_raster_mime(bytes)?{
        "image/jpeg"=>ImageFormat::Jpeg,"image/png"=>ImageFormat::Png,"image/webp"=>ImageFormat::Webp,_=>return None,
    };
    Some(Arc::new(Image::from_bytes(format,bytes.to_vec())))
}
pub fn image_view(image:&Arc<Image>,height:f32)->Div{
    div().w_full().h(px(height)).flex().items_center().justify_center()
        .child(img(image.clone()).h(px(height)).max_w_full().max_h(px(height)).object_fit(ObjectFit::Contain))
}
