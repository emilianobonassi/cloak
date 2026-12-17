use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io;

pub const MAX_FRAME: usize = 1 << 20;
pub const PROFILE: &str = "cloak.pi.1";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Packet {
    pub version: u8,
    pub session: String,
    pub run: String,
    pub sequence: u64,
    pub event: Event,
}

#[derive(Serialize, Deserialize)]
#[serde(tag="kind", rename_all="snake_case", deny_unknown_fields)]
pub enum Event {
    Hello { profile:String },
    Start { prompt:String, limit:u64, writable:bool },
    ModelRequest { body:Value },
    ModelResult { stream:String },
    ToolRequest { tool:Tool },
    ToolResult { text:String },
    Complete { answer:String },
    Error { message:String },
}

/// Project effects are requests for a preview. The worker cannot commit one.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag="name",content="arguments",rename_all="snake_case",deny_unknown_fields)]
pub enum Tool {
    ListFiles {},
    ReadFile { path:String },
    SearchFiles { query:String },
    ProposeEdit { path:String, before:String, after:String },
    ProposeFile { path:String, content:String },
    ProposeRename { path:String, destination:String },
    ProposeDelete { path:String },
}

pub struct Conversation {
    pub session:String,
    run:String,
    sent:u64,
    received:u64,
}

impl Conversation {
    pub fn new(session:String,run:String)->Self {
        Self { session, run, sent:0,received:0 }
    }

    pub fn encode(&mut self, event:Event) -> io::Result<Vec<u8>> {
        let packet=Packet{version:1,session:self.session.clone(),run:self.run.clone(),sequence:self.sent+1,event};
        let frame=serde_json::to_vec(&packet)?;
        if frame.len()>MAX_FRAME {return Err(io::Error::other("The project message is too large."));}
        self.sent+=1;
        Ok(frame)
    }

    pub fn accept(&mut self, frame:&[u8])->io::Result<Event> {
        let packet:Packet=serde_json::from_slice(frame)?;
        if packet.version!=1 || packet.session!=self.session || packet.run!=self.run || packet.sequence!=self.received+1 {
            return Err(io::Error::other("The project session was interrupted."));
        }
        self.received+=1;
        Ok(packet.event)
    }
}
