//! Tell people from everything else that moves. The model runs on this device: no picture leaves it.
//! Two sizes of YOLOX (Megvii, Apache License 2.0), see assets/people.txt. The small one is quick but takes
//! a covered motorcycle for a person, so nobody counts until the bigger one agrees.
use rten::{Model, RunOptions, ThreadPool};
use rten_tensor::prelude::*;
use rten_tensor::NdTensor;
use std::sync::mpsc::{Receiver, SyncSender};
use std::sync::Arc;
use std::time::{Duration, Instant};

static QUICK: &[u8] = include_bytes!("../assets/people.onnx");
static CAREFUL: &[u8] = include_bytes!("../assets/people-check.bin");
const SIDE: usize = 416;               // the model's picture, a square
const SURE: f32 = 0.5;                 // what the careful model must say about someone new
const NEW: f32 = 0.15;                 // how much of a person hides the usual scene: a shadow or a covered bike in the wind has up to 0.09, people from 0.23
const KNOWN: f32 = 0.1;                // the same for someone already known
const FAINT: f32 = 0.25;               // enough for a closer look, and for someone already known

/// A whole decoded picture: brightness, then colour at half the size.
pub struct Picture { pub data: Vec<u8>, pub width: usize, pub height: usize, pub stride: usize, pub rows: usize, pub colour: Colour }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Colour { Pairs, Planes, None }
impl Picture {
    pub(crate) fn at(&self, x: usize, y: usize) -> [f32; 3] {
        let get = |i: usize| self.data.get(i).map_or(128., |&v| v as f32);
        let from = self.stride * self.rows;
        let (u, v) = match self.colour {
            Colour::Pairs => { let i = from + y / 2 * self.stride + x / 2 * 2; (get(i), get(i + 1)) }
            Colour::Planes => { let (half, i) = (self.stride / 2, y / 2 * (self.stride / 2) + x / 2); (get(from + i), get(from + half * (self.rows / 2) + i)) }
            Colour::None => (128., 128.),
        };
        let (l, u, v) = (1.164 * (get(y * self.stride + x) - 16.), u - 128., v - 128.);
        [l + 2.017 * u, l - 0.392 * u - 0.813 * v, l + 1.596 * v].map(|c| c.clamp(0., 255.))   // blue, green, red
    }
    /// A square of the picture at the model's size, grey where the picture ends.
    fn square(&self, (left, top, side): (usize, usize, usize)) -> NdTensor<f32, 4> {
        let mut out = vec![114f32; 3 * SIDE * SIDE];
        let step = side as f32 / SIDE as f32;
        let looks = (step.round() as usize).clamp(1, 3);       // average a few points instead of skipping them
        for y in 0..SIDE {
            for x in 0..SIDE {
                let place = |n: usize, k: usize| ((n as f32 + (k as f32 + 0.5) / looks as f32) * step) as usize;
                if left + place(x, looks - 1) >= self.width || top + place(y, looks - 1) >= self.height { continue }
                let mut sum = [0f32; 3];
                for ky in 0..looks { for kx in 0..looks {
                    let c = self.at(left + place(x, kx), top + place(y, ky));
                    for i in 0..3 { sum[i] += c[i] }
                } }
                for i in 0..3 { out[(i * SIDE + y) * SIDE + x] = sum[i] / (looks * looks) as f32 }
            }
        }
        NdTensor::from_data([1, 3, SIDE, SIDE], out)
    }
}

/// Someone in the picture: how sure, and where (left, top, right, bottom).
#[derive(Clone, Copy, Debug)]
pub struct Person { pub score: f32, pub area: [f32; 4] }

