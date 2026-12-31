//! Low-resolution, on-device checks for fixed camera views.
use std::{path::{Path,PathBuf},time::Instant,fs};
use serde::{Deserialize,Serialize};
use serde_json::{Value,json};

const W:usize=40;
const H:usize=28;
const N:usize=W*H;
const KEYS:[&str;7]=["blur","moved","blocked","dark","frozen","glare","changed"];
#[derive(Clone,Default,Serialize,Deserialize)]
struct Pattern{
    pixels:Vec<u8>,
    detail:f32,
    contrast:f32,
}
impl Pattern {
    fn sample(image:&[u8],width:usize)->Option<Self>{
        if width<4 || image.len()/width<4{return None}
        let height=image.len()/width;
        let mut pixels=vec![0;N];
        for y in 0..H {
            let top=y*height/H;
            let bottom=((y+1)*height/H).max(top+1);
            for x in 0..W {
                let left=x*width/W;
                let right=((x+1)*width/W).max(left+1);
                let mut sum=0;
                for row in top..bottom {sum+=image[row*width+left..row*width+right].iter().map(|v|*v as usize).sum::<usize>()}
                pixels[y*W+x]=(sum/((bottom-top)*(right-left))) as u8;
            }
        }
        let avg=image.iter().map(|v|*v as f64).sum::<f64>()/image.len() as f64;
        let contrast=(image.iter().map(|v|(*v as f64-avg).powi(2)).sum::<f64>()/image.len() as f64).sqrt() as f32;
        let mut edges=0u64;
        for y in 1..height-1 {
            for x in 1..width-1 {
                let i=y*width+x;
                let lap=4*image[i] as i32-image[i-1] as i32-image[i+1] as i32-image[i-width] as i32-image[i+width] as i32;
                edges+=lap.unsigned_abs() as u64;
            }
        }
        Some(Self{pixels,contrast,detail:edges as f32/((width-2)*(height-2)) as f32})
    }
    fn suitable(&self)->bool{self.contrast>=12. && self.detail>=1. && self.pixels.len()==N}
    // Compare directional edges outside the parking box. Moving the bike
    // alone should never count as moving the camera. Require matching
    // structure in multiple parts of the background before claiming a shift.
    fn alignment(&self,reference:&Self,zone:Option<[f32;4]>)->Option<(i32,i32,f32,f32)>{
        let mut edges=vec![];
        let mut regions=0u8;
        let gradient=|p:&[u8],i:usize|(p[i+1] as i32-p[i-1] as i32,p[i+W] as i32-p[i-W] as i32);
        for y in 2..H-2{
            for x in 2..W-2{
                let (u,v)=(x as f32/W as f32,y as f32/H as f32);
                if zone.is_some_and(|[l,t,r,b]|u>=l-0.02 && u<=r+0.02 && v>=t-0.02 && v<=b+0.02){continue}
                let (a,b)=gradient(&reference.pixels,y*W+x);
                let norm=((a*a+b*b) as f32).sqrt();
                if norm<22. {continue}
                regions|=1<<((x*2/W)+2*(y*2/H));
                edges.push((x as i32,y as i32,a,b,norm));
            }
        }
        if edges.len()<32 || regions.count_ones()<2{return None}
        let similarity=|dx:i32,dy:i32|{
            let mut score=0.;
            let mut count=0;
            for &(x,y,a,b,norm) in &edges{
                let (x,y)=(x+dx,y+dy);
                if x<1 || x>=W as i32-1 || y<1 || y>=H as i32-1{continue}
                let (c,d)=gradient(&self.pixels,y as usize*W+x as usize);
                score+=(a*c+b*d) as f32/(norm*((c*c+d*d) as f32).sqrt().max(14.));
                count+=1;
            }
            if count*3<edges.len()*2{0.}else{score/count as f32}
        };
        let baseline=similarity(0,0);
        let mut best=(0,0,baseline,baseline);
        if baseline<0.82 {
            for dy in -5..=5 {for dx in -7..=7 {
                let s=similarity(dx,dy);
                if s>best.2 {best=(dx,dy,s,baseline)}
            }}
        }
        Some(best)
    }
}

