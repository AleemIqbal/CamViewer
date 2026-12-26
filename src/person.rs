//! Tell people from everything else that moves. The model runs on this device: no picture leaves it.
//! It is YOLOX (Megvii, Apache License 2.0), see assets/people.txt.
use rten::{Model, RunOptions, ThreadPool};
use rten_tensor::prelude::*;
use rten_tensor::NdTensor;
use std::sync::mpsc::{Receiver, SyncSender};
use std::sync::Arc;
use std::time::{Duration, Instant};

static MODEL: &[u8] = include_bytes!("../assets/people.onnx");
const SIDE: usize = 416;               // the model's picture, a square
pub const SURE: f32 = 0.5;             // one look is enough
pub const LIKELY: f32 = 0.35;          // two looks in a row
const FAINT: f32 = 0.25;               // enough for someone already known

/// A whole decoded picture: brightness, then colour at half the size.
pub struct Picture { pub data: Vec<u8>, pub width: usize, pub height: usize, pub stride: usize, pub rows: usize, pub colour: Colour }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Colour { Pairs, Planes, None }
impl Picture {
    fn at(&self, x: usize, y: usize) -> [f32; 3] {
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

pub struct Finder { model: Model, threads: Arc<ThreadPool> }
impl Finder {
    pub fn new() -> Result<Finder, String> { Self::load(MODEL) }
    pub fn load(model: &'static [u8]) -> Result<Finder, String> {
        let model = Model::load_static_slice(model).map_err(|e| format!("people detection could not start ({e})"))?;
        // Leave most of the device to the video.
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get() / 2).clamp(1, 2);
        Ok(Finder { model, threads: Arc::new(ThreadPool::with_num_threads(threads)) })
    }
    /// Everyone in this square of the picture.
    pub fn people(&self, picture: &Picture, square: (usize, usize, usize)) -> Result<Vec<Person>, String> {
        let mut options = RunOptions::default();
        options.thread_pool = Some(self.threads.clone());
        let out = self.model.run_one(picture.square(square).view().into(), Some(options)).map_err(|e| format!("people detection stopped ({e})"))?;
        let out: NdTensor<f32, 3> = out.try_into().map_err(|_| "people detection gave no answer")?;
        let (rows, scale) = (out.view(), square.2 as f32 / SIDE as f32);
        let (mut found, mut row) = (vec![], 0);
        for step in [8usize, 16, 32] {
            for gy in 0..SIDE / step { for gx in 0..SIDE / step {
                let v = |i: usize| rows[[0, row, i]];
                let score = v(4) * v(5);
                // Something that looks more like a dog or a chair is not a person.
                if score >= FAINT && (6..85).all(|i| v(i) <= v(5)) {
                    let s = step as f32 * scale;
                    let (x, y) = (square.0 as f32 + (v(0) + gx as f32) * s, square.1 as f32 + (v(1) + gy as f32) * s);
                    let (w, h) = (v(2).exp() * s / 2., v(3).exp() * s / 2.);
                    found.push(Person { score, area: [x - w, y - h, x + w, y + h] });
                }
                row += 1;
            } }
        }
        found.sort_by(|a, b| b.score.total_cmp(&a.score));
        Ok(found)
    }
}

/// Someone who is followed from look to look. Counts as a person once clear, or likely twice.
#[derive(Clone, Debug)]
pub struct Track { pub number: u32, pub area: [f32; 4], pub sure: bool, missed: u32, moved: Instant }
/// Everyone in view. A person has to move to be noticed, and may then stand still for a while.
#[derive(Default)]
pub struct Crowd { tracks: Vec<Track>, count: u32 }
const STILL: Duration = Duration::from_secs(60);       // nobody keeps this still: it was a coat after all
impl Crowd {
    /// Take in what one look found, the clearest first. Says whether a person moved.
    pub fn update(&mut self, found: &[Person], changed: &Changed, movement: bool, now: Instant) -> bool {
        let (mut taken, mut moving) = (vec![false; self.tracks.len()], false);
        let mut used: Vec<[f32; 4]> = vec![];
        for p in found {
            // The model marks the same person several times.
            if used.iter().any(|u| shared(u, &p.area) > 0.45) { continue }
            let touched = changed.touches(p);
            let near = (0..taken.len()).filter(|i| !taken[*i] && close(&self.tracks[*i].area, &p.area))
                .max_by(|a, b| shared(&self.tracks[*a].area, &p.area).total_cmp(&shared(&self.tracks[*b].area, &p.area)));
            let i = match near {
                Some(i) => {
                    let t = &mut self.tracks[i];
                    t.sure |= p.score >= LIKELY;
                    (t.area, t.missed, taken[i]) = (p.area, 0, true);
                    i
                }
                None if movement && touched && p.score >= LIKELY => {
                    self.count += 1;
                    self.tracks.push(Track { number: self.count, area: p.area, sure: p.score >= SURE, missed: 0, moved: now });
                    taken.push(true);
                    taken.len() - 1
                }
                None => continue,
            };
            used.push(p.area);
            if touched { self.tracks[i].moved = now; moving |= self.tracks[i].sure }
        }
        for (t, seen) in self.tracks.iter_mut().zip(taken) { if !seen { t.missed += 1 } }
        self.tracks.retain(|t| t.missed < if t.sure { 4 } else { 2 } && now.duration_since(t.moved) < STILL);
        moving
    }
    pub fn areas(&self) -> Vec<[f32; 4]> { self.tracks.iter().map(|t| t.area).collect() }
    /// The people, without the doubtful ones.
    pub fn people(&self) -> Vec<Track> { self.tracks.iter().filter(|t| t.sure).cloned().collect() }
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
pub struct Look { pub picture: Picture, pub changed: Changed, pub movement: bool }
/// What one look gave.
pub struct Sight { pub moving: bool, pub people: Vec<Track> }
/// Looks on its own thread, so that a slow phone does not fall behind the video. One picture at a time.
pub struct Lookout { ask: SyncSender<Look>, answers: Receiver<Result<Sight, String>> }
impl Lookout {
    pub fn new() -> Lookout {
        let (ask, jobs) = std::sync::mpsc::sync_channel::<Look>(0);
        let (tell, answers) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let finder = match Finder::new() { Ok(f) => f, Err(e) => { let _ = tell.send(Err(e)); return } };
            let mut crowd = Crowd::default();
            for look in jobs {
                let answer = finder.follow(&mut crowd, &look, Instant::now()).map(|moving| Sight { moving, people: crowd.people() });
                if tell.send(answer).is_err() { return }
            }
        });
        Lookout { ask, answers }
    }
    /// Skipped while the last picture is still being looked at.
    pub fn look(&self, look: Look) { let _ = self.ask.try_send(look); }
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
impl Finder {
    pub fn follow(&self, crowd: &mut Crowd, look: &Look, now: Instant) -> Result<bool, String> {
        let found = self.people(&look.picture, look.changed.square(look.picture.width, look.picture.height, &crowd.areas()))?;
        Ok(crowd.update(&found, &look.changed, look.movement, now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
        let at = |s: u64| start + Duration::from_secs(s);
        assert!(!crowd.update(&[who(0.9, 80.)], &still, false, at(0)) && crowd.people().is_empty(), "a poster");
        assert!(!crowd.update(&[who(0.4, 80.)], &around(80), true, at(0)) && crowd.people().is_empty(), "doubtful once");
        assert!(crowd.update(&[who(0.4, 110.)], &around(110), true, at(1)), "likely twice");
        // Marked twice by the model, and someone else further away.
        assert!(crowd.update(&[who(0.9, 120.), who(0.8, 124.), who(0.7, 600.)], &changed((0, 0), (160, 90)), true, at(2)));
        let people = crowd.people();
        assert_eq!(people.iter().map(|t| (t.number, t.area[0])).collect::<Vec<_>>(), [(1, 120.), (2, 600.)]);
        // The look covers everyone known.
        let (x, _, side) = still.square(1280, 720, &crowd.areas());
        assert!(x <= 120 && x + side >= 660);
        // Standing still, faintly seen, is still there. Missed for a moment too.
        assert!(!crowd.update(&[who(0.26, 122.)], &still, false, at(3)));
        assert_eq!(crowd.people().len(), 2);
        for _ in 0..3 { crowd.update(&[who(0.9, 122.)], &still, false, at(4)); }
        assert_eq!(crowd.people().len(), 1, "the other one left");
        crowd.update(&[who(0.9, 122.)], &still, false, at(63));
        assert!(crowd.people().is_empty(), "nobody keeps still for a minute");
    }
    #[test]
    fn an_empty_room_has_nobody() {
        let finder = Finder::new().unwrap();
        for colour in [Colour::Pairs, Colour::Planes, Colour::None] {
            let p = Picture { data: vec![120; 1280 * 720 * 3 / 2], width: 1280, height: 720, stride: 1280, rows: 720, colour };
            assert!(finder.people(&p, (0, 0, 1280)).unwrap().is_empty());
            let mut crowd = Crowd::default();
            assert!(!finder.follow(&mut crowd, &Look { picture: p, changed: changed((3, 3), (9, 9)), movement: true }, Instant::now()).unwrap() && crowd.areas().is_empty());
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