/// The blocks of 8 by 8 that changed, row by row.
#[derive(Default, Clone)]
pub struct Changed { pub blocks: Vec<bool>, pub columns: usize }
impl Changed {
    /// The part of the picture to look at: around the movement and the people already known,
    /// so that someone far away is not made tiny.
    pub fn square(&self, width: usize, height: usize, known: &[[f32; 4]]) -> (usize, usize, usize) {
        let columns = self.columns.max(1);
        let (mut l, mut t, mut r, mut b) = (usize::MAX, usize::MAX, 0, 0);
        let changed = (0..self.blocks.len()).filter(|i| self.blocks[*i]).map(|i| { let (x, y) = (i % columns * 8, i / columns * 8); [x, y, x + 8, y + 8] });
        let known = known.iter().map(|a| { let [l, t, r, b] = a.map(|v| v.max(0.) as usize); [l.min(width), t.min(height), r.min(width), b.min(height)] });
        for [x0, y0, x1, y1] in changed.chain(known) { (l, t, r, b) = (l.min(x0), t.min(y0), r.max(x1), b.max(y1)) }
        let whole = width.max(height);
        if r == 0 { return (0, 0, whole) }
        let side = ((r - l).max(b - t) * 8 / 5).max(SIDE).max(height / 2).min(whole);
        let start = |from: usize, to: usize, size: usize| ((from + to) / 2).saturating_sub(side / 2).min(size.saturating_sub(side));
        (start(l, r, width), start(t, b, height), side)
    }
    /// How much of this area is marked, from 0 to 1.
    pub fn part(&self, area: &[f32; 4]) -> f32 {
        let columns = self.columns.max(1);
        let [l, t, r, b] = area.map(|v| (v.max(0.) / 8.) as usize);
        let (mut all, mut hit) = (0, 0);
        for y in t..=b { for x in l..=r.min(columns - 1) {
            if let Some(&c) = self.blocks.get(y * columns + x) { all += 1; hit += c as usize }
        } }
        hit as f32 / all.max(1) as f32
    }
    /// Does this person move? A coat on a hook or a poster does not.
    fn touches(&self, p: &Person) -> bool {
        let columns = self.columns.max(1);
        let block = |v: f32| (v.max(0.) / 8.) as usize;
        let [l, t, r, b] = p.area.map(block);
        let (mut all, mut hit) = (0, 0);
        for y in t..=b { for x in l..=r.min(columns - 1) {
            if let Some(&c) = self.blocks.get(y * columns + x) { all += 1; hit += c as usize }
        } }
        hit >= 2 && hit * 50 >= all
    }
}

/// Put a model back together whose weights were stored in half precision by tools/pack-model.py.
fn unpack(packed: &[u8]) -> Option<Vec<u8>> {
    let number = |at: usize| Some(u32::from_le_bytes(packed.get(at..at + 4)?.try_into().ok()?) as usize);
    let count = number(0)?;
    let from = 8 + count * 8;
    let mut rest = packed.get(from..from + number(from - 4)?)?;
    let mut weights = packed.get(from + rest.len()..)?;
    let mut out = Vec::with_capacity(rest.len() + weights.len() * 2);
    for i in 0..count {
        let (at, size) = (number(4 + i * 8)?, number(8 + i * 8)?);
        let (before, after) = rest.split_at_checked(at.checked_sub(out.len())?)?;
        out.extend(before);
        rest = after;
        let (mine, more) = weights.split_at_checked(size / 2)?;
        for h in mine.chunks_exact(2) { out.extend(half(u16::from_le_bytes([h[0], h[1]])).to_le_bytes()) }
        weights = more;
    }
    out.extend(rest);
    Some(out)
}
fn half(h: u16) -> f32 {
    let (sign, power, part) = (if h >> 15 == 1 { -1. } else { 1. }, (h >> 10 & 31) as i32, (h & 1023) as f32);
    sign * if power == 0 { part * 2f32.powi(-24) } else { (1. + part / 1024.) * 2f32.powi(power - 15) }
}

