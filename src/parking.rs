//! Check one parking space in a fixed view. Only completed inferences are
//! observations. A stalled stream, PTZ move or camera switch cannot count as a miss.
use crate::live::Frame;
use std::{collections::VecDeque, sync::Arc, time::{Duration, Instant}};

pub const EVENT: &str = "Possible theft";

// A manually marked covered vehicle may never be classified as a motorcycle.
// Keep a coarse, local brightness pattern, independent of stream resolution.
const WIDTH:usize=16;
const HEIGHT:usize=12;
pub fn pattern(p:&crate::person::Picture, [l,t,r,b]:[f32;4]) -> Vec<u8> {
    let mut data=Vec::with_capacity(WIDTH*HEIGHT);
    for row in 0..HEIGHT {
        for col in 0..WIDTH {
            let mut sum=0u32;
            for i in 0..4 { for j in 0..4 {
                let x=(l+(r-l)*(col as f32+(i as f32+0.5)/4.)/WIDTH as f32)*p.width as f32;
                let y=(t+(b-t)*(row as f32+(j as f32+0.5)/4.)/HEIGHT as f32)*p.height as f32;
                sum+=p.data.get(y as usize*p.stride+x as usize).copied().unwrap_or(0) as u32;
            }}
            data.push((sum/16) as u8);
        }
    }
    data
}
fn mean(data:&[u8])->f32 {
    data.iter().map(|&v|v as f32).sum::<f32>() / data.len() as f32
}
pub fn valid_pattern(data:&[u8])->bool {
    if data.len()!=WIDTH*HEIGHT {return false}
    let m=mean(data);
    data.iter().map(|&v|(v as f32-m).powi(2)).sum::<f32>() > 64.*data.len() as f32
}
// Compare contrast patterns, ignoring moderate exposure and brightness shifts.
pub fn similar(original:&[u8], current:&[u8])->bool {
    let (a,b)=(mean(original),mean(current));
    let (mut aa,mut bb,mut ab)=(0.,0.,0.);
    for (&x,&y) in original.iter().zip(current) {
        let (x,y)=(x as f32-a,y as f32-b);
        aa+=x*x; bb+=y*y; ab+=x*y;
    }
    ab>0.58*(aa*bb).sqrt()
}

// Retain encoded frames during the confirmation delay. Bound memory even
// on high bitrate streams and start saved video on a complete keyframe.
#[derive(Default)]
pub struct History {
    frames: VecDeque<Arc<Frame>>,
    bytes: usize,
}
impl History {
    pub fn push(&mut self, frame: Arc<Frame>, delay:u64) {
        self.bytes += frame.data.len();
        self.frames.push_back(frame);
        while self.frames.front().is_some_and(|f| self.bytes > 20_000_000 || f.at.elapsed().as_secs() > delay+6) {
            self.bytes -= self.frames.pop_front().unwrap().data.len();
        }
    }
    pub fn take(&mut self) -> Vec<Arc<Frame>> {
        self.bytes=0;
        self.frames.drain(..).skip_while(|f|!f.key).collect()
    }
}
#[derive(Clone, Copy)]
pub struct Vehicle {
    pub kind: &'static str,
    pub area: [f32; 4],
}
impl Vehicle {
    pub fn inside(&self, [l,t,r,b]: [f32;4]) -> bool {
        let [x,y,u,v] = self.area;
        (l..=r).contains(&((x+u)/2.)) && (t..=b).contains(&((y+v)/2.))
            && u-x > 0.02 && v-y > 0.02
    }
    fn matches(&self, candidate: &Self, tolerance: f32) -> bool {
        let [x,y,u,v] = self.area;
        let [a,b,c,d] = candidate.area;
        self.kind == candidate.kind && (x+u-a-c).abs() < 2.*tolerance*(u-x)
            && (y+v-b-d).abs() < 2.*tolerance*(v-y)
    }
}

