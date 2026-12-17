use crate::{chat::{Source,fresh},files::{Files,Index,Origin}};
use anyhow::{Result,bail,Context as _};
use cloak_core::rag::LocalFolderRagIndex;
use serde::{Deserialize,Serialize};
use std::sync::{Arc,Mutex,Weak};
use unicode_normalization::{UnicodeNormalization,char::is_combining_mark};

#[derive(Clone,Serialize,Deserialize,PartialEq,Eq)]
pub struct Recipe {
    pub id:String,
    pub title:String,
    pub phrases:Vec<String>,
}

pub fn fold(s:&str)->String{s.nfd().filter(|c|!is_combining_mark(*c)).flat_map(char::to_lowercase).collect()}

impl Recipe {
    pub fn builtins()->[Self;2]{
        [Self::preset("renewal","Renewal review","renew,notice of nonrenewal,roll over,rolls over,extends automatically,automatically extends,successive terms,notice of cancellation"),
         Self::preset("workshop","Workshop schedule","workshop,Saturday,places per class")]
    }
    fn preset(id:&str,title:&str,terms:&str)->Self{
        Self{id:id.into(),title:title.into(),phrases:terms.split(',').map(str::to_string).collect()}
    }
    pub fn draft(title:&str,phrases:&str)->Result<Self>{
        let title=title.trim();
        let mut found=std::collections::HashSet::new();
        let phrases=phrases.split([',','\n']).map(str::trim).filter(|p|!p.is_empty()&&found.insert(fold(p))).map(str::to_string).collect::<Vec<_>>();
        if title.is_empty()||title.chars().count()>80||title.chars().any(char::is_control){bail!("Use a title of up to 80 characters.");}
        if !(1..=12).contains(&phrases.len())||phrases.iter().any(|p|p.chars().count()>100||p.chars().any(char::is_control)){
            bail!("Choose 1–12 search phrases of up to 100 characters each.");
        }
        Ok(Self{id:fresh(),title:title.into(),phrases})
    }
    pub fn parse(value:&str)->Result<Self>{
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Proposal{title:String,phrases:Vec<String>}
        let raw=value.find('{').zip(value.rfind('}')).and_then(|(a,b)|value.get(a..=b)).context("No recipe returned.")?;
        let p:Proposal=serde_json::from_str(raw)?;
        Self::draft(&p.title,&p.phrases.join("\n"))
    }
    pub fn named(files:&Files,id:&str)->Option<Self>{
        Self::builtins().into_iter().chain(files.data.recipes.iter().cloned()).find(|r|r.id==id)
    }
    pub fn unique(&self,files:&Files,existing:Option<&str>)->bool{
        let title=fold(&self.title);
        !Self::builtins().iter().chain(files.data.recipes.iter()).any(|r|Some(r.id.as_str())!=existing && fold(&r.title)==title)
    }
}

pub struct Review {
    pub id:String,
    pub recipe:Recipe,
    pub folder:String,
    pub label:String,
    index:Weak<Mutex<LocalFolderRagIndex>>,
    pub result:Option<Result<Report>>,
}
pub struct Report{
    pub entries:Vec<Entry>,
    pub included:Vec<bool>,
    pub hits:Vec<Source>,
}
pub struct Entry{
    pub path:String,
    pub readable:bool,
    pub matches:std::ops::Range<usize>
}

impl Review{
    pub fn prepare(files:&Files,recipe:Recipe,folder:&str)->Option<(Self,impl FnOnce()->Result<Report>+Send+'static)>{
        let Index::Ready(info,index)=files.indexes.get(folder)? else{return None;};
        let review=Self{id:fresh(),recipe:recipe.clone(),folder:folder.into(),label:files.data.folder(folder)?.name.clone(),
            index:Arc::downgrade(index),result:None};
        let index=index.clone();
        let key=info.id.clone();
        let scope=folder.to_string();
        Some((review,move||{
            let docs=index.lock().map_err(|_|anyhow::anyhow!("Refresh the folder."))?.library_documents(&key)?;
            let phrases=recipe.phrases.iter().map(|s|fold(s)).collect::<Vec<_>>();
            let mut hits=Vec::new();
            let entries=docs.into_iter().map(|doc|{
                let path=doc.relative_path;
                let start=hits.len();
                let readable=!doc.passages.is_empty();
                for p in doc.passages {
                    let value=fold(&p.text);
                    if phrases.iter().any(|term|value.contains(term)){
                        hits.push(Source{name:format!("{path} · {}",p.citation),text:p.text,from_project:None,
                            origin:Some(Origin{id:scope.clone(),location:Some(crate::files::Location::Passage(path.clone(),p.citation))})});
                    }
                }
                Entry{path,readable,matches:start..hits.len()}
            }).collect();
            Ok(Report{entries,included:(0..hits.len()).map(|i|i<6).collect(),hits})
        }))
    }
    pub fn current(&self,files:&Files)->bool{
        matches!(files.indexes.get(&self.folder),Some(Index::Ready(_,index)) if Weak::ptr_eq(&self.index,&Arc::downgrade(index)))
            && Recipe::named(files,&self.recipe.id).as_ref()==Some(&self.recipe)
    }
}

impl Report {
    pub fn markdown(&self,r:&Review)->String{
        let mut text=format!("# {}\n\n{}\n\nSearch phrases · {}\n",r.recipe.title,r.label,r.recipe.phrases.join(", "));
        for e in &self.entries {
            text.push_str(&format!("\n## {}\n",e.path));
            if e.matches.is_empty(){
                text.push_str(if e.readable{"\nNo match in indexed passages. Review the original.\n"}else{"\nNo readable text. Review the original.\n"});
            }else{
                for i in e.matches.clone(){
                    let p=&self.hits[i];
                    text.push_str(&format!("\n{}\n\n{}\n",p.name,p.text));
                }
            }
        }
        text
    }
    pub fn selected(&self)->Vec<Source>{
        self.hits.iter().zip(&self.included).filter(|(_,sel)|**sel).map(|(s,_)|s.clone()).collect()
    }
}
