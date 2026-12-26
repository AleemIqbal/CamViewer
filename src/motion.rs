//! Save a short video on this device when something moves in the picture.
use crate::live::{clip_name, Frame, Live};
use crate::mp4::{Params, Writer, PART};
use crate::decode::Want;
use crate::person::{Changed, Look, Lookout};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SAMPLE: Duration = Duration::from_millis(300);  // between comparisons
const AFTER: Duration = Duration::from_secs(8);       // kept after the movement ends
const LONGEST: Duration = Duration::from_secs(60);    // then a new clip starts
const LIMIT: u64 = 5_000_000_000;                     // bytes of motion clips; the oldest go first
const SPARE: u64 = 1_000_000_000;                     // always leave this much disk space free

#[derive(Default, Clone)]
pub struct Status {
    pub on: bool, pub people: bool,             // save clips, and only of people
    pub siren: bool, pub highlight: bool,       // what to do when a person shows
     pub saving: bool, pub saved: u32, pub error: String, pub suffix: String }

/// A person in view: a number that stays the same, and where, as shares of the picture (left, top, right, bottom).
pub type Shown = (u32, [f32; 4]);
#[derive(Default)]
struct View { people: Vec<Shown>, last: Option<Instant>, blind: Option<Instant> }

pub struct Motion { pub status: Mutex<Status>, quiet: Mutex<Instant>, view: Mutex<View>, folder: PathBuf }

/// Small grey pictures, one after another.
#[derive(Default)]
pub struct Watcher { last: Vec<u8>, hits: u32, pub changed: Changed }
impl Watcher {
    /// `keen` also takes small movements, when something else looks at them afterwards.
    pub fn moved(&mut self, view: Vec<u8>, columns: usize, quiet: bool, saving: bool, keen: bool) -> bool {
        let before = std::mem::replace(&mut self.last, view);
        self.changed = Changed { blocks: vec![], columns };
        if before.len() != self.last.len() || before.is_empty() || quiet { self.hits = 0; return false }
        let blocks: Vec<bool> = before.iter().zip(&self.last).map(|(a, b)| a.abs_diff(*b) > if keen { 18 } else { 25 }).collect();
        let share = blocks.iter().filter(|c| **c).count() as f64 / before.len() as f64;
        self.changed = Changed { blocks, columns };
        // A change of the whole picture is a light or the camera turning, not a visitor.
        self.hits = if share > if keen { 0.001 } else { 0.006 } && share < 0.6 { self.hits + 1 } else { 0 };
        self.hits >= 2 || (saving && self.hits > 0)
    }
}
/// Average each 8 by 8 block of the brightness plane.
pub fn shrink(luma: &[u8], width: usize, height: usize, stride: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(width / 8 * (height / 8));
    for y in 0..height / 8 {
        for x in 0..width / 8 {
            let mut sum = 0u32;
            for row in 0..8 {
                let at = (y * 8 + row) * stride + x * 8;
                let Some(line) = luma.get(at..at + 8) else { return vec![] };
                sum += line.iter().map(|&v| v as u32).sum::<u32>();
            }
            out.push((sum / 64) as u8);
        }
    }
    out
}
/// The decoder wants start codes instead of lengths, and the parameters before each full picture.
pub fn annexb(params: &Params, frame: &Frame) -> Vec<u8> {
    let mut out = Vec::with_capacity(frame.data.len() + 64);
    if frame.key { for p in params.sets() { out.extend([0, 0, 0, 1]); out.extend(p) } }
    let mut rest = &frame.data[..];
    while rest.len() > 4 {
        let n = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
        let Some(nal) = rest.get(4..4 + n) else { break };
        out.extend([0, 0, 0, 1]);
        out.extend(nal);
        rest = &rest[4 + n..];
    }
    out
}

struct Clip { writer: Writer, began: Instant, moved: Instant }

