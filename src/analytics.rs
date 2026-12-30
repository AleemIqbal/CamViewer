//! Camera-local rules. Coordinates are normalized to the unzoomed video.
use crate::motion::Shown;
use crate::person::{Changed, Picture};
use serde::{Deserialize,Serialize};
use std::collections::{BTreeSet,HashMap};
use std::time::Instant;

#[derive(Clone,Deserialize,Serialize,Debug,PartialEq)]
#[serde(default)]
pub struct Options {
    pub tripwire: bool, pub line:[f32;4], pub direction:i8,
    pub loiter:bool, pub dwell:u64, pub abandoned:bool, pub unattended:u64,
    pub vehicles:bool, pub animals:bool, pub zoom:bool, pub heat:bool, pub monitor:bool,
    pub labels:bool, pub parking:bool, pub zone:[f32;4], pub missing:u64,
    pub parked_view:Vec<u8>,
}
impl Default for Options {
    fn default()->Self {
        Self { labels:false,parking:false,zone:[0.2,0.25,0.8,0.9],missing:6,parked_view:vec![],
            tripwire:false,line:[0.5,0.1,0.5,0.9],direction:0,loiter:false,dwell:20,
            abandoned:false,unattended:45,vehicles:false,animals:false,zoom:false,heat:false,monitor:false }
    }
}
impl Options {
    pub fn valid(&self)->bool {
        let [a,b,c,d]=self.line;
        let [l,t,r,bottom]=self.zone;
        (self.parked_view.is_empty() || (self.parking && crate::parking::valid_pattern(&self.parked_view))) &&
        self.zone.iter().all(|v| (0.0..=1.0).contains(v)) && r-l>=0.06 && bottom-t>=0.06 && (3..=20).contains(&self.missing) &&
        self.line.iter().all(|v| (0.0..=1.0).contains(v)) && (a-c).hypot(b-d)>=0.04 &&
            (-1..=1).contains(&self.direction) && (3..=55).contains(&self.dwell) && (10..=300).contains(&self.unattended)
    }
    pub fn rules(&self)->bool { self.parking || self.tripwire || self.loiter || self.abandoned || self.animals || self.vehicles }
    pub fn active(&self)->bool { self.rules() || self.labels || self.heat || self.zoom || self.monitor }
}
pub type Tags=BTreeSet<String>;
pub const COLS:usize=32;
pub const ROWS:usize=18;
pub fn cell(x:f32,y:f32)->usize {
    ((x*COLS as f32) as usize).min(COLS-1)+COLS*((y*ROWS as f32) as usize).min(ROWS-1)
}
#[derive(Default)]
struct Visit {
    first:Option<Instant>, point:Option<(f32,f32)>, alerted:bool,
}
#[derive(Default)]
pub struct Rules {
    visits:HashMap<u32,Visit>,
    deposits:Vec<Deposit>,
}
#[derive(Default,Clone)]
struct Deposit {
    attended:Option<Instant>, stable:Option<Instant>, reported:bool,
}
fn side([a,b,c,d]:[f32;4],(x,y):(f32,f32))->f32 { (c-a)*(y-b)-(d-b)*(x-a) }