#[derive(Default)]
pub struct Inspector {
    id:String, path:PathBuf,
    reference:Option<Pattern>, latest:Option<Pattern>,
    last:Option<Instant>, last_change:Option<Instant>, fingerprint:u64,
    counts:[u8;7], samples:u32, usable:u8, offset:Option<[i32;2]>, comparable:bool,
    light:u32, glare:u32, saved:bool, zone:Option<[f32;4]>,
}
impl Inspector{
    pub fn select(&mut self,root:&Path,id:&str){
        if self.id==id{return}
        let path=root.join("camera-health").join(format!("view-{}.json",crate::util::hex(id.as_bytes())));
        let reference=fs::read(&path).ok().and_then(|v|serde_json::from_slice::<Pattern>(&v).ok()).filter(Pattern::suitable);
        *self=Self{id:id.into(),path,saved:reference.is_some(),reference,..Self::default()};
    }
    pub fn pause(&mut self){
        self.last=None;self.last_change=None;self.counts=[0;7];self.samples=0;self.usable=0;self.comparable=false;
    }
    pub fn moved(&self)->bool{self.counts[1]>=3}
    pub fn save(&mut self)->bool{
        let Some(p)=self.latest.as_ref().filter(|p|p.suitable() && self.light>30 && self.glare<30 && self.last.is_some_and(|t|t.elapsed().as_secs()<6)) else{return false};
        let saved=fs::write(&self.path,serde_json::to_vec(p).unwrap()).is_ok();
        if !saved && self.reference.is_some(){return false}
        self.saved=saved;
        self.reference=Some(p.clone());self.counts=[0;7];self.offset=None;self.comparable=false;self.saved
    }
    pub fn inspect(&mut self,small:&[u8],width:usize,zone:Option<[f32;4]>,now:Instant){
        if self.last.is_some_and(|t|now.duration_since(t).as_millis()<900){return}
        let Some(p)=Pattern::sample(small,width) else{return};
        if self.last.is_some_and(|t|now.duration_since(t).as_secs()>6){self.pause();}
        self.last=Some(now); self.zone=zone;
        let fingerprint=small.iter().fold(0xcbf29ce484222325u64,|v,p|(v^*p as u64).wrapping_mul(0x100000001b3));
        if self.fingerprint!=fingerprint {self.fingerprint=fingerprint;self.last_change=Some(now)}
        let frozen=now.duration_since(*self.last_change.get_or_insert(now)).as_secs()>=15;
        self.light=p.pixels.iter().map(|v|*v as u32).sum::<u32>()/N as u32;
        self.glare=(p.pixels.iter().filter(|v|**v>=230).count()*100/N) as u32;
        let dark=self.light<31 || p.pixels.iter().filter(|v|**v<=28).count()*10>N*8;
        let glare=self.glare>=22;
        let mut blocked=p.contrast<5.;
        let (mut blur,mut moved,mut changed)=(false,false,false);
        self.comparable=false;
        if let Some(reference)=&self.reference {
            let aligned=p.alignment(reference,zone);
            if let Some((dx,dy,best,base))=aligned {
                self.comparable=true;
                moved=best>0.54 && best>base+0.21 && (dx!=0 || dy!=0);
                if moved {self.offset=Some([dx,dy])}
                changed=base<0.28 && !moved;
            }
            let flat=(W..N-1).filter(|&i|p.pixels[i].abs_diff(p.pixels[i+1])<4 && p.pixels[i].abs_diff(p.pixels[i-W])<4 && reference.pixels[i].abs_diff(p.pixels[i])>25).count();
            blocked|=flat*100>N*43 || p.contrast<reference.contrast*0.21;
            blur=p.detail<reference.detail*0.44 && p.detail/p.contrast.max(1.)<reference.detail/reference.contrast*0.72;
            changed|=p.pixels.iter().zip(&reference.pixels).filter(|(a,b)|a.abs_diff(**b)>52).count()*100>N*57;
        }
        let flags=[blur&&!blocked&&!dark&&!glare,moved&&!blocked&&!dark&&!glare,blocked,dark,frozen,glare,changed&&!moved&&!dark&&!glare&&!blocked];
        for (count,flag) in self.counts.iter_mut().zip(flags){
            *count=if flag {count.saturating_add(1).min(8)} else {count.saturating_sub(2)};
        }
        self.samples=self.samples.saturating_add(1);
        self.usable=if p.suitable() && !dark && !glare && !blocked {self.usable.saturating_add(1)}else{0};
        self.latest=Some(p);
        if self.reference.is_none() && self.usable>=4 {self.save();}
    }
    pub fn report(&self)->Value{
        let flags:Vec<_>=KEYS.iter().enumerate().filter_map(|(i,&k)|(self.counts[i]>=if i==0 {7}else if i==4 {1}else{3}).then_some(k)).collect();
        let alignment=if self.zone.is_none(){None}else if self.moved(){Some("moved")}
            else if !self.comparable || !flags.is_empty() || self.samples<4 {Some("unknown")}else{Some("aligned")};
        json!({"age":self.last.map(|t|t.elapsed().as_secs()),"light":self.light,"glare":self.glare,
            "reference":self.reference.is_some(),"saved":self.saved,"samples":self.samples,"flags":flags,
            "alignment":alignment,"offset":self.offset.filter(|_|self.moved()),"comparable":self.comparable})
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    use std::time::Duration;
    fn scene()->Vec<u8>{(0..N).map(|i|((i*17 + i*i*29 + (i%7)*31)%170+41) as u8).collect()}
    fn test(samples:&[u8],count:u64)->Inspector{
        let mut monitor=Inspector{reference:Pattern::sample(&scene(),W),..Default::default()};
        let now=Instant::now();
        for i in 0..count{monitor.inspect(samples,W,Some([0.3,0.3,0.7,0.7]),now+Duration::from_secs(i));}
        monitor
    }
    #[test]
    fn background_alignment_excludes_parking_and_recovers(){
        let mut shifted=scene();shifted.rotate_right(3);
        let mut m=test(&shifted,4);
        assert!(m.moved());
        assert_eq!(m.report()["alignment"],"moved");
        let at=m.last.unwrap();
        for i in 1..=4 {m.inspect(&scene(),W,Some([0.3,0.3,0.7,0.7]),at+Duration::from_secs(i));}
        assert_eq!(m.report()["alignment"],"aligned");
        let mut no_bike=scene();
        for y in 10..18{no_bike[y*W+14..y*W+26].fill(80)}
        assert!(!test(&no_bike,8).moved());
        assert!(!test(&shifted,2).moved());
    }
    #[test]
    fn identify_blur_glare_dark_obstruction_freeze_and_changed_view(){
        let flags=|data:&[u8],seconds|test(data,seconds).report()["flags"].clone();
        let has=|data:&[u8],seconds,key:&str|flags(data,seconds).as_array().unwrap().iter().any(|v|v==key);
        assert!(has(&[16;N],4,"dark"));
        assert!(has(&[235;N],4,"glare"));
        assert!(has(&[100;N],4,"blocked"));
        assert!(has(&scene(),17,"frozen"));
        assert!(!has(&scene(),6,"frozen"));
        let negative:Vec<_>=scene().iter().map(|v|255-v).collect();
        assert!(has(&negative,4,"changed"));
        // Apply a low-pass filter to the actual reference, preserving layout.
        let original=scene();
        let soft:Vec<_>=(0..N).map(|i|{
            let avg=[i,(i+1)%N,(i+N-1)%N,(i+W)%N,(i+N-W)%N].iter()
                .map(|&k|original[k] as u32).sum::<u32>();
            ((avg+original[i] as u32*2)/7) as u8
        }).collect();
        assert!(has(&soft,9,"blur"));
    }
}
