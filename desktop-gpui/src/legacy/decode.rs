//! Convert Swift Conversation, Tauri SavedChats and Cloak trajectory exports.
//! Only passive text and descriptive metadata cross this boundary.
use super::*;
use crate::inference::Usage;
use serde_json::Value;

type Result<T>=std::result::Result<T,&'static str>;

fn text(v:&Value,key:&str)->String{v[key].as_str().unwrap_or_default().to_owned()}
fn normalized(id:&str)->String{
    Uuid::parse_str(id.trim()).map_or_else(|_|id.trim().to_owned(),|id|id.to_string())
}
fn date(v:&Value,swift:bool)->Option<i64>{
    if let Some(s)=v.as_str(){return s.parse::<DateTime<Utc>>().ok().map(|t|t.timestamp_millis());}
    let raw=v.as_f64()?;
    let ms=if raw.abs()>=1e11{raw}
        else if swift&&raw<1.5e9{(raw+978_307_200.)*1000.}
        else{raw*1000.};
    DateTime::<Utc>::from_timestamp_millis(ms.round() as i64).map(|t|t.timestamp_millis())
}
fn files(value:&Value)->Result<Vec<Attachment>>{
    if value.is_null(){return Ok(vec![]);}
    value.as_array().ok_or("Invalid attachments")?.iter().map(|f|{
        let name=f["name"].as_str().ok_or("Missing attachment name")?;
        Ok(Attachment{id:text(f,"id"),name:name.to_owned(),kind:text(f,"kind"),detail:text(f,"detail"),
            truncated:f["truncated"].as_bool().unwrap_or(false)})
    }).collect()
}
fn usage(v:&Value)->Usage{
    Usage{prompt_tokens:v["tokens"]["input"].as_u64().unwrap_or_default(),
        completion_tokens:v["tokens"]["output"].as_u64().unwrap_or_default()}
}

#[derive(Default,Serialize)]
struct Segment{question:String,answer:String,usage:Usage,origin:Pair}

fn swift_turn(v:&Value)->Result<Segment>{
    let id=text(v,"id");
    let mut segment=Segment{usage:usage(v),..Default::default()};
    if v["handoffAssistantOnly"]!=true{
        segment.question=v["original"].as_str().or_else(||v["reworded"].as_str()).ok_or("Missing turn text")?.to_string();
        segment.origin.user=Some(Note{id:id.clone(),rewritten:text(v,"reworded"),files:files(&v["attachments"])?,..Default::default()});
    }
    if !v["answer"].is_null(){
        segment.answer=v["answer"].as_str().ok_or("Invalid answer")?.to_owned();
        segment.origin.assistant=Some(Note{
            id:if v["handoffAnswerID"].is_string(){text(v,"handoffAnswerID")}else{id},
            at:date(&v["answeredAt"],true),model:text(v,"handoffModel"),
            agent:v["steps"].is_array(),steps:v["steps"].as_array().map_or(0,Vec::len),
            files:if segment.origin.user.is_none(){files(&v["attachments"])?}else{vec![]},
            ..Default::default()
        });
    }
    if segment.origin.assistant.is_none()&&segment.origin.user.is_none(){return Err("Missing handoff answer");}
    Ok(segment)
}

