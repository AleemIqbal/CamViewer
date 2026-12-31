use super::*;
use google::Upload;
use std::io::{Seek,SeekFrom};
use md5::{Md5,Digest};

const BLOCK:u64=256*1024;
fn snapshot_name(name:&str)->bool{
    name.starts_with("snap_") && name.ends_with(".jpg") &&
        name.trim_end_matches(".jpg").bytes().all(|b|b.is_ascii_digit() || b"_-snap".contains(&b))
}
impl Drive{
    fn temp(&self,name:&str)->PathBuf{self.path.with_file_name("drive-pending").join(name)}
    pub(super) fn remove_temp(&self,j:&Job){
        if snapshot_name(&j.name){let _=fs::remove_file(self.temp(&j.name));}
    }
    fn source(&self,j:&Job)->Res<PathBuf>{
        let file=if snapshot_name(&j.name){self.temp(&j.name)}
            else{self.storage.find(&j.name).ok_or_else(||other("Recording unavailable. Reconnect the recording drive or clear failed items."))?};
        let meta=fs::symlink_metadata(&file)?;
        if !meta.is_file() || meta.len()!=j.size || millis(meta.modified()?)!=j.modified{
            return Err(other("The recording changed. Remove this entry and queue it again."))
        }
        Ok(file)
    }
    pub fn snapshot(&self,data:&[u8],camera:&str)->Res<()>{
        let mut s=self.state.lock().unwrap();
        if s.saved.user.is_empty() || !s.saved.policy.auto || !s.saved.policy.snapshots{return Ok(())}
        let name=format!("snap_{}.jpg",Local::now().format("%Y-%m-%d_%H-%M-%S_%6f"));
        let path=self.temp(&name);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(&path,data)?;
        let mut job=Job::read(&name,&path)?;
        if google::id(camera){job.camera=camera.into()}
        s.enqueue(job,false);
        self.save(&s.saved)
    }
    pub(super) fn scan(&self,version:u64,all:bool)->Res<usize>{
        let (since,policy)={
            let s=self.state.lock().unwrap();s.require(version)?;
            (if all{0}else{s.saved.since},s.saved.policy.clone())
        };
        let mut found=vec![];
        let cutoff=millis(SystemTime::now()).saturating_sub(if all{0}else{1200});
        for dir in self.storage.all(){
            for e in fs::read_dir(dir).into_iter().flatten().flatten(){
                let Some(name)=e.file_name().to_str().map(String::from).filter(|n|crate::app::clip_name(n)) else{continue};
                let Ok(t)=e.metadata().and_then(|v|v.modified()).map(millis) else{continue};
                if t<since || t>cutoff{continue}
                if let Ok(job)=Job::read(&name,&e.path()){
                    if policy.accepts(&job){found.push(job)}
                }
            }
        }
        let mut s=self.state.lock().unwrap();s.require(version)?;
        if !all && !s.saved.policy.auto{return Ok(0)}
        let mut count=0;
        for j in found{
            if s.saved.policy.accepts(&j) && s.enqueue(j,all){count+=1;}
        }
        if !all{s.saved.since=cutoff.saturating_sub(30000).max(since)}
        // An idle scan must not keep rewriting the encrypted queue.
        if count>0{self.save(&s.saved)?;}
        Ok(count)
    }
    fn verify(&self,j:&Job,meta:&Value)->Res<()>{
        if meta["id"]!=j.file || google::count(meta,"size")!=j.size || meta["trashed"]==true || meta["appProperties"]["clip"]!=j.name{
            return Err(other("The saved Drive file does not match the recording."))
        }
        let mut file=fs::File::open(self.source(j)?)?;
        let mut hash=Md5::new();let mut buf=vec![0;128*1024];
        loop{let n=file.read(&mut buf)?;if n==0{break}hash.update(&buf[..n]);}
        if meta["md5Checksum"]!=hex(&hash.finalize()){
            return Err(other("Drive checksum mismatch. The original recording is safe."))
        }
        Ok(())
    }
    fn step(&self,version:u64,j:&mut Job,device:&str,block:u64)->Res<bool>{
        let path=self.source(j)?;
        let token=self.access(version)?;
        let api=self.google()?;
        if j.file.is_empty(){
            j.file=api.reserve(&token)?;
            return Ok(false)
        }
        if j.session.is_empty(){
            // A disconnect can happen after the last PUT but before its receipt.
            // Reuse the reserved ID to avoid duplicate uploads.
            if let Some(meta)=api.get(&token,&j.file)?{self.verify(j,&meta)?;return Ok(true)}
            j.session=api.begin(&token,j,device)?;
            j.offset=0;j.sending=true;return Ok(false)
        }
        let mut data=vec![];
        if j.sending && j.offset<j.size{
            let mut file=fs::File::open(path)?;
            file.seek(SeekFrom::Start(j.offset))?;
            data.resize(block.min(j.size-j.offset) as usize,0);
            file.read_exact(&mut data)?;
        }
        {
            let s=self.state.lock().unwrap();s.require(version)?;
            if s.saved.paused || (!j.requested && (!s.saved.policy.auto || !s.saved.policy.accepts(j))){return Ok(false)}
        }
        let sent=data.len() as u64;
        match api.put(&token,j,data)?{
            Upload::Expired=>{j.session.clear();j.offset=0;j.sending=false;Ok(false)}
            Upload::More(offset)=>{
                if sent>0 && offset<=j.offset{return Err(other("Google Drive did not confirm the last block. Retrying."))}
                j.offset=offset;j.sending=true;Ok(false)
            }
            Upload::Done(meta)=>{self.verify(j,&meta)?;Ok(true)}
        }
    }
    fn maintain(&self,version:u64,p:&Policy)->Res<()>{
        let token=self.access(version)?;
        let api=self.google()?;
        let data=api.about(&token)?;
        let device={
            let mut s=self.state.lock().unwrap();s.require(version)?;
            s.quota(&data);s.saved.device.clone()
        };
        let mut total=0u64;
        if p.days>0 || p.limit>0{
            for item in api.library(&token)?{
                let props=&item["appProperties"];
                let name=props["clip"].as_str().unwrap_or("");
                let time=item["createdTime"].as_str().and_then(|v|chrono::DateTime::parse_from_rfc3339(v).ok()).map(|v|v.timestamp().max(0) as u64);
                let old=p.days>0 && time.is_some_and(|t|now().saturating_sub(t)>=86400*p.days as u64);
                if old && props["device"]==device && props["protected"]=="false" && crate::app::clip_name(name)
                    && item["name"]==name && item["trashed"]!=true
                    && !props["tags"].as_str().unwrap_or("").contains("Possible theft")
                    && !self.storage.all().iter().any(|d|d.join(name).with_extension("keep").exists()){
                    let allowed={
                        let s=self.state.lock().unwrap();s.require(version)?;
                        s.saved.policy.days==p.days && !s.saved.paused &&
                            s.saved.done.get(name).is_some_and(|r|!r.keep && item["id"]==r.file && r.size==google::count(&item,"size"))
                    };
                    if allowed{
                        api.trash(&token,item["id"].as_str().unwrap_or(""))?;
                        continue
                    }
                }
                total=total.saturating_add(google::count(&item,"size"));
            }
        }
        let mut s=self.state.lock().unwrap();s.require(version)?;
        s.cloud_bytes=total;s.next_clean=now()+3600;s.error.clear();
        Ok(())
    }
    pub fn tick(&self,weak_link:bool)->Duration{
        let idle=Duration::from_secs(2);let fast=Duration::from_millis(30);
        let (version,p,scan)={
            let mut s=self.state.lock().unwrap();
            if s.saved.user.is_empty(){return idle}
            let scan=s.saved.policy.auto && now()>=s.next_scan;
            if scan{s.next_scan=now()+20;}
            (s.version,s.saved.policy.clone(),scan)
        };
        if scan{
            if let Err(e)=self.scan(version,false){self.state.lock().unwrap().error=e.text;return idle}
        }
        let (mut j,device,rate)={
            let mut s=self.state.lock().unwrap();
            if s.version!=version{return idle}
            let queue=!s.saved.queue.is_empty();
            let hour=Local::now().hour();
            let wait=if s.saved.paused{Some("Paused")}
                else if !p.window(hour){Some("Waiting for scheduled hours")}
                else if p.wifi && !wifi(){Some("Waiting for Wi-Fi")}
                else{None};
            if let Some(reason)=wait{s.status=reason.into();return idle}
            if (p.days>0 || p.limit>0) && s.next_clean<=now() || s.next_quota<=now() {
                if s.next_check>now(){return idle}
                s.status="Checking storage".into();
                s.next_check=now()+60;
                drop(s);
                let result=self.maintain(version,&p);
                let mut s=self.state.lock().unwrap();
                if s.version==version{if let Err(e)=result{s.error=e.text;s.expires=0;}else{s.next_check=0}}
                return fast
            }
            if !queue{s.status="Up to date".into();return idle}
            let Some(j)=s.saved.queue.iter().filter(|j|j.retry<=now() && (j.requested || p.auto && p.accepts(j))).min_by_key(|j|j.priority()).cloned()
                else{s.status=if s.saved.queue.iter().any(|j|j.retry>now()){"Waiting to retry"}else{"Waiting for backup settings"}.into();return idle};
            if (s.quota>0 && s.usage.saturating_add(j.size)>s.quota) ||
                (p.limit>0 && !j.snapshot() && s.cloud_bytes.saturating_add(j.size)>p.limit as u64*1_000_000_000){
                s.status="Storage limit reached".into();return idle
            }
            if let Some(until)=s.throttle{if let Some(left)=until.checked_duration_since(Instant::now()){return left.min(idle)}}
            let mut rate=p.kbps as u64;
            if p.adaptive && weak_link{
                rate=if rate==0{64}else{rate.min(64)};s.status="Reduced speed for camera health".into()
            }else{s.status="Backing up".into()}
            s.current=j.name.clone();
            (j,s.saved.device.clone(),rate)
        };
        let before=Instant::now();
        let block=if rate==0{BLOCK*4}else{BLOCK};
        let start=j.offset;
        let persisted=(j.file.clone(),j.session.clone(),j.attempts);
        let probing=!j.sending;
        let result=self.step(version,&mut j,&device,block);
        let mut s=self.state.lock().unwrap();
        if version!=s.version{return idle}
        let Some(i)=s.saved.queue.iter().position(|a|a.name==j.name)else{return idle};
        j.requested|=s.saved.queue[i].requested;
        j.keep|=s.saved.queue[i].keep;
        let complete=matches!(result,Ok(true));
        if complete{j.offset=j.size}
        if rate>0 && !probing && start<j.offset{
            s.throttle=Some(before+Duration::from_secs_f64((j.offset-start) as f64/(rate*1024) as f64));
        }
        let mut save=complete;
        if complete{
            s.saved.last=now();
            if s.saved.today!=today(){s.saved.today=today();s.saved.bytes=0}
            s.saved.bytes=s.saved.bytes.saturating_add(j.size);s.usage=s.usage.saturating_add(j.size);
            if !j.snapshot(){
                s.cloud_bytes=s.cloud_bytes.saturating_add(j.size);
                s.saved.done.insert(j.name.clone(),Receipt{modified:j.modified,size:j.size,file:j.file.clone(),keep:j.keep});
            }
            s.saved.queue.remove(i);s.current.clear();s.error.clear();s.status="Verified".into();
        }else{
            if let Err(e)=result{
                j.sending=false;j.attempts=j.attempts.saturating_add(1);
                j.retry=now()+(10u64<<j.attempts.min(8)).min(1800);
                if e.text.starts_with("Sign in"){s.expires=0}
                j.error=e.text;s.status="Waiting to retry".into();
            }else if !probing || j.offset>start{j.retry=0;j.attempts=0;j.error.clear()}
            save|=persisted.0!=j.file || persisted.1!=j.session || persisted.2!=j.attempts;
            s.saved.queue[i]=j.clone();
        }
        if save{
            if let Err(e)=self.save(&s.saved){s.error=e.text;s.saved.paused=true;return idle}
        }
        if complete{self.remove_temp(&j)}
        fast
    }
}
fn wifi()->bool{
    #[cfg(target_os="android")] {crate::android::drive_wifi()}
    #[cfg(not(target_os="android"))] {true}
}