impl Rules {
    pub fn track(&mut self,o:&Options,people:&[Shown],now:Instant,tags:&mut Tags) {
        self.visits.retain(|id,_|people.iter().any(|p|p.0==*id));
        if self.deposits.is_empty() && o.abandoned { self.deposits.resize(COLS*ROWS,Deposit::default()); }
        for &(id,[l,t,r,b]) in people {
            let v=self.visits.entry(id).or_default();
            let since=v.first.get_or_insert(now);
            if o.loiter && !v.alerted && now.duration_since(*since).as_secs()>=o.dwell {
                tags.insert("Loitering".into()); v.alerted=true;
            }
            let pt=((l+r)*0.5,b);
            let [x,y,z,w]=o.line;
            let s=side(o.line,pt);
            if o.tripwire && s.abs()>0.012*(x-z).hypot(y-w) {
                if let Some(prev)=v.point.replace(pt) {
                    let path=[prev.0,prev.1,pt.0,pt.1];
                    if side(o.line,prev)*s<0. && side(path,(x,y))*side(path,(z,w))<=0. &&
                        (o.direction==0 || s.signum() as i8==o.direction) {
                        tags.insert(if s>0. {"Tripwire +"} else {"Tripwire −"}.into());
                    }
                }
            }
            if o.abandoned {
                for row in 0..ROWS { for col in 0..COLS {
                    let (px,py)=((col as f32+0.5)/COLS as f32,(row as f32+0.5)/ROWS as f32);
                    if (l-0.08..=r+0.08).contains(&px) && (t-0.04..=b+0.08).contains(&py) {
                        let d=&mut self.deposits[row*COLS+col]; d.attended=Some(now); d.stable=None;
                    }
                }}
            }
        }
    }
    // Require a new, stationary patch in a cell a person has recently left.
    // Ignore global lighting changes, motion and isolated noisy blocks.
    pub fn left_behind(&mut self,o:&Options,fresh:&Changed,changed:&Changed,now:Instant)->bool {
        if self.deposits.is_empty() || fresh.columns==0 || fresh.blocks.is_empty() { return false }
        let mut counts=[[0u32;3];COLS*ROWS];
        for (i,&new) in fresh.blocks.iter().enumerate() {
            let at=cell((i%fresh.columns) as f32/fresh.columns as f32,i as f32/fresh.blocks.len() as f32);
            counts[at][0]+=1; counts[at][1]+=new as u32;
            counts[at][2]+=changed.blocks.get(i).copied().unwrap_or(false) as u32;
        }
        let mut alert=false;
        for (v,[all,new,moving]) in self.deposits.iter_mut().zip(counts) {
            if new<3 || new*4<all { v.stable=None;v.reported=false;continue }
            if moving*8>all { v.stable=None;continue }
            let Some(last)=v.attended else {continue};
            let age=now.duration_since(last).as_secs();
            if age<2 || (age>12 && v.stable.is_none()) || v.reported {continue}
            if now.duration_since(*v.stable.get_or_insert(now)).as_secs()>=o.unattended {
                v.reported=true; alert=true;
            }
        }
        alert
    }
}

pub struct Preview { pub score:f32, pub jpeg:Vec<u8> }
impl Preview {
    pub fn from(p:&Picture,score:f32)->Option<Self> {
        if p.width==0 || p.height==0 {return None}
        let width=384usize;
        let height=(p.height*width/p.width).clamp(1,576);
        let mut pixels=Vec::with_capacity(width*height*3);
        let mut sharp=0usize;
        for y in 0..height {
            let mut prev=0u8;
            for x in 0..width {
                let [b,g,r]=p.at(x*p.width/width,y*p.height/height).map(|v|v as u8);
                sharp+=g.abs_diff(prev) as usize;prev=g;
                pixels.extend([r,g,b]);
            }
        }
        let mut jpeg=vec![];
        jpeg_encoder::Encoder::new(&mut jpeg,82).encode(&pixels,width as u16,height as u16,jpeg_encoder::ColorType::Rgb).ok()?;
        Some(Self {score:score+sharp as f32/(width*height) as f32/200.,jpeg})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn line_and_dwell_are_per_track() {
        let mut r=Rules::default(); let mut tags=Tags::new(); let now=Instant::now();
        let o=Options{tripwire:true,loiter:true,..Default::default()};
        assert!(o.valid());
        let visit=|id,x:f32| (id,[x-0.05,0.,x+0.05,0.6]);
        r.track(&o,&[visit(1,0.2)],now,&mut tags);
        r.track(&o,&[visit(2,0.9)],now,&mut tags);
        assert!(tags.is_empty());
        r.track(&o,&[visit(2,0.2)],now+Duration::from_secs(21),&mut tags);
        assert!(tags.contains("Tripwire +") && tags.contains("Loitering"));
        tags.clear();
        r.track(&o,&[visit(2,0.2)],now+Duration::from_secs(22),&mut tags);
        assert!(tags.is_empty());
    }
    #[test]
    fn object_waits_for_departure() {
        let mut r=Rules::default(); let start=Instant::now();
        let o=Options{abandoned:true,..Default::default()};
        let mut scene=Changed{columns:128,blocks:vec![false;128*72]};
        let quiet=scene.clone();
        for y in 32..36 {for x in 64..68 {scene.blocks[y*128+x]=true;}}
        r.track(&o,&[(1,[0.4,0.3,0.6,0.6])],start,&mut Tags::new());
        for (s,result) in [(0,false),(4,false),(46,false),(50,true),(51,false)] {
            assert_eq!(r.left_behind(&o,&scene,&quiet,start+Duration::from_secs(s)),result);
        }
    }
}