/// The usual scene, learned in small grey blocks. What was there all along is not a person, however much it
/// looks like one: a covered motorcycle, a coat, a poster.
#[derive(Default)]
pub struct Scene { usual: Vec<f32>, sway: Vec<f32> }
impl Scene {
    /// What is new in a picture. Also learns from it, slower where the people already known are.
    /// `turned`: the camera itself moves.
    pub fn new_in(&mut self, view: &[u8], columns: usize, turned: bool, known: &[[f32; 4]]) -> Changed {
        let mut fresh: Vec<bool> = if self.usual.len() != view.len() || turned { vec![] } else {
            // A cover in the wind keeps changing: that much is usual for it.
            view.iter().zip(&self.usual).zip(&self.sway).map(|((v, u), s)| (*v as f32 - u).abs() > (3. * s).clamp(16., 48.)).collect()
        };
        let count = fresh.iter().filter(|f| **f).count();
        if fresh.is_empty() || count * 10 > fresh.len() * 7 {        // a first look, or the light was switched
            self.usual = view.iter().map(|v| *v as f32).collect();
            self.sway = vec![4.; view.len()];
            return Changed { blocks: vec![false; view.len()], columns };
        }
        // A shadow or a light leaves the pattern of what it falls on, a person hides it.
        for i in 0..fresh.len() { if fresh[i] { fresh[i] = self.hidden(view, columns, i) } }
        for (i, ((v, u), s)) in view.iter().zip(&mut self.usual).zip(&mut self.sway).enumerate() {
            let (x, y) = ((i % columns.max(1) * 8 + 4) as f32, (i / columns.max(1) * 8 + 4) as f32);
            let taken = known.iter().any(|a| x > a[0] && x < a[2] && y > a[1] && y < a[3]);
            let step = if taken { 0.04 } else { 0.25 };       // someone else's bike belongs here after some minutes
            let off = *v as f32 - *u;
            *u += off.clamp(-step, step);
            if !taken { *s += ((off.abs() - *s) * 0.02).clamp(-0.1, 0.1) }
        }
        Changed { blocks: fresh, columns }
    }
    /// Is the usual pattern around this block gone? Compares 5 by 5 blocks, whatever their brightness.
    fn hidden(&self, view: &[u8], columns: usize, i: usize) -> bool {
        let (x, y, rows) = (i % columns, i / columns, view.len() / columns);
        let around = || (y.saturating_sub(2)..(y + 3).min(rows)).flat_map(move |y| (x.saturating_sub(2)..(x + 3).min(columns)).map(move |x| y * columns + x))
            .map(|i| (view[i] as f32, self.usual[i]));
        let n = around().count() as f32;
        let (a, b) = around().fold((0., 0.), |s, (v, u)| (s.0 + v / n, s.1 + u / n));
        let (ab, aa, bb) = around().fold((0., 0., 0.), |s, (v, u)| (s.0 + (v - a) * (u - b), s.1 + (v - a).powi(2), s.2 + (u - b).powi(2)));
        let plain = 16. * n;                   // too even to tell, now and before
        (aa >= plain || bb >= plain) && ab < 0.6 * (aa * bb).sqrt()
    }
}

