//! Opt-in on-device backup. Only the worker sends file data. Network calls
//! and checksum reads never hold the queue lock or a camera lock.
mod google;
mod worker;
use crate::{storage::Storage,util::*,http::{Request,Reply}};
use google::{Google,Login,Pending};
use serde::{Serialize,Deserialize};
use serde_json::{json,Value};
use std::{collections::HashMap,fs,io::{self,Read},path::{Path,PathBuf},
    sync::{Arc,Mutex,OnceLock},time::{Duration,Instant,SystemTime,UNIX_EPOCH}};
use chrono::{Local,Timelike};
fn now()->u64{crate::health::now()}
fn millis(t:SystemTime)->u64{t.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64}
fn stopped()->Fail{bad("Google Drive is disconnected.")}
fn storage_error()->Fail{other("Could not save the private Drive settings and queue. Check disk space and permissions.")}

#[derive(Serialize,Deserialize,Default,Clone)]
#[serde(default)]
struct Policy{
    auto:bool,manual:bool,motion:bool,people:bool,animals:bool,vehicles:bool,theft:bool,protected:bool,snapshots:bool,
    wifi:bool,adaptive:bool,kbps:u32,start:u32,end:u32,days:u32,limit:u32,
}
impl Policy{
    fn window(&self,h:u32)->bool{
        if self.start==self.end {true}
        else if self.start<self.end {(self.start..self.end).contains(&h)}
        else {h>=self.start || h<self.end}
    }
    fn accepts(&self,j:&Job)->bool{
        if j.snapshot(){return self.snapshots}
        (self.manual && j.name.starts_with("rec_")) || (self.motion && j.name.starts_with("motion_")) ||
        (self.protected && j.keep) || (self.people && j.has("Person")) || (self.animals && j.has("Animal")) ||
        (self.theft && j.has("Possible theft")) || (self.vehicles && j.has("Vehicle"))
    }
    fn validate(&self)->Res<()>{
        if self.start>23 || self.end>23 || ![0,3,7,15,30,90].contains(&self.days)
            || self.limit>100000 || self.kbps>102400 || (self.kbps>0 && self.kbps<32){
            return Err(bad("Check the backup hours, upload speed and storage limits."))
        }
        if self.auto && !(self.manual||self.motion||self.people||self.animals||self.vehicles||self.theft||self.protected||self.snapshots){
            return Err(bad("Choose at least one recording type for automatic backup."))
        }
        Ok(())
    }
}
#[derive(Default,Serialize,Deserialize,Clone)]
struct Job {
    name:String,size:u64,modified:u64,camera:String,tags:Vec<String>,keep:bool,seconds:u64,
    requested:bool,file:String,session:String,offset:u64,attempts:u32,retry:u64,error:String,
    #[serde(skip)] sending:bool,
}
impl Job{
    fn read(name:&str,path:&Path)->Res<Self>{
        let info=fs::symlink_metadata(path).map_err(|_|bad("Recording unavailable."))?;
        if !info.is_file() || info.len()==0 {return Err(bad("Choose a finished recording."))}
        let side=path.with_extension("json");
        let meta:Value=fs::symlink_metadata(&side).ok().filter(|m|m.is_file() && m.len()<4096)
            .and_then(|_|fs::read(side).ok()).and_then(|d|serde_json::from_slice(&d).ok()).unwrap_or_default();
        let tags=meta["tags"].as_array().into_iter().flatten().filter_map(Value::as_str)
            .filter(|s|matches!(*s,"Person"|"Animal"|"Vehicle"|"Possible theft"|"Motion"|"Left object"|"Motorcycle"|"Car")).map(String::from).collect();
        Ok(Self{name:name.into(),size:info.len(),modified:millis(info.modified()?),
            camera:crate::app::parse_clip(name).unwrap_or("main").into(),tags,
            keep:path.with_extension("keep").is_file(),seconds:meta["seconds"].as_u64().unwrap_or(0),..Self::default()})
    }
    fn has(&self,tag:&str)->bool{self.tags.iter().any(|s|s==tag)}
    fn priority(&self)->u8{if self.has("Possible theft"){0}else if self.requested||self.keep{1}else{2}}
    fn snapshot(&self)->bool{self.name.starts_with("snap_") && self.name.ends_with(".jpg")}
    fn mime(&self)->&str{if self.snapshot(){"image/jpeg"}else{"video/mp4"}}
    fn folders(&self)->Vec<String>{
        let day=self.name.split('_').nth(1).unwrap_or_default();
        let category=if self.snapshot(){"Snapshots"}else if self.has("Possible theft"){"Theft alerts"}
            else if self.keep{"Protected"}else if self.has("Person"){"People"}else if self.has("Animal"){"Animals"}
            else if self.name.starts_with("motion_"){"Motion"}else{"Manual"};
        let camera=if self.camera=="main"{"Camera 01".into()}else{format!("Camera {}",self.camera)};
        let mut path=vec!["CamViewer".into(),camera];
        path.extend(day.split('-').map(String::from));path.push(category.into());path
    }
    fn properties(&self,device:&str)->Value{
        json!({"camviewer":if self.snapshot(){"snapshot"}else{"recording"},"device":device,"camera":self.camera,
            "clip":self.name,"tags":self.tags.join(","),"protected":self.keep.to_string(),"seconds":self.seconds.to_string()})
    }
}
#[derive(Serialize,Deserialize)]
struct Receipt { modified:u64, size:u64, file:String, keep:bool }
#[derive(Serialize,Deserialize,Default)]
#[serde(default)]
struct Saved{
    login:Login,user:String,email:String,device:String,policy:Policy,since:u64,paused:bool,queue:Vec<Job>,
    // Source identity prevents re-import after cloud retention or manual deletion.
    done:HashMap<String,Receipt>,last:u64,today:String,bytes:u64,
}
#[derive(Default)]
struct State{
    saved:Saved,version:u64,token:String,expires:u64,auth:Option<Pending>,auth_error:String,
    status:String,error:String,usage:u64,quota:u64,next_quota:u64,next_scan:u64,next_clean:u64,
    throttle:Option<Instant>,catalog:HashMap<String,Value>,current:String,cloud_bytes:u64,next_check:u64,
}
impl State{
    fn require(&self,version:u64)->Res<()>{
        if self.saved.user.is_empty() || self.version!=version {return Err(stopped())}
        Ok(())
    }
    fn quota(&mut self,v:&Value){
        self.usage=google::count(&v["storageQuota"],"usage");self.quota=google::count(&v["storageQuota"],"limit");
        self.next_quota=now()+600;
    }
    fn enqueue(&mut self,mut j:Job,explicit:bool)->bool{
        if self.saved.done.get(&j.name).is_some_and(|r|r.modified==j.modified && r.size==j.size) {return false}
        if let Some(existing)=self.saved.queue.iter_mut().find(|x|x.name==j.name){
            if explicit {existing.requested=true;existing.retry=0;existing.attempts=0;}
            return false
        }
        j.requested=explicit;self.saved.queue.push(j);true
    }
}
pub struct Drive{
    path:PathBuf,storage:Arc<Storage>,#[cfg_attr(not(windows),allow(dead_code))] port:u16,
    state:Mutex<State>, client:OnceLock<Google>,renew:Mutex<()>,
    #[cfg(any(windows,test))] app:Option<Login>,
}
impl Drive{
    pub fn open(dir:&Path,storage:Arc<Storage>,port:u16)->Self{
        let path=dir.join("google-drive.bin");
        let mut s=State::default();
        if path.exists(){
            if let Some(saved)=fs::read(&path).ok().and_then(|v|crate::vault::open(&v)).and_then(|v|serde_json::from_slice(&v).ok()){
                s.saved=saved
            }else{s.auth_error="Unable to unlock the Drive settings on this device. Connect again.".into()}
        }
        if s.saved.device.is_empty(){s.saved.device=hex(&random::<16>())}
        if s.saved.user.is_empty(){s.saved.policy=Policy{manual:true,protected:true,theft:true,adaptive:true,wifi:cfg!(target_os="android"),..Policy::default()}}
        Self{path,port,storage,state:Mutex::new(s),client:OnceLock::new(),renew:Mutex::new(()),
            #[cfg(any(windows,test))] app:Login::app()}
    }
    fn save(&self,s:&Saved)->Res<()>{
        let sealed=crate::vault::seal(&serde_json::to_vec(s).map_err(|_|storage_error())?).ok_or_else(storage_error)?;
        let tmp=self.path.with_extension("bin.tmp");
        fs::write(&tmp,sealed).and_then(|_|fs::rename(tmp,&self.path)).map_err(|_|storage_error())
    }
    fn google(&self)->Res<&Google>{
        if self.client.get().is_none(){let _=self.client.set(Google::new()?);}
        Ok(self.client.get().unwrap())
    }
    /// True when signing in needs nothing but a Google account.
    fn ready(&self)->bool{
        #[cfg(any(windows,test))] {self.app.is_some()}
        #[cfg(not(any(windows,test)))] {cfg!(target_os="android")}
    }
    /// Connected through another Google Cloud project than this build's own client.
    /// Disconnecting is then one way: this build cannot sign in to that project again.
    fn other_project(&self,login:&Login)->bool{
        #[cfg(any(windows,test))] {!login.client_id.is_empty() && self.app.as_ref().is_some_and(|a|!a.same_project(login))}
        #[cfg(not(any(windows,test)))] {let _=login;false}
    }
    /// The client for a new sign-in. drive.file shows only files made through the same Google
    /// Cloud project, so an account connected with another project's client stays on it.
    #[cfg(any(windows,test))]
    fn desktop(&self,saved:&Login,b:&Value)->Login{
        let mut login=saved.clone();
        if let Some(app)=&self.app{
            if saved.client_id.is_empty() || saved.same_project(app){
                login.client_id=app.client_id.clone();login.client_secret=app.client_secret.clone();
            }
        }else if let Some(v)=b["installed"].as_object(){
            login.client_id=v.get("client_id").and_then(Value::as_str).unwrap_or("").into();
            login.client_secret=v.get("client_secret").and_then(Value::as_str).unwrap_or("").into();
        }
        login
    }
    fn access(&self,version:u64)->Res<String>{
        let _guard=self.renew.lock().unwrap();
        let (login,old)={
            let s=self.state.lock().unwrap(); s.require(version)?;
            if !s.token.is_empty() && s.expires>now(){return Ok(s.token.clone())}
            (s.saved.login.clone(),s.token.clone())
        };
        // A refresh token belongs to one client. Only a renewed secret for that client is picked up here.
        #[cfg(any(windows,test))]
        let login=match &self.app{
            Some(app) if app.client_id==login.client_id=>Login{client_secret:app.client_secret.clone(),..login},
            _=>login,
        };
        let token=self.google()?.refresh(&login,&old)?;
        let account=self.google()?.about(&token)?;
        let mut s=self.state.lock().unwrap();s.require(version)?;
        if account["user"]["permissionId"]!=s.saved.user{return Err(bad("Sign in to the same Drive account to continue."))}
        s.quota(&account);
        // Google accepted the renewed secret: keep it for builds that no longer carry this client.
        // It already works for this run, so a full disk must not stop the backup here.
        if s.saved.login.client_secret!=login.client_secret{
            s.saved.login.client_secret=login.client_secret;let _=self.save(&s.saved);
        }
        s.token=token.clone();s.expires=now()+3200;Ok(token)
    }
    pub fn status(&self)->Value{
        let mut s=self.state.lock().unwrap();
        if s.auth.as_ref().is_some_and(|p|p.start.elapsed().as_secs()>600){s.auth=None;s.auth_error="Sign-in timed out. Please try again.".into()}
        let a=&s.saved;
        let active=a.queue.iter().find(|j|j.name==s.current).or_else(||a.queue.first());
        json!({"connected":!a.user.is_empty(),"pending":s.auth.is_some(),"configured":self.ready() || !a.login.client_id.is_empty(),
            "otherProject":self.other_project(&a.login),"authFailed":!s.auth_error.is_empty(),
            "android":cfg!(target_os="android"),"email":a.email,"usage":s.usage,"limit":s.quota,"last":a.last,
            "bytes":if a.today==today(){a.bytes}else{0},"policy":a.policy,"paused":a.paused,
            "count":a.queue.len(),"failed":a.queue.iter().filter(|j|j.attempts>0).count(),
            "current":active.map(|j|json!({"name":j.name,"size":j.size,"offset":j.offset,"retry":j.retry})),
            "error":if !s.auth_error.is_empty(){s.auth_error.as_str()}else if !s.error.is_empty(){s.error.as_str()}
                else{a.queue.iter().find(|j|!j.error.is_empty()).map_or("",|j|j.error.as_str())},"status":s.status})
    }
    fn accept(&self,version:u64,mut login:Login,token:String)->Res<()>{
        let data=self.google()?.about(&token)?;
        let id=data["user"]["permissionId"].as_str().filter(|s|!s.is_empty()).ok_or_else(||other("Google did not identify the account."))?;
        let mut s=self.state.lock().unwrap();
        if s.version!=version {return Err(stopped())}
        if !s.saved.user.is_empty() && s.saved.user!=id {return Err(bad("Disconnect the current account before switching. This keeps the queues separate."))}
        s.saved.user=id.into();s.saved.email=data["user"]["emailAddress"].as_str().unwrap_or("Google Drive").into();
        if cfg!(target_os="android"){login.account=s.saved.email.clone()}
        s.saved.login=login;s.token=token;s.expires=now()+3200;s.auth_error.clear();s.error.clear();s.quota(&data);
        s.version+=1;s.next_clean=0;s.next_check=0;
        if let Err(e)=self.save(&s.saved){s.saved=Saved::default();s.token.clear();return Err(e)}
        Ok(())
    }
    pub fn callback(&self,q:&Request,r:&mut Reply)->io::Result<()>{
        let (pending,version)={
            let mut s=self.state.lock().unwrap();
            if !s.auth.as_ref().is_some_and(|p|p.state==q.get("state") && p.start.elapsed().as_secs()<600){
                return r.send(400,"text/plain",&[],b"Invalid or expired sign-in. Return to CamViewer.")
            }
            (s.auth.take().unwrap(),s.version)
        };
        let result=(||{
            if q.get("code").is_empty(){return Err(bad("Google sign-in cancelled."))}
            let (login,token)=self.google()?.exchange(pending,q.get("code"))?;
            self.accept(version,login,token)
        })();
        let msg=if let Err(e)=result{
            let mut s=self.state.lock().unwrap();if s.version==version{s.auth_error=e.text}
            "Sign-in did not finish. Return to CamViewer for details."
        }else{"Google Drive connected. You can close this tab and return to CamViewer."};
        r.send(200,"text/plain; charset=utf-8",&[("Cache-Control","no-store"),("Referrer-Policy","no-referrer")],msg.as_bytes())
    }
    #[cfg(target_os="android")]
    pub fn android_login(&self,token:String,nonce:&str){
        let version={
            let mut s=self.state.lock().unwrap();
            if !s.auth.as_ref().is_some_and(|a|a.state==nonce && a.start.elapsed().as_secs()<600){return}
            s.auth=None;s.version
        };
        let result=if token.is_empty(){Err(bad("Google sign-in was cancelled or is unavailable. Check your connection and Google Play services, then try again."))}
            else{self.accept(version,Login::default(),token)};
        if let Err(e)=result{self.state.lock().unwrap().auth_error=e.text}
    }
    fn connect(&self,b:&Value)->Res<Value>{
        let mut s=self.state.lock().unwrap();
        s.auth_error.clear();s.version+=1;
        #[cfg(target_os="android")] {
            let nonce=hex(&random::<32>());
            s.auth=Some(Pending{state:nonce.clone(),verifier:String::new(),redirect:String::new(),login:Login::default(),start:Instant::now()});
            let _=b;return Ok(json!({"nonce":nonce}))
        }
        #[cfg(windows)] {
            let (pending,url)=Pending::new(self.port,self.desktop(&s.saved.login,b))?;
            google::launch(&url)?;
            s.auth=Some(pending);
            Ok(json!({}))
        }
        #[cfg(not(any(windows,target_os="android")))] Err(bad("Unsupported platform."))
    }
    pub fn command(&self,action:&str,b:&Value)->Res<Value>{
        if action=="connect"{return self.connect(b)}
        #[cfg(windows)]
        if action=="console"{google::launch("https://console.cloud.google.com/apis/credentials")?;return Ok(json!({}))}
        let mut s=self.state.lock().unwrap();
        if action=="disconnect" {
            let empty=Saved{device:hex(&random::<16>()),policy:Policy{manual:true,protected:true,theft:true,adaptive:true,wifi:cfg!(target_os="android"),..Policy::default()},..Saved::default()};
            self.save(&empty)?;
            for j in &s.saved.queue{self.remove_temp(j)}
            *s=State{saved:empty,version:s.version+1,..State::default()};
            return Ok(json!({}))
        }
        if action=="cancel"{s.auth=None;s.version+=1;return Ok(json!({}))}
        s.require(s.version)?;
        match action{
            "policy"=>{
                let policy:Policy=serde_json::from_value(b.clone()).map_err(|_|bad("Invalid Google Drive settings."))?;
                policy.validate()?;
                if policy.auto && !s.saved.policy.auto{s.saved.since=millis(SystemTime::now())}
                s.saved.policy=policy;
                s.next_clean=0;s.next_scan=0;s.next_check=0;
            }
            "pause"=>s.saved.paused=b["paused"].as_bool().ok_or_else(||bad("Choose pause or resume."))?,
            "retry"=>{
                for j in &mut s.saved.queue{j.retry=0;j.attempts=0;j.error.clear()}
                s.error.clear();s.next_quota=0;s.next_check=0;s.throttle=None;
            }
            "queue"=>{
                let name=b["name"].as_str().unwrap_or("");
                let path=self.storage.find(name).ok_or_else(||bad("Save the recording on this device first."))?;
                let j=Job::read(name,&path)?;
                if !s.enqueue(j,true) && !s.saved.queue.iter().any(|j|j.name==name){
                    return Ok(json!({"complete":true}))
                }
            }
            "existing"=>{
                let version=s.version;drop(s);
                return self.scan(version,true).map(|n|json!({"added":n}))
            }
            "clear"=>{
                let failed=b["failed"]==true;
                s.saved.queue.retain(|j|{if !failed || j.attempts>0{self.remove_temp(j);false}else{true}});
                if !failed{s.saved.since=millis(SystemTime::now());s.saved.policy.auto=false;}
                s.current.clear();s.error.clear();s.version+=1;
            }
            _=>return Err(bad("Unknown Google Drive action.")),
        }
        self.save(&s.saved)?;
        Ok(json!({"ok":true}))
    }
    pub fn protected(&self,name:&str,path:&Path)->Res<()>{
        let mut s=self.state.lock().unwrap();
        if s.saved.user.is_empty(){return Ok(())}
        if let Some(receipt)=s.saved.done.get_mut(name){receipt.keep=true}
        else if let Some(job)=s.saved.queue.iter_mut().find(|j|j.name==name){job.keep=true}
        else if s.saved.policy.auto && s.saved.policy.protected{
            s.enqueue(Job::read(name,path)?,false);
        }else{return Ok(())}
        self.save(&s.saved)
    }
    pub fn library(&self)->Res<Value>{
        let version=self.state.lock().unwrap().version;
        let token=self.access(version)?;
        let mut catalog=HashMap::new();let mut clips=vec![];
        for f in self.google()?.library(&token)?{
            let prop=&f["appProperties"];
            let name=prop["clip"].as_str().unwrap_or("");
            let id=f["id"].as_str().unwrap_or("");
            if !crate::app::clip_name(name) || !google::id(id) || prop["camviewer"]!="recording" || f["trashed"]==true{continue}
            let camera=crate::app::parse_clip(name).unwrap_or("main");
            let c=json!({"drive":id,"name":name,"motion":name.starts_with("motion_"),"size":google::count(&f,"size"),
                "protected":prop["protected"]=="true","tags":prop["tags"].as_str().unwrap_or("").split(',').filter(|v|!v.is_empty()).collect::<Vec<_>>(),
                "camera":if camera=="main"{"Camera 01".into()}else{format!("Camera {camera}")},"seconds":google::count(prop,"seconds")});
            catalog.insert(id.to_string(),c.clone());clips.push(c);
        }
        let mut s=self.state.lock().unwrap();s.require(version)?;s.catalog=catalog;
        clips.sort_by(|a,b|b["name"].as_str().unwrap().split_once('_').unwrap().1.cmp(a["name"].as_str().unwrap().split_once('_').unwrap().1));
        Ok(json!({"clips":clips}))
    }
    pub fn media(&self,q:&Request,r:&mut Reply)->io::Result<()>{
        let id=q.get("drive");
        let (version,c)={let s=self.state.lock().unwrap();(s.version,s.catalog.get(id).cloned())};
        let Some(c)=c else{return r.json(404,&json!({"error":"Refresh the Google Drive list."}))};
        let size=c["size"].as_u64().unwrap_or_default();
        let Some((start,end,status))=media_range(q.header("range"),size) else{
            return r.head(416,&[("Content-Range",&format!("bytes */{size}")),("Content-Length","0")])
        };
        let fetch=||self.google()?.media(&self.access(version)?,id,start,end);
        let Ok(mut input)=fetch()else{return r.json(502,&json!({"error":"Cannot read the Drive video."}))};
        let length=end-start+1;
        let len=length.to_string();let range=format!("bytes {start}-{end}/{size}");
        let attachment=format!("attachment; filename={}",c["name"].as_str().unwrap());
        let mut headers=vec![("Content-Type","video/mp4"),("Cache-Control","no-store"),("Content-Length",len.as_str()),("Accept-Ranges","bytes")];
        if status==206{headers.push(("Content-Range",&range))}
        if q.path=="/api/download"{headers.push(("Content-Disposition",&attachment))}
        r.head(status,&headers)?;
        let mut buf=[0;65536];let mut left=length;
        while left>0{
            if self.state.lock().unwrap().version!=version {break}
            let n=input.read(&mut buf[..left.min(65536) as usize])?;
            if n==0{break}
            r.write(&buf[..n])?;left-=n as u64;
        }
        Ok(())
    }
}
fn media_range(header:&str,size:u64)->Option<(u64,u64,u16)>{
    if size==0{return None}
    if header.is_empty(){return Some((0,size-1,200))}
    let (a,b)=header.strip_prefix("bytes=")?.split_once('-')?;
    let (start,end)=if a.is_empty(){(size.saturating_sub(b.parse().ok()?),size-1)}
        else{(a.parse().ok()?,if b.is_empty(){size-1}else{size.min(b.parse::<u64>().ok()?.saturating_add(1)).checked_sub(1)?})};
    (start<=end && start<size).then_some((start,end,206))
}
fn today()->String{Local::now().format("%Y-%m-%d").to_string()}

#[cfg(test)]
mod tests;

