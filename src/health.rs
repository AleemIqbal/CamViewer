//! Read the existing video connections. No extra logins, probes, or video files.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::{BTreeMap, HashMap, VecDeque}, fs, io::{BufRead,BufReader,Write}, path::{Path,PathBuf}, sync::atomic::{AtomicU64,Ordering}, time::{Instant, Duration}};

pub fn now()->u64 { chrono::Utc::now().timestamp().max(0) as u64 }

#[derive(Default)]
pub struct Measures {
    pub motion_writing:bool,
    serial:u64,
    losses:VecDeque<(Instant,u32,u32)>,
    latency:Option<(Instant,f64)>,
    writes:VecDeque<(u64,Instant)>,
    last_gap:Option<Instant>,
    gaps:u64,
    drops:u64,
    inference:Option<(Instant,f64)>,
    display:Option<(Instant,f64,Option<f64>,Option<f64>,f64)>,
    delay_rise:u8,
    recent_drops:VecDeque<Instant>,
}
impl Measures {
    pub fn new()->Self {
        static SERIAL:AtomicU64=AtomicU64::new(1);
        Self{serial:SERIAL.fetch_add(1,Ordering::Relaxed),..Default::default()}
    }
    pub fn disconnected(&mut self,unexpected:bool,writing:bool){
        if unexpected {
            self.drops+=1;
            self.recent_drops.push_back(Instant::now());
            if self.recent_drops.len()>100 {self.recent_drops.pop_front();}
            if writing || self.motion_writing {self.gap()}
        }
        self.losses.clear(); self.latency=None; self.writes.clear(); self.display=None; self.inference=None;self.delay_rise=0;
    }
    pub fn network(&mut self,rtt:Option<Duration>,received:u32,missing:u32){
        if let Some(t)=rtt {self.latency=Some((Instant::now(),t.as_secs_f64()*1000.));}
        if received>0 {
            self.losses.push_back((Instant::now(),received,missing));
            while self.losses.len()>30 {self.losses.pop_front();}
        }
    }
    pub fn gap(&mut self){
        if self.last_gap.is_none_or(|t|t.elapsed().as_secs()>=2){self.gaps+=1;}
        self.last_gap=Some(Instant::now());
    }
    // A frame recorded both manually and by motion is counted once. Pre-roll
    // writes are excluded. Use actual times of successful video writes.
    pub fn start(&mut self,other_active:bool){
        if !other_active {self.writes.clear()}
    }
    pub fn written(&mut self,seq:u64){
        if let Some(&(last,at))=self.writes.back(){
            if seq<=last {return}
            if at.elapsed().as_secs()>=2 || seq!=last+1{self.gap()}
        }
        self.writes.push_back((seq,Instant::now()));
        while self.writes.len()>600 || self.writes.front().is_some_and(|(_,t)|t.elapsed().as_secs()>=5){self.writes.pop_front();}
    }
    pub fn inference(&mut self,ms:f64){self.inference=Some((Instant::now(),ms));}
    pub fn display(&mut self,b:&Value,incoming:f64){
        let number=|key:&str,max:f64|b[key].as_f64().filter(|x|(0.0..=max).contains(x));
        if let Some(fps)=number("fps",300.) {
            let delay=number("delay",120000.);
            let previous=self.display.filter(|v|v.0.elapsed().as_secs()<8).and_then(|v|v.3);
            self.delay_rise=if previous.zip(delay).is_some_and(|(a,b)|b>a+80.) {self.delay_rise.saturating_add(1)}else{0};
            self.display=Some((Instant::now(),fps,number("dropped",100.),delay,incoming));
        }
    }
    pub fn report(&self,info:&mut Value){
        let (mut received,mut missing)=(0u64,0u64);
        for (_,r,m) in self.losses.iter().filter(|(t,_,_)|t.elapsed().as_secs()<30){
            received+=*r as u64; missing+=*m as u64;
        }
        info["serial"]=json!(self.serial);
        info["drops"]=json!(self.drops);
        info["gaps"]=json!(self.gaps);
        info["recent_drops"]=json!(self.recent_drops.iter().filter(|t|t.elapsed().as_secs()<=900).count());
        info["rising"]=json!(self.delay_rise>=2);
        if received>0 {info["loss"]=json!(missing as f64*100./(received+missing) as f64);}
        if let Some((_,ms))=self.latency.filter(|(t,_)|t.elapsed().as_secs()<50){info["latency"]=json!(ms)}
        if let Some((at,ms))=self.inference.filter(|(t,_)|t.elapsed().as_secs()<90){
            info["ai"]=json!(ms);info["ai_age"]=json!(at.elapsed().as_secs());
        }
        if let Some((at,fps,drop,delay,input))=self.display {
            info["display"]=json!(fps);info["dropped"]=json!(drop);info["delay"]=json!(delay);
            info["display_age"]=json!(at.elapsed().as_secs());info["display_input"]=json!(input);
        }
        if let (Some((_,start)),Some((_,end)))=(self.writes.front(),self.writes.back()){
            let seconds=end.duration_since(*start).as_secs_f64();
            if seconds>=1. && end.elapsed().as_secs()<2 {
                info["written"]=json!((self.writes.len()-1) as f64/seconds);
            }
        }
    }
}