fn messages(values:&[Value],draft:&mut String)->Result<Vec<Segment>>{
    let mut turns=Vec::<Segment>::new();
    for value in values{
        let note=Note{id:text(value,"id"),at:["timestamp","createdAt","created"].iter().find_map(|k|date(&value[*k],false)),
            route:text(value,"route"),model:text(value,"model"),rewritten:text(value,"reworded"),
            files:files(&value["attachments"])?,agent:value["agent"]==true||value["steps"].is_array(),
            steps:value["steps"].as_array().map_or(0,Vec::len),
            ended:if value["blocked"]==true{Some(End::Blocked)}
                else if value["failure"]["stopped"]==true||matches!(value["end"]["kind"].as_str(),Some("stopped"|"cloakStopped")){Some(End::Stopped)}
                else if !value["failure"].is_null()||matches!(value["end"]["kind"].as_str(),Some("failed"|"unreachable")){Some(End::Failed)}
                else{None}};
        if let Some(t)=value["draft"].as_str().filter(|t|!t.trim().is_empty()){*draft=t.to_owned();}
        let message=value["text"].as_str().or_else(||value["content"].as_str()).ok_or("Missing message text")?.to_owned();
        match value["role"].as_str(){
            Some("user")=>{
                turns.push(Segment{question:message,usage:usage(value),origin:Pair{user:Some(note),assistant:None},..Default::default()});
            }
            Some("assistant")=>{
                if turns.last().is_none_or(|t|t.origin.assistant.is_some()){turns.push(Segment::default());}
                let last=turns.last_mut().unwrap();
                last.answer=message;
                if value["tokens"].is_object(){last.usage=usage(value);}
                last.origin.assistant=Some(note);
            }
            _=>return Err("Unsupported message role"),
        }
    }
    Ok(turns)
}

fn record(format:Format,original:String,created:i64)->Record{
    Record{format,original,created,imported:0,digest:String::new(),saving:None,continued:None,summary:String::new(),
        through:String::new(),summarized:None,draft_files:vec![],notes:BTreeMap::new(),route:String::new(),model:String::new()}
}

pub(super) fn chat(v:&Value,saving:Option<bool>)->Result<Conversation>{
    if v["unreadable"]==true{return Err("Marked unreadable by the old app");}
    let mac=v["turns"].is_array();
    let original=normalized(v["id"].as_str().ok_or("Missing conversation ID")?);
    if original.is_empty()||mac&&Uuid::parse_str(&original).is_err(){return Err("Invalid conversation ID");}
    let created=date(&v["created"],mac).ok_or("Missing or invalid date")?;
    let mut record=record(if mac{Format::Mac}else{Format::Desktop},original,created);
    let mut draft=text(&v["draft"],"text");
    record.draft_files=files(&v["draft"]["files"])?;
    let turns=if mac{
        record.route=if v["near"]==true{"NEAR".to_owned()}
            else if v["llama"]==true{"Local".to_owned()}
            else if v["token"]==true{
                v["tokenProvider"].as_str().unwrap_or(if v["venice"].is_object(){"Venice"}else if v["surplus"].is_object(){"Surplus"}else{"Token"}).to_owned()
            }else{"ZK API".to_owned()};
        record.model=text(v,"nearModel");
        record.summary=text(v,"compactedSummary");
        record.through=text(v,"compactedThroughTurnID");
        record.summarized=v["compactedTurnCount"].as_u64();
        if let Some(id)=v["continuedFromLocalID"].as_str(){
            record.continued=Some(Link{id:normalized(id),title:text(v,"continuedFromTitle")});
        }
        v["turns"].as_array().unwrap().iter().map(swift_turn).collect::<Result<Vec<_>>>()?
    }else{
        if let Some(id)=v["continuedFrom"]["id"].as_str(){
            record.continued=Some(Link{id:normalized(id),title:text(&v["continuedFrom"],"title")});
        }
        messages(v["messages"].as_array().ok_or("Missing messages")?,&mut draft)?
    };
    if let Some(t)=v["draft"].as_str().or_else(||v["draft"]["text"].as_str()){draft=t.to_owned();}
    let title=["taskmarketTitle","handoffTitle","title"].iter().find_map(|k|v[*k].as_str().filter(|t|!t.trim().is_empty())).unwrap_or_default();
    convert(record,turns,draft,title,saving.or_else(||v["saving"].as_bool()))
}

pub(super) fn trace(values:&[Value],name:&str)->Result<Conversation>{
    let first=values.get(1).ok_or("Empty trace")?;
    let created=date(&first["timestamp"],false).ok_or("Missing trace date")?;
    let turns=messages(&values[1..],&mut String::new())?;
    let id=Uuid::parse_str(name).map(|id|id.to_string()).unwrap_or_default();
    let mut record=record(Format::Trace,id,created);
    record.route="NEAR".to_owned();
    record.model=text(&values[0],"model");
    convert(record,turns,String::new(),"",None)
}