pub struct Finder { model: Model, threads: Arc<ThreadPool> }
impl Finder {
    pub fn quick() -> Result<Finder, String> { Self::load(QUICK.to_vec()) }
    pub fn careful() -> Result<Finder, String> { Self::load(unpack(CAREFUL).ok_or("people detection is damaged")?) }
    pub fn load(model: Vec<u8>) -> Result<Finder, String> {
        let model = Model::load(model).map_err(|e| format!("people detection could not start ({e})"))?;
        // Leave most of the device to the video.
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get() / 2).clamp(1, 2);
        Ok(Finder { model, threads: Arc::new(ThreadPool::with_num_threads(threads)) })
    }
    /// Everyone in this square of the picture.
    pub fn people(&self, picture: &Picture, square: (usize, usize, usize)) -> Result<Vec<Person>, String> {
        self.classify(picture, square, &mut Vec::new())
    }
    fn classify(&self, picture:&Picture, square:(usize,usize,usize), others:&mut Vec<(&'static str,Person)>)->Result<Vec<Person>,String> {
        let mut options = RunOptions::default();
        options.thread_pool = Some(self.threads.clone());
        let out = self.model.run_one(picture.square(square).view().into(), Some(options)).map_err(|e| format!("people detection stopped ({e})"))?;
        let out: NdTensor<f32, 3> = out.try_into().map_err(|_| "people detection gave no answer")?;
        Self::detections(&out, square, others)
    }
    fn detections(out: &NdTensor<f32, 3>, square: (usize, usize, usize), others: &mut Vec<(&'static str, Person)>) -> Result<Vec<Person>, String> {
        let (rows, scale) = (out.view(), square.2 as f32 / SIDE as f32);
        let (mut found, mut offset) = (vec![], 0);
        for step in [8usize, 16, 32] {
            let grid = SIDE / step;
            for gy in 0..grid { for gx in 0..grid {
                // Every cell has a row, including background cells skipped below.
                let row = offset + gy * grid + gx;
                let v = |i: usize| rows[[0, row, i]];
                if v(4) < FAINT { continue }
                // YOLOX uses COCO class order. Keep the same winning-class
                // requirement for people, and classify other moving subjects separately.
                let class=(1..80).fold(0, |a,b| if v(5+b)>v(5+a) {b} else {a});
                let score=v(4)*v(5+class);
                if score >= FAINT {
                    let s = step as f32 * scale;
                    let (x, y) = (square.0 as f32 + (v(0) + gx as f32) * s, square.1 as f32 + (v(1) + gy as f32) * s);
                    let (w, h) = (v(2).exp() * s / 2., v(3).exp() * s / 2.);
                    let p=Person { score, area: [x - w, y - h, x + w, y + h] };
                    if class==0 { found.push(p) }
                    else if score>=0.55 {
                        match class {
                            2 => others.push(("Car",p)),
                            3 => others.push(("Motorcycle",p)),
                            1 | 5..=8 => others.push(("Vehicle",p)),
                            14..=23 => others.push(("Animal",p)),
                            _ => {}
                        }
                    }
                }
            } }
            offset += grid * grid;
        }
        found.sort_by(|a, b| b.score.total_cmp(&a.score));
        // Several output cells often describe the same animal or vehicle.
        others.sort_by(|a,b| b.1.score.total_cmp(&a.1.score));
        let mut kept = Vec::new();
        others.retain(|(_,p)| {
            if kept.len() >= 48 || kept.iter().any(|a| shared(a,&p.area)>0.45) { return false }
            kept.push(p.area);
            true
        });
        Ok(found)
    }
    // Use a separate crop so a stationary vehicle remains visible even when
    // the motion detector is following someone elsewhere in the picture.
    fn parked(&self, picture:&Picture, zone:[f32;4]) -> Result<Vec<crate::parking::Vehicle>,String> {
        let (w,h)=(picture.width as f32,picture.height as f32);
        let [l,t,r,b]=zone;
        let side=(((r-l)*w).max((b-t)*h)*1.35).ceil() as usize;
        let side=side.min(picture.width.max(picture.height)).max(1);
        let left=(((l+r)*w/2.) as usize).saturating_sub(side/2).min(picture.width.saturating_sub(side));
        let top=(((t+b)*h/2.) as usize).saturating_sub(side/2).min(picture.height.saturating_sub(side));
        let mut objects=vec![];
        self.classify(picture,(left,top,side),&mut objects)?;
        Ok(objects.into_iter().filter(|(k,_)| matches!(*k,"Car"|"Motorcycle")).map(|(kind,p)|{
            let [x,y,u,v]=p.area;
            crate::parking::Vehicle {kind,area:[x/w,y/h,u/w,v/h].map(|v|v.clamp(0.,1.))}
        }).filter(|car|car.inside(zone)).collect())
    }
}

/// Someone who is followed from look to look.
#[derive(Clone, Debug)]
pub struct Track { pub number: u32, pub area: [f32; 4], missed: u32, moved: Instant, checked: Instant }
/// Everyone in view. A person has to move to be noticed, and may then stand still for a while.
#[derive(Default)]
pub struct Crowd { tracks: Vec<Track>, count: u32 }
const STILL: Duration = Duration::from_secs(60);       // nobody keeps this still: it was a coat after all
impl Crowd {
    /// Take in what one look found, the clearest first. Says whether a person moved.
    /// Only a careful look adds someone; the quick ones in between follow them. Without a careful look
    /// that agrees for as long as `trust`, they are let go.
    pub fn update(&mut self, found: &[Person], careful: bool, changed: &Changed, movement: bool, now: Instant, trust: Duration) -> bool {
        let (mut taken, mut moving) = (vec![false; self.tracks.len()], false);
        let mut used: Vec<[f32; 4]> = vec![];
        for p in found {
            // The model marks the same person several times.
            if used.iter().any(|u| shared(u, &p.area) > 0.45) { continue }
            let (touched, agreed) = (changed.touches(p), careful && p.score >= SURE);
            let near = (0..taken.len()).filter(|i| !taken[*i] && close(&self.tracks[*i].area, &p.area))
                .max_by(|a, b| shared(&self.tracks[*a].area, &p.area).total_cmp(&shared(&self.tracks[*b].area, &p.area)));
            let i = match near {
                Some(i) => {
                    let t = &mut self.tracks[i];
                    if agreed { t.checked = now }
                    (t.area, t.missed, taken[i]) = (p.area, 0, true);
                    i
                }
                None if movement && touched && agreed => {
                    self.count += 1;
                    self.tracks.push(Track { number: self.count, area: p.area, missed: 0, moved: now, checked: now });
                    taken.push(true);
                    taken.len() - 1
                }
                None => continue,
            };
            used.push(p.area);
            if touched { self.tracks[i].moved = now; moving |= self.tracks[i].checked == now || !careful }
        }
        for (t, seen) in self.tracks.iter_mut().zip(taken) { if !seen { t.missed += 1 } }
        self.tracks.retain(|t| t.missed < 4 && now.duration_since(t.moved) < STILL && now.duration_since(t.checked) < trust);
        moving
    }
    pub fn areas(&self) -> Vec<[f32; 4]> { self.tracks.iter().map(|t| t.area).collect() }
    pub fn people(&self) -> Vec<Track> { self.tracks.clone() }
}
/// How much two areas have in common, from 0 to 1.
fn shared(a: &[f32; 4], b: &[f32; 4]) -> f32 {
    let size = |a: &[f32; 4]| (a[2] - a[0]).max(0.) * (a[3] - a[1]).max(0.);
    let both = size(&[a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])]);
    both / (size(a) + size(b) - both).max(1.)
}
/// Could this be the same person a moment later?
fn close(a: &[f32; 4], b: &[f32; 4]) -> bool {
    let (w, h) = (((a[2] - a[0]) + (b[2] - b[0])) / 2., ((a[3] - a[1]) + (b[3] - b[1])) / 2.);
    let (x, y) = ((a[0] + a[2] - b[0] - b[2]).abs() / 2., (a[1] + a[3] - b[1] - b[3]).abs() / 2.);
    let taller = (a[3] - a[1]).max(1.) / (b[3] - b[1]).max(1.);
    x < w && y < h * 0.6 && (0.4..2.5).contains(&taller)
}

