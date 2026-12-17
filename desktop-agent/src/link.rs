use crate::protocol::{Conversation,Event,MAX_FRAME,PROFILE,Packet,Tool};
use nanocode_http::{layer::{BoxFuture,Error,Request,Response,Sender},types::{HeaderMap,StatusCode}};
use std::{io::{self,Read,Write},sync::{Mutex,OnceLock}};

static PIPE: OnceLock<Mutex<Conversation>>=OnceLock::new();

fn read()->io::Result<Vec<u8>> {
    let mut input=io::stdin().lock();
    let mut len=[0u8;4];
    input.read_exact(&mut len)?;
    let len=u32::from_be_bytes(len) as usize;
    if len>MAX_FRAME {return Err(io::Error::other("Frame too large"));}
    let mut bytes=vec![0;len];
    input.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn write(pipe:&mut Conversation,event:Event)->io::Result<()> {
    let msg=pipe.encode(event)?;
    let mut output=io::stdout().lock();
    output.write_all(&(msg.len() as u32).to_be_bytes())?;
    output.write_all(&msg)?;
    output.flush()
}

pub fn connect()->io::Result<Event> {
    let first=read()?;
    let packet:Packet=serde_json::from_slice(&first)?;
    let mut pipe=Conversation::new(packet.session,packet.run);
    match pipe.accept(&first)? {
        Event::Hello{profile} if profile==PROFILE=>{}
        _=>return Err(io::Error::other("Expected a compatible project session")),
    }
    write(&mut pipe,Event::Hello{profile:PROFILE.into()})?;
    let request=pipe.accept(&read()?)?;
    PIPE.set(Mutex::new(pipe)).map_err(|_|io::Error::other("Session already open"))?;
    Ok(request)
}

fn exchange(event:Event)->io::Result<Event> {
    let mut pipe=PIPE.get().unwrap().lock().map_err(|_|io::Error::other("Closed project session"))?;
    write(&mut pipe,event)?;
    pipe.accept(&read()?)
}

pub fn tool(tool:Tool)->io::Result<String> {
    match exchange(Event::ToolRequest{tool})? {
        Event::ToolResult{text}=>Ok(text),
        _=>Err(io::Error::other("Expected a project tool result")),
    }
}

pub fn finish(result:Event)->io::Result<()> {
    write(&mut *PIPE.get().unwrap().lock().map_err(|_|io::Error::other("Closed session"))?,result)
}

pub struct HostTransport;

impl Sender for HostTransport {
    fn send(&self,request:Request)->BoxFuture<'_,Result<Response,Error>> {
        Box::pin(async move {
            let bytes=request.body.collect().await?;
            let body=serde_json::from_slice(&bytes).map_err(|_|Error::new("Invalid model request"))?;
            let result=exchange(Event::ModelRequest{body}).map_err(|_|Error::new("Desktop session closed"))?;
            match result {
                Event::ModelResult{stream}=>Ok(Response::new(StatusCode::OK,HeaderMap::new(),
                    Box::pin(nanocode_sync::stream::iter([Ok(stream.into_bytes())])))),
                _=>Err(Error::new("The host couldn’t provide an answer")),
            }
        })
    }
}