/// A transparent, rule-based rating. Never infer a healthy check from missing telemetry.
pub fn assess(cameras:&mut [Value],free:Option<u64>){
    let total:f64=cameras.iter().filter(|c|c["stream"]["state"]=="Live")
        .filter_map(|c|c["stream"]["bitrate"].as_f64()).sum();
    for c in cameras{
        let s=&mut c["stream"];
        if !s.is_object(){continue}
        if total>0. {
            if let Some(bytes)=free{s["days"]=json!(bytes.saturating_sub(1_000_000_000) as f64*8./total/86400.);}
        }
        let mut problems=vec![];
        let mut score=100i32;
        let mut warn=|key,weight|{problems.push(key);score-=weight;};
        if s["state"]=="Offline"{warn("offline",100)}
        if s["state"]=="Stalled"{warn("stalled",80)}
        if !s["error"].as_str().unwrap_or("").is_empty(){warn("error",25)}
        if free.is_some_and(|v|v<1_000_000_000){warn("storage",25)}
        if s["recent_drops"].as_u64().unwrap_or(0)>=3 {warn("reconnect",20)}
        if s["state"]=="Live"{
            let n=|k:&str|s[k].as_f64().unwrap_or(0.);
            let fps=n("fps");
            if fps>0. && fps<10. {warn("fps",15)}
            if n("display_age")<90. {
                if s["display"].is_number() && n("display_input")>=10. && n("display")<0.78*n("display_input"){warn("display",12)}
                if n("dropped")>1. {warn("dropped",5)}
                if s["rising"]==true || n("delay")>1000. {warn("delay",10)}
            }
            if s["written"].is_number() && fps>=5. && n("written")<fps*0.75 {warn("written",15)}
            if n("loss")>=1. {warn("loss",12)}
            if n("latency")>250. {warn("latency",8)}
            if n("ai")>500. {warn("ai",5)}
            let img=&s["image"];
            if let Some(list)=img["flags"].as_array().filter(|_|img["age"].as_u64().is_some_and(|a|a<10)){
                for k in list {
                    match k.as_str(){
                        Some("moved")=>warn("moved",30),Some("blocked")=>warn("blocked",30),
                        Some("dark")=>warn("dark",15),Some("frozen")=>warn("frozen",35),
                        Some("blur")=>warn("blur",12),Some("changed")=>warn("changed",15),
                        Some("glare")=>warn("glare",10),_=>{}
                    }
                }
            }
        }
        if s["state"]!="Connecting" && (s["state"]!="Live" || s["fps"].as_f64().unwrap_or(0.)>0. || !problems.is_empty()){
            s["score"]=json!(score.max(0));
        }
        s["issues"]=json!(problems);
    }
}
// Aggregates are sums/counts, not averages of averages. Missing data stays missing.
const FIELDS:[&str;12]=["fps","display","written","latency","loss","delay","dropped","ai","bitrate","score","days","image_issues"];
const DAY:u64=86400;
#[derive(Default,Clone,Serialize,Deserialize)]
struct Bucket {
    sums:[f64;12], counts:[u32;12], up:u32, all:u32, gaps:u64, drops:u64,
}
impl Bucket{
    fn add(&mut self,b:&Bucket){
        for i in 0..FIELDS.len(){self.sums[i]+=b.sums[i];self.counts[i]=self.counts[i].saturating_add(b.counts[i]);}
        self.all=self.all.saturating_add(b.all); self.up=self.up.saturating_add(b.up);
        self.gaps=self.gaps.saturating_add(b.gaps); self.drops=self.drops.saturating_add(b.drops);
    }
    fn average(&self,i:usize)->Option<f64>{(self.counts[i]>0).then(||self.sums[i]/self.counts[i] as f64)}
    fn summary(&self)->Value{
        if self.all==0 {return Value::Null}
        let mut out=json!({"uptime":100.*self.up as f64/self.all as f64,"gaps":self.gaps,"drops":self.drops,"samples":self.all});
        for (i,k) in FIELDS.iter().enumerate(){out[*k]=json!(self.average(i));}
        out
    }
}
type Records=BTreeMap<u64,Bucket>;
#[derive(Default)]
pub struct History {
    dir:PathBuf,
    records:HashMap<String,Records>,
    pending:HashMap<String,Records>,
    previous:HashMap<String,(u64,u64,u64)>,
    last_flush:u64,
    failed:bool,
}
impl History {
    pub fn open(root:&Path)->Self{
        let mut me=Self{dir:root.join("camera-health"),..Default::default()};
        let t=now();
        let _=fs::create_dir_all(&me.dir);
        me.prune(t);
        for day in (t/DAY).saturating_sub(30)..=t/DAY {
            let Ok(f)=fs::File::open(me.dir.join(format!("{day}.jsonl"))) else{continue};
            for line in BufReader::new(f).lines().map_while(Result::ok){
                let Ok((id,time,b))=serde_json::from_str::<(String,u64,Bucket)>(&line) else {continue};
                if time>t || t-time>=30*DAY {continue}
                let step=if t-time>DAY {900}else{60};
                me.records.entry(id).or_default().entry(time/step*step).or_default().add(&b);
            }
        }
        me
    }
    fn prune(&mut self,t:u64){
        for file in fs::read_dir(&self.dir).into_iter().flatten().flatten(){
            if file.file_name().to_string_lossy().strip_suffix(".jsonl").and_then(|s|s.parse::<u64>().ok())
                .is_some_and(|day|day<(t/DAY).saturating_sub(30)){let _=fs::remove_file(file.path());}
        }
        for rows in self.records.values_mut(){
            let old=std::mem::take(rows);
            for (when,b) in old {
                let age=t.saturating_sub(when);
                if age<30*DAY {
                    let k=if age>DAY {when/900*900}else{when};
                    rows.entry(k).or_default().add(&b);
                }
            }
        }
    }
    pub fn flush(&mut self,t:u64){
        if self.last_flush/3600!=t/3600 {self.prune(t)}
        self.last_flush=t;
        let mut failed=false;
        for (id,rows) in &mut self.pending{
            rows.retain(|when,b|{
                if t.saturating_sub(*when)>3600{return false}
                let out=fs::OpenOptions::new().append(true).create(true).open(self.dir.join(format!("{}.jsonl",*when/DAY)))
                    .and_then(|mut f|writeln!(f,"{}",json!((id,when,b))));
                failed|=out.is_err();out.is_err()
            });
        }
        self.failed=failed;
    }
    pub fn sample(&mut self,cameras:&Value,t:u64){
        for c in cameras["cameras"].as_array().into_iter().flatten(){
            let s=&c["stream"];
            let Some(id)=c["id"].as_str().filter(|_|s.is_object()) else{continue};
            let live=s["state"]=="Live";
            let int=|k:&str|s[k].as_u64().unwrap_or(0);
            let (serial,gaps,drops)=(int("serial"),int("gaps"),int("drops"));
            let (_,g,d)=self.previous.insert(id.to_string(),(serial,gaps,drops)).filter(|p|p.0==serial).unwrap_or_default();
            let mut b=Bucket{all:1,up:live as u32,gaps:gaps.saturating_sub(g),drops:drops.saturating_sub(d),..Default::default()};
            for (i,k) in FIELDS.iter().enumerate(){
                    if !live && *k!="score" {continue}
                    if *k=="image_issues" && s["image"]["age"].as_u64().is_some_and(|age|age<10) {
                        b.sums[i]=s["image"]["flags"].as_array().map_or(0,Vec::len) as f64;
                        b.counts[i]=1;continue;
                    }
                    if matches!(*k,"display"|"delay"|"dropped") && int("display_age")>=5 {continue}
                    if *k=="ai" && int("ai_age")>=5 {continue}
                    if let Some(v)=s[*k].as_f64().filter(|v|i!=0 || *v>0.) {b.sums[i]=v;b.counts[i]=1;}
            }
            for map in [&mut self.records,&mut self.pending]{
                map.entry(id.into()).or_default().entry(t/60*60).or_default().add(&b);
            }
        }
        if self.last_flush/60!=t/60 {self.flush(t)}
    }
    pub fn series(&self,id:&str,range:&str,t:u64)->Value{
        let (span,step)=match range{"24h"=>(DAY,900),"7d"=>(7*DAY,3600),"30d"=>(30*DAY,21600),_=>(3600,60)};
        let first=(t/step*step).saturating_sub(span-step);
        let mut points=vec![Bucket::default();(span/step) as usize];
        let (mut total,mut recent)=(Bucket::default(),Bucket::default());
        if let Some(rows)=self.records.get(id){
            for (&k,b) in rows.range(first..=t) {
                points[((k-first)/step) as usize].add(b);total.add(b);
                if t-k<=900 {recent.add(b)}
            }
        }
        json!({"id":id,"first":first,"step":step,"summary":total.summary(),"recent":recent.summary(),
            "points":points.iter().map(Bucket::summary).collect::<Vec<_>>(),"save_error":self.failed})
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn history_survives_restart_and_excludes_idle_time(){
        let root=std::env::temp_dir().join(format!("cam-health-{}",crate::util::hex(&crate::util::random::<10>())));
        let mut h=History::open(&root);
        let t=now()/60*60;
        let data=|state:&str,gaps:u64|json!({"cameras":[{"id":"gate","stream":{"state":state,"fps":20.,"serial":1,"gaps":gaps,"drops":gaps,"display":4,"display_age":9}},{"id":"idle","stream":null}]});
        h.sample(&data("Live",0),t-2*DAY);
        h.sample(&data("Live",0),t-120);
        h.sample(&data("Offline",1),t-115);
        h.sample(&data("Live",1),t-110);
        h.sample(&data("Live",1),t);
        h.flush(t);
        let h=History::open(&root);
        let recent=h.series("gate","1h",t);
        assert_eq!(recent["summary"]["uptime"],75.);
        assert_eq!(recent["summary"]["gaps"],1);
        assert_eq!(recent["summary"]["fps"],20.);
        assert!(recent["summary"]["display"].is_null());
        assert!(recent["points"][58].is_null());
        assert_eq!(h.series("gate","24h",t)["summary"]["samples"],4);
        assert_eq!(h.series("gate","7d",t)["summary"]["samples"],5);
        assert_eq!(h.series("gate","30d",t)["points"].as_array().unwrap().len(),120);
        assert!(h.series("idle","30d",t)["summary"].is_null());
        fs::remove_dir_all(&root).unwrap();
    }
    #[test]
    fn recording_gaps_exclude_normal_stops(){
        let mut m=Measures::new();
        m.written(50);m.written(51);m.written(51);
        m.start(false);m.written(300);
        m.disconnected(true,false);
        assert_eq!(m.gaps,0);
        m.written(340);m.written(345);
        assert_eq!(m.gaps,1);
        let mut m=Measures::new();
        m.disconnected(true,true);
        assert_eq!(m.gaps,1);
    }
    #[test]
    fn diagnose_rendering_network_recording_and_delay(){
        let mut m=Measures::new();
        m.network(Some(Duration::from_millis(34)),98,2);
        for ms in [100,300,550]{m.display(&json!({"fps":11,"delay":ms,"dropped":5}),20.)}
        let mut v=vec![json!({"stream":{"state":"Live","fps":20,"written":5,"bitrate":800000}})];
        m.report(&mut v[0]["stream"]);
        assess(&mut v,Some(9_640_000_000));
        let s=&v[0]["stream"];
        assert_eq!(s["latency"],34.);
        assert_eq!(s["loss"],2.);
        assert_eq!(s["days"],1.);
        assert_eq!(s["issues"],json!(["display","dropped","delay","written","loss"]));
    }
}