/// What to look at: the picture, what changed in it, and whether that counts as movement.
pub struct Look { pub picture: Picture, pub changed: Changed, pub fresh: Changed, pub movement: bool }
/// What one look gave.
pub struct Sight { pub moving: bool, pub people: Vec<Track>, pub objects: Vec<(&'static str,Person)>, pub picture:Picture,
    pub inference_ms: Option<f64>,
    pub(crate) parked: Option<([f32;4],Vec<crate::parking::Vehicle>)> }
/// Looks on its own thread, so that a slow phone does not fall behind the video. One picture at a time.
pub struct Lookout { ask: SyncSender<(Look,Option<[f32;4]>,bool)>, answers: Receiver<Result<Sight, String>> }
impl Lookout {
    pub fn new() -> Lookout {
        let (ask, jobs) = std::sync::mpsc::sync_channel::<(Look,Option<[f32;4]>,bool)>(0);
        let (tell, answers) = std::sync::mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let mut eyes = match Eyes::new() { Ok(e) => e, Err(e) => { let _ = tell.send(Err(e)); return } };
            for (look,zone,manual) in jobs {
                let answer = (|| {
                    let began=Instant::now();
                    let inferred=(zone.is_some() && !manual) || look.movement || !eyes.crowd.tracks.is_empty();
                    let parked = match zone {
                        Some(z) if manual => Some((z,vec![])),
                        Some(z) => Some((z,eyes.quick.parked(&look.picture,z)?)),
                        None => None,
                    };
                    let moving = if look.movement || !eyes.crowd.tracks.is_empty() {
                        eyes.follow(&look, Instant::now())?
                    } else { false };
                    Ok(Sight { moving, parked, people: eyes.crowd.people(), objects:std::mem::take(&mut eyes.objects),picture:look.picture,
                        inference_ms:inferred.then(||began.elapsed().as_secs_f64()*1000.) })
                })();
                if tell.send(answer).is_err() { return }
            }
        });
        Lookout { ask, answers }
    }
    /// Skipped while the last picture is still being looked at.
    pub fn look(&self, look: Look, zone:Option<[f32;4]>, manual:bool) -> bool { self.ask.try_send((look,zone,manual)).is_ok() }
    /// What was seen since the last call.
    pub fn seen(&self) -> Result<Option<Sight>, String> {
        let mut last: Option<Sight> = None;
        while let Ok(answer) = self.answers.try_recv() {
            let mut answer = answer?;
            answer.moving |= last.is_some_and(|l| l.moving);
            last = Some(answer);
        }
        Ok(last)
    }
}
/// The quick model looks every time, the careful one when there is something to check.
pub struct Eyes { objects: Vec<(&'static str,Person)>, quick: Finder, careful: Finder, pub crowd: Crowd, checked: Option<Instant>, slow: Duration }
impl Eyes {
    pub fn new() -> Result<Eyes, String> {
        Ok(Eyes { objects:vec![], quick: Finder::quick()?, careful: Finder::careful()?, crowd: Crowd::default(), checked: None, slow: Duration::ZERO })
    }
    /// Says whether a person moved.
    pub fn follow(&mut self, look: &Look, now: Instant) -> Result<bool, String> {
        let known = self.crowd.areas();
        let square = look.changed.square(look.picture.width, look.picture.height, &known);
        // Something that keeps fooling the quick model, or someone who stays, is not checked every time.
        let rest = Duration::from_millis(if known.is_empty() { 500 } else { 1000 });
        let due = self.checked.is_none_or(|t| now.duration_since(t) >= rest);
        self.objects.clear();
        let mut found = self.quick.classify(&look.picture, square, &mut self.objects)?;
        self.objects.retain(|(_,p)| look.movement && look.changed.touches(p) && look.fresh.part(&p.area)>=KNOWN);
        let careful = due && (!known.is_empty() || (look.movement && found.iter().any(|p| look.changed.touches(p) && look.fresh.part(&p.area) >= NEW)));
        if careful {
            let start = Instant::now();
            found = self.careful.people(&look.picture, square)?;
            (self.checked, self.slow) = (Some(now), start.elapsed());
        }
        found.retain(|p| look.fresh.part(&p.area) >= if known.iter().any(|k| close(k, &p.area)) { KNOWN } else { NEW });
        // A slow phone gets more time between two checks.
        let trust = Duration::from_millis(2500).max(self.slow * 4);
        Ok(self.crowd.update(&found, careful, &look.changed, look.movement, now, trust))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn weak_cells_do_not_hide_later_detections() {
        // The first cell of each grid is background. Put a different subject near
        // the end of each grid and check both its label and its position.
        let mut out = NdTensor::<f32, 3>::zeros([1, 52 * 52 + 26 * 26 + 13 * 13, 85]);
        for (row, class) in [(51 * 52 + 49, 0), (52 * 52 + 25 * 26 + 21, 2), (52 * 52 + 26 * 26 + 12 * 13 + 12, 16)] {
            out[[0, row, 0]] = 0.5;
            out[[0, row, 1]] = 0.5;
            out[[0, row, 4]] = 0.9;
            out[[0, row, 5 + class]] = 0.9;
        }
        let mut objects = vec![];
        let people = Finder::detections(&out, (0, 0, SIDE), &mut objects).unwrap();
        assert_eq!(people.len(), 1);
        assert_eq!(people[0].area, [392., 408., 400., 416.]);
        assert_eq!(objects.len(), 2);
        assert_eq!((objects[0].0, objects[0].1.area), ("Car", [336., 400., 352., 416.]));
        assert_eq!((objects[1].0, objects[1].1.area), ("Animal", [384., 384., 416., 416.]));
        let mut parked=vec![];
        let row=52 * 52 + 25 * 26 + 21;
        out[[0,row,7]]=0.;
        out[[0,row,8]]=0.93;
        Finder::detections(&out,(0,0,SIDE),&mut parked).unwrap();
        assert_eq!(parked[0].0,"Motorcycle");
    }
    fn changed(from: (usize, usize), to: (usize, usize)) -> Changed {
        Changed { blocks: (0..160 * 90).map(|i| (from.0..to.0).contains(&(i % 160)) && (from.1..to.1).contains(&(i / 160))).collect(), columns: 160 }
    }
    #[test]
    fn looks_around_the_movement() {
        assert_eq!(changed((0, 0), (0, 0)).square(1280, 720, &[]), (0, 0, 1280));
        assert_eq!(changed((0, 0), (4, 8)).square(1280, 720, &[]), (0, 0, 416));
        assert_eq!(changed((150, 80), (160, 90)).square(1280, 720, &[]), (864, 304, 416));
        assert_eq!(changed((0, 0), (160, 90)).square(1280, 720, &[]), (0, 0, 1280));
        let c = changed((10, 10), (14, 20));
        let at = |l: f32, t: f32| c.touches(&Person { score: 1., area: [l, t, l + 60., t + 100.] });
        assert!(at(70., 70.) && !at(600., 300.) && !at(-200., -200.));
        assert!(!Changed::default().touches(&Person { score: 1., area: [0., 0., 50., 50.] }));
    }
    #[test]
    fn follows_people() {
        let (mut crowd, start) = (Crowd::default(), Instant::now());
        let who = |score: f32, l: f32| Person { score, area: [l, 80., l + 60., 240.] };
        let around = |l: usize| changed((l / 8, 10), (l / 8 + 8, 30));
        let still = changed((0, 0), (0, 0));
        let look = |crowd: &mut Crowd, found: &[Person], careful, changed: &Changed, movement, ms: u64|
            crowd.update(found, careful, changed, movement, start + Duration::from_millis(ms), Duration::from_millis(2500));
        assert!(!look(&mut crowd, &[who(0.9, 80.)], true, &still, false, 0) && crowd.people().is_empty(), "a poster");
        assert!(!look(&mut crowd, &[who(0.8, 80.)], false, &around(80), true, 300) && crowd.people().is_empty(), "a covered bike, for the quick model only");
        assert!(!look(&mut crowd, &[who(0.45, 80.)], true, &around(80), true, 600) && crowd.people().is_empty(), "the careful model doubts it");
        // Marked twice by the model, and someone else further away.
        assert!(look(&mut crowd, &[who(0.9, 120.), who(0.8, 124.), who(0.7, 600.)], true, &changed((0, 0), (160, 90)), true, 900));
        assert_eq!(crowd.people().iter().map(|t| (t.number, t.area[0])).collect::<Vec<_>>(), [(1, 120.), (2, 600.)]);
        // The next look covers everyone known.
        let (x, _, side) = still.square(1280, 720, &crowd.areas());
        assert!(x <= 120 && x + side >= 660);
        // In between the quick model is enough, also when they stand still. The other one leaves.
        assert!(look(&mut crowd, &[who(0.3, 130.)], false, &around(130), true, 1200));
        for n in 0..3 { look(&mut crowd, &[who(0.26, 130.)], false, &still, false, 1500 + n * 300); }
        assert_eq!(crowd.people().iter().map(|t| t.number).collect::<Vec<_>>(), [1]);
        // Someone leaves, and the quick model goes on seeing them in the bike they stood at.
        for n in 0..5 { look(&mut crowd, &[who(0.8, 130.)], false, &around(130), true, 2400 + n * 250); }
        assert!(crowd.people().is_empty(), "nobody without a careful look that agrees");
        // Nobody keeps still for a minute.
        assert!(look(&mut crowd, &[who(0.9, 130.)], true, &around(130), true, 10_000));
        for n in 1..60 { look(&mut crowd, &[who(0.9, 130.)], true, &still, false, 10_000 + n * 1000); }
        assert_eq!(crowd.people().len(), 1);
        look(&mut crowd, &[who(0.9, 130.)], true, &still, false, 70_000);
        assert!(crowd.people().is_empty());
    }
    #[test]
    fn learns_the_usual_scene() {
        // 40 by 20 blocks: a bright cover that flutters in the wind, on a dark yard.
        let bike = [80., 40., 240., 120.];
        let view = |n: usize, person: Option<usize>| (0..800).map(|i| {
            let (x, y) = (i % 40, i / 40);
            if person.is_some_and(|p| (p..p + 6).contains(&x) && (3..17).contains(&y)) { 60 + ((x * 5 + y * 11) % 4 * 20) as u8 }
            else if (10..30).contains(&x) && (5..15).contains(&y) { 150 + ((x * 3 + y * 5) % 7 * 10) as u8 + if (x * 7 + y * 3 + n) % 23 == 0 { 35 } else { 0 } } else { 30u8 }
        }).collect::<Vec<u8>>();
        let mut scene = Scene::default();
        assert_eq!(scene.new_in(&view(0, None), 40, false, &[]).part(&bike), 0.);
        for n in 1..400 { assert!(scene.new_in(&view(n, None), 40, false, &[]).part(&bike) < KNOWN, "{n}"); }
        // A shadow falls on it, and then a light.
        for light in [0.5, 0.7, 1.15] {
            let view: Vec<u8> = view(1, None).iter().map(|v| (*v as f32 * light) as u8).collect();
            assert!(scene.new_in(&view, 40, false, &[]).part(&bike) < KNOWN, "{light}");
        }
        // Someone walks up to it and stays, for two minutes.
        let area = [160., 24., 208., 136.];
        for n in 400..800 { assert!(scene.new_in(&view(n, Some(20)), 40, false, &[area]).part(&area) > 0.5, "{n}"); }
        // Gone again: the bike is still the usual one. Then the light is switched, and the camera turns.
        assert!(scene.new_in(&view(800, None), 40, false, &[]).part(&bike) < NEW);
        assert_eq!(scene.new_in(&[200; 800], 40, false, &[]).part(&bike), 0.);
        assert_eq!(scene.new_in(&view(801, None), 40, true, &[]).part(&bike), 0.);
        // Something new that nobody claims belongs here after a while.
        for n in 0..700 { scene.new_in(&view(n, Some(2)), 40, false, &[]); }
        assert_eq!(scene.new_in(&view(0, Some(2)), 40, false, &[]).part(&[16., 24., 64., 136.]), 0.);
    }
    #[test]
    fn half_precision() {
        assert_eq!([0x3C00, 0xC000, 0x3555, 0x0001, 0x8000].map(half), [1., -2., 0.333_251_95, 2f32.powi(-24), 0.]);
        assert_eq!(unpack(CAREFUL).unwrap().len(), 20_219_662);
        assert!(unpack(&CAREFUL[..1000]).is_none() && unpack(&[]).is_none());
    }
    #[test]
    fn an_empty_room_has_nobody() {
        let mut eyes = Eyes::new().unwrap();
        for colour in [Colour::Pairs, Colour::Planes, Colour::None] {
            let p = Picture { data: vec![120; 1280 * 720 * 3 / 2], width: 1280, height: 720, stride: 1280, rows: 720, colour };
            assert!(eyes.quick.people(&p, (0, 0, 1280)).unwrap().is_empty() && eyes.careful.people(&p, (0, 0, 1280)).unwrap().is_empty());
            assert!(!eyes.follow(&Look { picture: p, changed: changed((3, 3), (9, 9)), fresh: changed((3, 3), (9, 9)), movement: true }, Instant::now()).unwrap() && eyes.crowd.areas().is_empty());
        }
    }
    /// Colours come out in the order the model learned: blue, green, red. Both layouts say the same.
    #[test]
    fn colours() {
        let (y, u, v) = (vec![81u8; 64], 90u8, 240u8);
        let picture = |data: Vec<u8>, colour| Picture { data, width: 8, height: 8, stride: 8, rows: 8, colour };
        let pairs = picture([y.clone(), [u, v].repeat(16)].concat(), Colour::Pairs).at(5, 5);
        let planes = picture([y, vec![u; 16], vec![v; 16]].concat(), Colour::Planes).at(5, 5);
        assert_eq!(pairs, planes);
        assert!(pairs[2] > 245. && pairs[1] < 10. && pairs[0] < 10., "{pairs:?}");
    }
}