#[derive(Default)]
pub struct Watch {
    anchor: Option<Vehicle>,
    start: Option<Instant>,
    last: Option<Instant>,
    hits: u32,
    armed: bool,
    absent: Option<Instant>,
    misses: u32,
    reported: bool,
}
impl Watch {
    pub fn status(&self) -> &'static str {
        match (self.armed, self.absent, self.anchor) {
            (true, Some(_), _) => "Checking for vehicle",
            (true, _, Some(v)) if v.kind == "Car" => "Armed · Car parked",
            (true, _, Some(v)) if v.kind == "Parked view" => "Armed · Saved view",
            (true, _, _) => "Armed · Motorcycle parked",
            (_, _, Some(_)) => "Confirming parked vehicle",
            _ if self.reported => "Vehicle moved · Waiting for return",
            _ => "Waiting for car or motorcycle",
        }
    }
    pub fn armed(&self) -> bool { self.armed }
    pub fn sample(&mut self, cars: &[Vehicle], now: Instant, delay: u64) -> Option<&'static str> {
        if self.last.is_some_and(|t| now.duration_since(t) > Duration::from_secs(6)) {
            *self = Self::default();
        }
        self.last = Some(now);
        let same = self.anchor.is_some_and(|v| cars.iter().any(|c| v.matches(c, if self.armed {0.45} else {0.15})));
        if self.armed {
            if same {
                self.absent = None;
                self.misses = 0;
            } else {
                self.misses += 1;
                let since = *self.absent.get_or_insert(now);
                if self.misses >= 3 && now.duration_since(since).as_secs() >= delay {
                    let kind = self.anchor?.kind;
                    *self = Self { reported: true, ..Self::default() };
                    return Some(kind);
                }
            }
        } else if same {
            self.hits += 1;
            self.armed = self.hits >= 4 && self.start.is_some_and(|t| now.duration_since(t).as_secs() >= 4);
        } else {
            self.anchor = cars.first().copied();
            self.start = Some(now);
            self.hits = 1;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn covered_vehicle_ignores_exposure_changes() {
        let pattern:Vec<_>=(0..WIDTH*HEIGHT).map(|i|if i%WIDTH<9 {110u8} else {50}).collect();
        assert!(valid_pattern(&pattern));
        assert!(!valid_pattern(&vec![12;WIDTH*HEIGHT]));
        assert!(similar(&pattern,&pattern.iter().map(|v|v/2+30).collect::<Vec<_>>()));
        assert!(!similar(&pattern,&vec![90;WIDTH*HEIGHT]));
        assert!(!similar(&pattern,&pattern.iter().rev().copied().collect::<Vec<_>>()));
    }
    #[test]
    fn only_a_confirmed_departure_alerts() {
        let now = Instant::now();
        let at = |s| now + Duration::from_secs(s);
        for kind in ["Car", "Motorcycle"] {
            let parked = Vehicle { kind, area:[0.2,0.3,0.5,0.7] };
            let moved = Vehicle { kind, area:[0.6,0.3,0.9,0.7] };
            assert!(parked.inside([0.1,0.2,0.55,0.9]));
            assert!(!moved.inside([0.1,0.2,0.55,0.9]));
            let mut w=Watch::default();
            for t in 0..12 {
                let cars = if t < 2 || (5..10).contains(&t) { vec![parked] } else { vec![] };
                assert_eq!(w.sample(&cars,at(t),3),None);
            }
            assert!(w.armed());
            assert_eq!(w.sample(&[parked],at(12),3),None);
            for t in 13..20 {
                assert_eq!(w.sample(&[moved],at(t),3),(t==16).then_some(kind));
            }
            assert!(!w.armed());
            for t in 20..26 { assert!(w.sample(&[parked],at(t),3).is_none()); }
            assert!(w.armed());
            for t in 35..45 { assert!(w.sample(&[],at(t),3).is_none()); }
            assert!(!w.armed());
        }
    }
}
