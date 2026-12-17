use super::Listing;
use crate::{audio, inference::Message};
use cloak_door::{LocalLoopbackClient,LocalServerError,chat_stream::ChatStreamError};
use std::{process::Stdio,time::{Duration,Instant}};
use tokio::{io::{AsyncBufReadExt,AsyncWriteExt,BufReader},sync::watch};

#[derive(Clone)]
pub(super) enum Target {
    Apple,
    Server { base:String, model:String },
}

impl Target {
    pub fn server(&self)->bool{matches!(self,Self::Server{..})}

    // These are the same bytes shown in Review request. Never serialize the
    // surrounding workspace, preferences, attachments or an ordinary chat.
    pub fn payload(&self,messages:&[Message])->Result<String,String>{
        let text=match self{
            Self::Apple=>serde_json::to_string_pretty(messages),
            Self::Server{model,..}=>serde_json::to_string_pretty(&serde_json::json!({
                "messages":messages,"model":model,"stream":true
            })),
        };
        text.map_err(|_|"Couldn’t prepare this question.".to_owned())
    }
}

pub(super) enum Request {
    List(String),
    CheckApple,
    Ask{target:Target,payload:String},
}

pub(super) struct AppleStatus{pub ready:bool,pub label:&'static str,pub detail:String}

pub(super) enum Response {
    Models(Listing),
    Availability(AppleStatus),
    Answer(String),
}

impl Request{
    pub fn server(&self)->bool{
        matches!(self,Self::List(_)|Self::Ask{target:Target::Server{..},..})
    }

    pub async fn run(self,progress:watch::Sender<String>)->Result<Response,String>{
        let limit=match self{Self::List(_)|Self::CheckApple=>12,Self::Ask{..}=>300};
        tokio::time::timeout(Duration::from_secs(limit),async move{
            match self{
                Self::List(url)=>super::available_models(url).await.map(Response::Models).map_err(|_|{
                    "No readable model list. Check the port and the server’s OpenAI-compatible API. Responses must fit in 1 MB.".to_owned()
                }),
                Self::CheckApple=>apple(None,progress).await,
                Self::Ask{target:Target::Apple,payload}=>apple(Some(payload),progress).await,
                Self::Ask{target:Target::Server{base,..},payload}=>server(base,payload,progress).await,
            }
        }).await.map_err(|_|"The request timed out. Try again.".to_owned())?
    }
}

async fn server(base:String,payload:String,progress:watch::Sender<String>)->Result<Response,String>{
    let client=LocalLoopbackClient::new(base).map_err(server_problem)?;
    let mut text=String::new();
    let mut last=Instant::now();
    // Cloak Door accepts ordinary JSON and SSE, checks any reported model
    // against the submitted ID, and only forwards visible text.
    let answer=client.stream_chat_completions(payload.as_bytes(),|piece|{
        text.push_str(piece);
        if last.elapsed()>=Duration::from_millis(45){
            progress.send_replace(text.clone());
            last=Instant::now();
        }
    }).await.map_err(server_problem)?;
    Ok(Response::Answer(answer))
}

fn server_problem(error:LocalServerError)->String{
    use LocalServerError::*;
    // An error body can include the prompt or details from another application.
    match error{
        ClientError{status:401|403,..}=>"This server requires authorization. This page sends no credentials.".into(),
        ClientError{status:404,..}=>"Check the server address and choose a currently listed chat model.".into(),
        ClientError{status:413,..}=>"The server couldn’t fit these messages. Try a shorter question or start fresh.".into(),
        ClientError{status,..}|InvalidStatus(status)=>format!("The server declined this request (HTTP {status}). Check that the selected model supports chat."),
        Stream(ChatStreamError::OtherModel)=>"The server reported a different model. Refresh the list and choose again.".into(),
        Stream(ChatStreamError::ContentFiltered)=>"The server declined this question.".into(),
        Stream(ChatStreamError::EmptyReply|ChatStreamError::ThinkingLimit)=>"No answer text came back. Try a shorter question.".into(),
        Stream(_)=>"The server didn’t finish a readable text reply. Check that it supports chat.".into(),
        _=>"Couldn’t reach this server. Check that it is running and the address is correct.".into(),
    }
}

async fn apple(payload:Option<String>,progress:watch::Sender<String>)->Result<Response,String>{
    let mut cmd=audio::platform().map_err(|_|"Apple Foundation Models needs macOS 26 or later and Cloak’s Mac helper.")?;
    if payload.is_some(){cmd.arg("foundation-ask").stdin(Stdio::piped());}
    else{cmd.arg("foundation-status");}
    let mut child=cmd.spawn().map_err(|_|"Couldn’t open Cloak’s Mac helper. Check the app installation.")?;
    let unavailable="The on-device model didn’t respond. Check availability and try again.";
    if let (Some(mut pipe),Some(payload))=(child.stdin.take(),payload){
        pipe.write_all(payload.as_bytes()).await.map_err(|_|unavailable)?;
    }
    let mut lines=BufReader::new(child.stdout.take().ok_or(unavailable)?).lines();
    while let Some(line)=lines.next_line().await.map_err(|_|unavailable)?{
        let frame:audio::Frame=serde_json::from_str(&line).map_err(|_|unavailable)?;
        let label=match frame.state.as_str(){
            "partial"=>{progress.send_replace(frame.text);continue;}
            "finished" if !frame.text.trim().is_empty()=>return Ok(Response::Answer(frame.text)),
            "finished"=>return Err("Apple Intelligence returned no text. Try a different question.".into()),
            "ready"=>"Ready",
            "ineligible"=>"Device not supported",
            "disabled"=>"Turned off",
            "preparing"=>"Preparing",
            "unavailable"=>"Unavailable",
            "error"=>return Err(frame.text),
            _=>return Err(unavailable.into()),
        };
        return Ok(Response::Availability(AppleStatus{ready:frame.state=="ready",label,detail:frame.text}));
    }
    Err(unavailable.into())
}