impl Motion {
    pub fn new(folder: PathBuf, live: Arc<Live>) -> Arc<Motion> {
        // A clip cut off when CamViewer was closed cannot be played.
        for e in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if (name.starts_with("motion_") || name.starts_with("rec_")) && name.ends_with(PART) { let _ = std::fs::remove_file(e.path()); }
        }
        let me = Arc::new(Motion { status: Default::default(), quiet: Mutex::new(Instant::now()), view: Default::default(), folder });
        let watcher = me.clone();
        std::thread::spawn(move || loop {
            if !watcher.wanted() { std::thread::sleep(Duration::from_millis(500)); continue }
            if let Some((params, epoch)) = live.open(Duration::from_secs(1)) {
                let result = watcher.watch(&live, params, epoch);
                watcher.view.lock().unwrap().people.clear();
                if let Err(e) = result {
                    watcher.status.lock().unwrap().error = format!("Motion detection: {e}");
                    std::thread::sleep(Duration::from_secs(5));
                }
            }
        });
        me
    }
    fn wanted(&self) -> bool { let s = self.status.lock().unwrap(); s.on || s.siren || s.highlight }
    /// The people in view right now.
    pub fn people(&self) -> Vec<Shown> {
        let v = self.view.lock().unwrap();
        if v.last.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) { v.people.clone() } else { vec![] }
    }
    /// Was a person in view this recently?
    pub fn someone(&self, within: Duration) -> bool { self.view.lock().unwrap().last.is_some_and(|t| t.elapsed() < within) }
    /// Another camera is coming into view: whoever was seen is not there, nor is what is still being looked at.
    pub fn forget(&self) { *self.view.lock().unwrap() = View { blind: Some(Instant::now() + Duration::from_secs(2)), ..Default::default() } }
    /// The camera itself is about to move.
    pub fn ignore(&self, seconds: u64) { *self.quiet.lock().unwrap() = Instant::now() + Duration::from_secs(seconds) }

    fn watch(&self, live: &Live, params: Arc<Params>, epoch: u64) -> Result<(), String> {
        let mut decoder = crate::decode::Decoder::new(params.width, params.height, params.is_h265())?;
        // The keen one also notices small movements, for the lookout to judge.
        let (mut watcher, mut keen, mut clip, mut seq): (Watcher, Watcher, Option<Clip>, _) = Default::default();
        let mut followed = false;
        let mut sampled = Instant::now();
        let mut lookout: Option<Lookout> = None;
        while self.wanted() {
            let s = self.status.lock().unwrap().clone();
            let (on, people, stay) = (s.on, s.people, s.siren || s.highlight);
            let look = (on && people) || stay;
            if look != lookout.is_some() { lookout = look.then(Lookout::new); followed = false; self.view.lock().unwrap().people.clear() }
            if !on { self.finish(&mut clip)? }
            let Some(frames) = live.next(seq, epoch, Duration::from_secs(3)) else { break };
            if frames.is_empty() { break }            // the stream stalled
            for frame in frames {
                let skipped = seq.is_some_and(|s| frame.seq != s + 1);
                seq = Some(frame.seq);
                if skipped { self.finish(&mut clip)? }
                if let Some(c) = &mut clip { c.writer.add(&frame.data, frame.duration, frame.key).map_err(|e| e.to_string())? }
                let want = if sampled.elapsed() < SAMPLE { Want::Nothing } else if look { Want::Whole } else { Want::Small };
                let mut seen = false;
                if let Some(view) = decoder.decode(&annexb(&params, &frame), frame.time, want)? {
                    sampled = Instant::now();
                    let quiet = Instant::now() < *self.quiet.lock().unwrap();
                    if let (Some(l), Some(picture)) = (&lookout, view.whole) {
                        let movement = keen.moved(view.small.clone(), view.columns, quiet, clip.is_some(), true);
                        if movement || (stay && followed) { l.look(Look { picture, changed: keen.changed.clone(), movement }) }
                    }
                    seen = watcher.moved(view.small, view.columns, quiet, clip.is_some(), false);
                }
                // Only a person counts then, not the movement itself.
                if people { seen = false }
                if let Some(sight) = lookout.as_ref().map(Lookout::seen).transpose()?.flatten() {
                    seen |= people && sight.moving;
                    followed = !sight.people.is_empty();
                    let (w, h) = (params.width as f32, params.height as f32);
                    let mut v = self.view.lock().unwrap();
                    if v.blind.is_none_or(|t| Instant::now() > t) {
                        if followed { v.last = Some(Instant::now()) }
                        v.people = sight.people.iter().map(|t| (t.number, [t.area[0] / w, t.area[1] / h, t.area[2] / w, t.area[3] / h].map(|v| v.clamp(0., 1.)))).collect();
                    }
                }
                if seen && on {
                    match &mut clip { Some(c) => c.moved = Instant::now(), None => clip = self.begin(live, &params, frame.seq)? }
                }
                if clip.as_ref().is_some_and(|c| c.moved.elapsed() > AFTER || c.began.elapsed() > LONGEST) { self.finish(&mut clip)? }
            }
        }
        self.finish(&mut clip)
    }
    /// Start a clip a little before the movement, at a picture that stands alone.
    fn begin(&self, live: &Live, params: &Params, until: u64) -> Result<Option<Clip>, String> {
        std::fs::create_dir_all(&self.folder).map_err(|e| e.to_string())?;
        if crate::decode::free_space(&self.folder) < SPARE {
            self.status.lock().unwrap().error = "Motion clips paused: this device's storage is almost full.".into();
            return Ok(None);
        }
        let before: Vec<Arc<Frame>> = live.state().recent.iter().filter(|f| f.seq <= until).cloned().collect();
        if before.last().map(|f| f.seq) != Some(until) { return Ok(None) }
        let mut status = self.status.lock().unwrap();
        let mut writer = Writer::new(&self.folder, &clip_name("motion", &status.suffix), params.clone()).map_err(|e| e.to_string())?;
        for f in before { writer.add(&f.data, f.duration, f.key).map_err(|e| e.to_string())? }
        status.saving = true;
        status.error.clear();
        Ok(Some(Clip { writer, began: Instant::now(), moved: Instant::now() }))
    }
    fn finish(&self, clip: &mut Option<Clip>) -> Result<(), String> {
        let Some(c) = clip.take() else { return Ok(()) };
        let done = c.writer.finish();
        let mut status = self.status.lock().unwrap();
        status.saving = false;
        done.map_err(|e| e.to_string())?;
        status.saved += 1;
        drop(status);
        prune(&self.folder, LIMIT);
        Ok(())
    }
}
fn prune(folder: &Path, limit: u64) {
    let mut clips: Vec<(String, u64)> = std::fs::read_dir(folder).into_iter().flatten().flatten().filter_map(|e| {
        let name = e.file_name().into_string().ok()?;
        let info = std::fs::symlink_metadata(e.path()).ok()?;
        (crate::app::clip_name(&name) && name.starts_with("motion_") && info.is_file()).then_some((name, info.len()))
    }).collect();
    clips.sort();
    let mut total: u64 = clips.iter().map(|c| c.1).sum();
    clips.pop();
    for (name, size) in clips {
        if total <= limit { break }
        if std::fs::remove_file(folder.join(name)).is_ok() { total -= size }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_local_movement_counts() {
        let (mut w, still) = (Watcher::default(), vec![50u8; 1000]);
        let visitor = |n: usize| { let mut v = vec![50u8; 1000]; v[n..n + 50].fill(200); v };
        assert!(!w.moved(still.clone(), 40, false, false, false));
        assert!(!w.moved(visitor(0), 40, false, false, false));
        assert!(w.moved(visitor(100), 40, false, false, false));
        assert!(!w.moved(vec![250; 1000], 40, false, false, false), "a light is not a visitor");
        assert!(!w.moved(visitor(0), 40, true, false, false));
        assert!(!w.moved(vec![1; 10], 40, false, true, false));
    }
    /// Real films, one with a person and one without: CAMVIEWER_FILMS="<with>;<without>".
    #[test]
    #[ignore]
    fn saves_only_people() {
        let films = std::env::var("CAMVIEWER_FILMS").unwrap();
        let run = |film: &str, people: bool| {
            let dir = std::env::temp_dir().join(format!("camviewer-{}", crate::util::hex(&crate::util::random::<6>())));
            let live = Live::new();
            let motion = Motion::new(dir.clone(), live.clone());
            (motion.status.lock().unwrap().on, motion.status.lock().unwrap().people) = (true, people);
            motion.status.lock().unwrap().highlight = people;
            let (over, m) = (std::sync::atomic::AtomicBool::new(false), &motion);
            let shown = std::thread::scope(|s| {
                let look = s.spawn(|| { let mut all = vec![]; while !over.load(std::sync::atomic::Ordering::Relaxed) { all.push(m.people()); std::thread::sleep(Duration::from_millis(200)) } all });
                crate::live::play_film(&live, &std::fs::read(film).unwrap());
                over.store(true, std::sync::atomic::Ordering::Relaxed);
                look.join().unwrap()
            });
            println!("{} of {} moments show someone, {} different, {} changes", shown.iter().filter(|p| !p.is_empty()).count(), shown.len(),
                shown.iter().flatten().map(|p| p.0).max().unwrap_or(0), shown.windows(2).filter(|w| w[0].is_empty() != w[1].is_empty()).count());
            assert!(shown.iter().flatten().all(|(_, a)| a[0] < a[2] && a[1] < a[3] && a.iter().all(|v| (0. ..=1.).contains(v))));
            assert_eq!(shown.iter().any(|p| !p.is_empty()), people && film == films.split_once(';').unwrap().0);
            std::thread::sleep(Duration::from_secs(4));
            let s = motion.status.lock().unwrap().clone();
            motion.status.lock().unwrap().on = false;
            let _ = std::fs::remove_dir_all(dir);
            assert_eq!(s.error, "");
            s.saved
        };
        let (with, without) = films.split_once(';').unwrap();
        let saved: Vec<u32> = std::thread::scope(|s| [(with, true), (without, true), (without, false)].map(|(f, p)| s.spawn(move || run(f, p))).map(|t| t.join().unwrap()).into());
        println!("person {}, nobody {}, nobody but any movement {}", saved[0], saved[1], saved[2]);
        assert!(saved[0] > 0 && saved[1] == 0 && saved[2] > 0);
    }
    #[test]
    fn shrinks_and_survives_short_buffers() {
        let luma: Vec<u8> = (0..16 * 24).map(|i| if i % 24 < 8 { 10 } else { 90 }).collect();
        assert_eq!(shrink(&luma, 16, 16, 24), vec![10, 90, 10, 90]);
        assert!(shrink(&luma[..100], 16, 16, 24).is_empty());
    }
    #[test]
    fn oldest_motion_clips_go_first() {
        let dir = std::env::temp_dir().join(format!("camviewer-{}", crate::util::hex(&crate::util::random::<6>())));
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["motion_2026-01-01_00-00-00_000000.mp4", "motion_2026-01-02_00-00-00_000000.mp4", "motion_2026-01-03_00-00-00_000000.mp4", "rec_2025-01-01_00-00-00.mp4", "motion_notes.txt"] {
            std::fs::write(dir.join(n), [0; 100]).unwrap();
        }
        prune(&dir, 150);
        let mut left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["motion_2026-01-03_00-00-00_000000.mp4", "motion_notes.txt", "rec_2025-01-01_00-00-00.mp4"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