// The Mac chat sidebar's Export Training Trace command emits one row
// per conversation in ChatML or ShareGPT. Neither carries a date or ID.
pub(super) fn recipe(v:&Value)->Result<Conversation>{
    let (rows,role,body,user,assistant)=if let Some(rows)=v["messages"].as_array(){
        (rows,"role","content","user","assistant")
    }else if let Some(rows)=v["conversations"].as_array(){
        (rows,"from","value","human","gpt")
    }else{return Err("Choose ChatML or ShareGPT training exports")};
    if rows.is_empty()||rows.len()%2!=0{return Err("Expected complete pairs of messages");}
    let mut turns=Vec::with_capacity(rows.len()/2);
    for pair in rows.chunks_exact(2){
        if pair[0][role]!=user||pair[1][role]!=assistant{return Err("Expected only questions and answers in pairs");}
        turns.push(Segment{
            question:pair[0][body].as_str().ok_or("Missing question text")?.to_owned(),
            answer:pair[1][body].as_str().ok_or("Missing answer text")?.to_owned(),
            origin:Pair{user:Some(Note::default()),assistant:Some(Note::default())},
            ..Default::default()
        });
    }
    convert(record(Format::Recipe,String::new(),0),turns,String::new(),"",None)
}

fn convert(mut origin:Record,parts:Vec<Segment>,draft:String,label:&str,saving:Option<bool>)->Result<Conversation>{
    if parts.is_empty()&&draft.trim().is_empty()&&origin.draft_files.is_empty()&&origin.summary.is_empty(){
        return Err("No messages or draft");
    }
    let title=if label.is_empty(){
        let first=parts.iter().flat_map(|p|[&p.question,&p.answer]).chain([&draft,&origin.summary])
            .find(|t|!t.trim().is_empty()).map_or("Imported draft",String::as_str);
        first.split_whitespace().take(16).collect::<Vec<_>>().join(" ")
    }else{label.to_owned()};
    // Hash only the normalized conversation. Renaming a file, moving a folder or
    // changing the history switch must not turn an existing chat into a new one.
    let trace_id=(origin.format==Format::Trace).then(||std::mem::take(&mut origin.original));
    let content=serde_json::to_vec(&(&origin,&title,&draft,&parts)).map_err(|_|"Unreadable content")?;
    let digest=Sha256::digest(content);
    let id=identifier(&digest);
    if let Some(trace)=trace_id{origin.original=trace;}
    if origin.original.is_empty(){origin.original=id.clone();}
    origin.digest=hex::encode(digest);
    origin.saving=saving;
    let mut out=Conversation{id,title,draft,updated:origin.created,mode:Mode::Ask,saved:true,..Default::default()};
    out.preferences.separate=true;
    for (i,part)in parts.into_iter().enumerate(){
        let id=identifier(&Sha256::new().chain_update(digest).chain_update((i as u64).to_be_bytes()).finalize());
        let meta=&part.origin;
        let time=meta.assistant.as_ref().and_then(|m|m.at).or_else(||meta.user.as_ref().and_then(|m|m.at)).unwrap_or(out.updated);
        out.updated=out.updated.max(time);
        let outcome=match &meta.assistant{
            None=>Outcome::Failed("No reply was saved in the source.".into()),
            Some(Note{ended:Some(end),..})=>Outcome::Failed(end.message().into()),
            Some(_)=>Outcome::Complete,
        };
        let preferences=crate::profile::Selection{isolated:true,imported:true,..Default::default()};
        origin.notes.insert(id.clone(),part.origin);
        out.turns.push(Turn{id,when:time,mode:Mode::Ask,question:part.question,answer:part.answer,
            usage:part.usage,outcome,preferences,remote:None,receipts:vec![],sources:vec![],steps:vec![],
            review:None,operations:vec![],performance:None});
    }
    out.legacy=Some(Arc::new(origin));
    Ok(out)
}
