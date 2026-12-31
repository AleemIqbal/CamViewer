//! Save a short video on this device when something moves in the picture.
use crate::analytics::{self,Options,Preview,Tags,Rules};
use std::sync::atomic::{AtomicBool,Ordering};
use crate::live::{clip_name, Frame, Live};
use crate::mp4::{Params, Writer, PART};
use crate::decode::Want;
use crate::storage::Storage;
use crate::person::{Changed, Look, Lookout, Scene};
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
    pub inspect:bool,
    pub options:Options, pub camera:String,
    pub on: bool, pub people: bool,             // save clips, and only of people
    pub siren: bool, pub highlight: bool,       // what to do when a person shows
     pub saving: bool, pub saved: u32, pub error: String, pub suffix: String }

/// A person in view: a number that stays the same, and where, as shares of the picture (left, top, right, bottom).
pub type Shown = (u32, [f32; 4]);
#[derive(Default)]
struct View {
    people: Vec<Shown>, last: Option<Instant>, blind: Option<Instant>,
    animals: Vec<[f32;4]>, animal_time: Option<Instant>, parking: Option<&'static str>,
    reference: Option<(Instant,[f32;4],Vec<u8>)>,
}

pub struct Motion { ended:AtomicBool, heat:Mutex<Vec<u32>>, pub status: Mutex<Status>, quiet: Mutex<Instant>, view: Mutex<View>, storage: Arc<Storage>,
    pub(crate) image:Mutex<crate::image_health::Inspector> }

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

struct Clip { best:Option<Preview>, tags:Tags, count:usize, writer: Writer, began: Instant, moved: Instant }

impl Motion {
    pub fn new(folder: PathBuf, live: Arc<Live>) -> Arc<Motion> {
        Self::with_storage(Storage::new(folder,None),live)
    }
    pub fn with_storage(storage:Arc<Storage>,live:Arc<Live>)->Arc<Motion>{
        // A clip cut off when CamViewer was closed cannot be played.
        for e in std::fs::read_dir(storage.current()).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.strip_suffix(PART).is_some_and(|stem|crate::app::clip_name(&format!("{stem}.mp4"))) { let _ = std::fs::remove_file(e.path()); }
        }
        Self::worker(storage,live)
    }
    pub fn worker(storage:Arc<Storage>,live:Arc<Live>)->Arc<Motion> {
        let me = Arc::new(Motion { image:Default::default(),ended:AtomicBool::new(false),heat:Mutex::new(vec![0;analytics::COLS*analytics::ROWS]),status: Default::default(), quiet: Mutex::new(Instant::now()), view: Default::default(), storage });
        let watcher = me.clone();
        std::thread::spawn(move || while !watcher.ended.load(Ordering::Relaxed) {
            if !watcher.wanted() { std::thread::sleep(Duration::from_millis(500)); continue }
            if let Some((params, epoch)) = live.open(Duration::from_secs(1)) {
                let result = watcher.watch(&live, params, epoch);
                watcher.image.lock().unwrap().pause();
                live.measures.lock().unwrap().motion_writing=false;
                {
                    let mut v = watcher.view.lock().unwrap();
                    v.people.clear(); v.animals.clear(); v.parking = None; v.reference=None;
                }
                if let Err(e) = result {
                    { let mut status=watcher.status.lock().unwrap();status.saving=false; status.error=format!("Motion detection: {e}"); }
                    std::thread::sleep(Duration::from_secs(5));
                }
            }
        });
        me
    }
    pub fn shutdown(&self) { self.ended.store(true,Ordering::Relaxed) }
    pub fn wait_for_clip(&self) {
        for _ in 0..30 {
            if !self.status.lock().unwrap().saving {break}
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    pub fn heat(&self)->Vec<u32> { self.heat.lock().unwrap().clone() }
    pub fn clear_heat(&self) { self.heat.lock().unwrap().fill(0) }
    fn wanted(&self) -> bool { let s = self.status.lock().unwrap(); !self.ended.load(Ordering::Relaxed) && (s.inspect || s.on || s.siren || s.highlight || s.options.active()) }
    /// The people in view right now.
    pub fn people(&self) -> Vec<Shown> {
        let v = self.view.lock().unwrap();
        if v.last.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) { v.people.clone() } else { vec![] }
    }
    pub fn animals(&self) -> Vec<[f32;4]> {
        let v = self.view.lock().unwrap();
        if v.animal_time.is_some_and(|t|t.elapsed()<Duration::from_millis(1200)) { v.animals.clone() } else { vec![] }
    }
    pub fn parking(&self) -> &'static str {
        if self.image.lock().unwrap().moved(){return "Check parking zone · Camera moved"}
        self.view.lock().unwrap().parking.unwrap_or("Waiting for video")
    }
    pub fn parked_view(&self, zone:[f32;4])->Option<Vec<u8>> {
        let v=self.view.lock().unwrap();
        v.reference.as_ref().filter(|(t,z,_)|t.elapsed()<Duration::from_secs(4) && *z==zone).map(|(_,_,data)|data.clone())
    }
    /// Was a person in view this recently?
    pub fn someone(&self, within: Duration) -> bool { self.view.lock().unwrap().last.is_some_and(|t| t.elapsed() < within) }
    /// Another camera is coming into view: whoever was seen is not there, nor is what is still being looked at.
    pub fn forget(&self) { self.clear_heat(); *self.view.lock().unwrap() = View { blind: Some(Instant::now() + Duration::from_secs(2)), ..Default::default() } }
    /// The camera itself is about to move.
    pub fn ignore(&self, seconds: u64) { *self.quiet.lock().unwrap() = Instant::now() + Duration::from_secs(seconds) }

    fn watch(&self, live: &Live, params: Arc<Params>, epoch: u64) -> Result<(), String> {
        let mut decoder = crate::decode::Decoder::new(params.width, params.height, params.is_h265())?;
        // The keen one also notices small movements, for the lookout to judge.
        let (mut watcher, mut keen, mut clip, mut seq): (Watcher, Watcher, Option<Clip>, _) = Default::default();
        let (mut known, mut scene): (Vec<[f32; 4]>, _) = (vec![], Scene::default());
        let mut rules=Rules::default();
        let mut parking=crate::parking::Watch::default();
        let mut check_at=Instant::now();
        let mut history=crate::parking::History::default();
        let mut settings=Options::default();
        let first_camera=self.status.lock().unwrap().suffix.clone();
        let mut sampled = Instant::now();
        let mut lookout: Option<Lookout> = None;
        let mut only_health=None;
        while self.wanted() {
            let s = self.status.lock().unwrap().clone();
            if s.suffix!=first_camera {break}
            let o=&s.options;
            if (o.parking,o.zone,o.missing)!=(settings.parking,settings.zone,settings.missing) || o.parked_view!=settings.parked_view {
                parking=Default::default();
                history=Default::default();
                let mut v=self.view.lock().unwrap();
                v.parking=None;v.reference=None;
            }
            if *o!=settings {rules=Rules::default();settings=o.clone();}
            let on=s.on || o.monitor || o.rules();
            let stay=s.siren || s.highlight || o.active();
            let look=(s.on && s.people) || stay;
            // Restart at a keyframe when switching between occasional image
            // checks and full-rate motion decoding.
            if only_health.replace(!on && !stay).is_some_and(|old|old!=(!on && !stay)){break}
            if look != lookout.is_some() { lookout = look.then(Lookout::new); known.clear(); scene = Scene::default(); self.view.lock().unwrap().people.clear() }
            if !on { self.finish(&mut clip)? }
            let Some(frames) = live.next(seq, epoch, Duration::from_secs(3)) else { break };
            if frames.is_empty() {
                if clip.is_some() {live.measures.lock().unwrap().gap()}
                break
            }
            for frame in frames {
                let skipped = seq.is_some_and(|s| frame.seq != s + 1);
                seq = Some(frame.seq);
                if !on && !stay {
                    if frame.key && sampled.elapsed()>=Duration::from_millis(900) {
                        sampled=Instant::now();
                        if let Some(view)=decoder.decode(&annexb(&params,&frame),frame.time,Want::Small)?{
                            if sampled>=*self.quiet.lock().unwrap(){self.image.lock().unwrap().inspect(&view.small,view.columns,None,sampled);}
                        }
                    }
                    continue
                }
                if skipped {
                    if clip.is_some(){live.measures.lock().unwrap().gap()}
                    self.finish(&mut clip)?; history=Default::default();
                }
                if parking.armed() { history.push(frame.clone(),o.missing); }
                if let Some(c) = &mut clip {
                    c.writer.frame(&frame).map_err(|e| {live.measures.lock().unwrap().gap();e.to_string()})?;
                    live.measures.lock().unwrap().written(frame.seq);
                }
                let want = if sampled.elapsed() < SAMPLE { Want::Nothing } else { Want::Whole };
                let mut seen = false;
                let mut tags=Tags::new();
                let mut best=None;
                let mut count=0;
                if let Some(view) = decoder.decode(&annexb(&params, &frame), frame.time, want)? {
                    sampled = Instant::now();
                    let quiet = Instant::now() < *self.quiet.lock().unwrap();
                    if !quiet && s.inspect {
                        self.image.lock().unwrap().inspect(&view.small,view.columns,o.parking.then_some(o.zone),sampled);
                    }
                    seen = watcher.moved(view.small.clone(), view.columns, quiet, clip.is_some(), false);
                    // A general motion clip can start before the detector replies. Give
                    // it a sharp moving frame until a recognized subject scores higher.
                    if seen && s.on && !s.people && clip.as_ref().is_none_or(|c| c.best.as_ref().is_none_or(|p|p.score<0.55)) {
                        let n=watcher.changed.blocks.iter().filter(|b|**b).count();
                        let score=(n as f32/view.small.len().max(1) as f32).min(0.3);
                        best=view.whole.as_ref().and_then(|p|Preview::from(p,score));
                    }
                    if let (Some(l), Some(picture)) = (&lookout, view.whole) {
                        let fresh = scene.new_in(&view.small, view.columns, quiet, &known);
                        let movement = keen.moved(view.small.clone(), view.columns, quiet, clip.is_some(), true);
                        if quiet {
                            rules=Rules::default(); known.clear();
                            parking=Default::default(); history=Default::default();
                            let mut v=self.view.lock().unwrap();
                            v.parking=None; v.reference=None; v.animals.clear(); v.people.clear();
                        }
                        if !quiet && o.abandoned && rules.left_behind(o,&fresh,&keen.changed,Instant::now()) {
                            tags.insert("Left object".into());
                            best=Preview::from(&picture,0.6);
                        }
                        let zone=(o.parking && sampled>=check_at).then_some(o.zone);
                        if !quiet && (zone.is_some() || movement || (stay && !known.is_empty())) {
                            if l.look(Look { picture, changed: keen.changed.clone(), fresh, movement },zone,!o.parked_view.is_empty()) && zone.is_some() {
                                check_at=sampled+Duration::from_secs(1);
                            }
                        }
                    }
                }
                // Only a person counts then, not the movement itself.
                seen &= s.on && !s.people;
                if let Some(sight) = lookout.as_ref().map(Lookout::seen).transpose()?.flatten() {
                    if let Some(ms)=sight.inference_ms{live.measures.lock().unwrap().inference(ms);}
                    if Instant::now()<*self.quiet.lock().unwrap() {self.finish(&mut clip)?;continue}
                    count=sight.people.len();
                    if sight.moving && ((s.on && s.people) || o.monitor) {seen=true}
                    let mut score=0f32;
                    for &(kind,p) in &sight.objects {
                        let kind=if kind=="Animal" {"Animal"} else {"Vehicle"};
                        if (kind=="Vehicle" && o.vehicles) || (kind=="Animal" && o.animals) {
                            tags.insert(kind.into());score=score.max(p.score);
                        }
                    }
                    known = sight.people.iter().map(|t| t.area).collect();
                    let (w, h) = (params.width as f32, params.height as f32);
                    let shifted=o.parking && self.image.lock().unwrap().moved();
                    let mut v = self.view.lock().unwrap();
                    if v.blind.is_none_or(|t| Instant::now() > t) {
                        if shifted {
                            parking=Default::default();history=Default::default();
                            v.reference=None;v.parking=Some("Check parking zone · Camera moved");
                        } else if let Some((zone,mut cars))=sight.parked.filter(|(z,_)|o.parking && *z==o.zone) {
                            let sample=crate::parking::pattern(&sight.picture,zone);
                            if !o.parked_view.is_empty() {
                                cars.clear();
                                if crate::parking::similar(&o.parked_view,&sample) {
                                    cars.push(crate::parking::Vehicle {kind:"Parked view",area:zone});
                                }
                            }
                            v.reference=Some((Instant::now(),zone,sample));
                            if let Some(kind)=parking.sample(&cars,Instant::now(),o.missing) {
                                tags.insert(crate::parking::EVENT.into());
                                tags.insert(kind.into());
                                score=score.max(1.9);
                            } else if !parking.armed() {
                                history=Default::default();
                            }
                            v.parking=Some(if !o.parked_view.is_empty() && !parking.armed() {
                                "Waiting for saved view"
                            } else {parking.status()});
                        }
                        if o.labels {
                            let animals:Vec<_>=sight.objects.iter().filter(|(kind,_)|*kind=="Animal").map(|(_,p)|{
                                let [l,t,r,b]=p.area;
                                [l/w,t/h,r/w,b/h].map(|x|x.clamp(0.,1.))
                            }).collect();
                            if !animals.is_empty() { v.animals=animals; v.animal_time=Some(Instant::now()); }
                        }
                        if !known.is_empty() { v.last = Some(Instant::now()) }
                        v.people = sight.people.iter().map(|t| (t.number, [t.area[0] / w, t.area[1] / h, t.area[2] / w, t.area[3] / h].map(|v| v.clamp(0., 1.)))).collect();
                        rules.track(o,&v.people,Instant::now(),&mut tags);
                        for &(_, [l,t,r,b]) in &v.people {
                            score=score.max(0.8+((r-l)*(b-t)).max(0.).sqrt());
                            if o.heat && sight.moving {
                                let mut heat=self.heat.lock().unwrap();
                                let slot=&mut heat[analytics::cell((l+r)*0.5,b)];
                                *slot=slot.saturating_add(1);
                            }
                        }
                    }
                    drop(v);
                    if score>0. && on && (seen || !tags.is_empty() || clip.is_some()) {
                        best=Preview::from(&sight.picture,score);
                    }
                }
                let trigger=(seen || !tags.is_empty()) && on;
                if count>0 {tags.insert("Person".into());}
                if trigger {
                    if tags.is_empty() {tags.insert("Motion".into());}
                    if let Some(c)=&mut clip { c.moved=Instant::now() }
                    else {
                        let theft=tags.contains(crate::parking::EVENT);
                        if theft { crate::alerts::tell(&s.camera,&tags,best.as_ref()); }
                        clip=self.begin(live,&params,frame.seq,if theft { history.take() } else { vec![] })?;
                        if clip.is_some() && !theft { crate::alerts::tell(&s.camera,&tags,best.as_ref()); }
                    }
                }
                if tags.contains(crate::parking::EVENT) { history=Default::default(); }
                if let Some(c)=&mut clip {
                    if tags.iter().any(|k| !c.tags.contains(k) && k!="Motion") && !c.tags.is_empty() {
                        crate::alerts::tell(&s.camera,&tags,best.as_ref());
                    }
                    c.tags.extend(tags);
                    c.count=c.count.max(count);
                    if let Some(p)=best { if c.best.as_ref().is_none_or(|q|q.score<p.score) {c.best=Some(p)} }
                }
                if clip.as_ref().is_some_and(|c| c.moved.elapsed() > AFTER || c.began.elapsed() > LONGEST) { self.finish(&mut clip)? }
                live.measures.lock().unwrap().motion_writing=clip.is_some();
            }
        }
        self.finish(&mut clip)
    }
    /// Start a clip a little before the movement, at a picture that stands alone.
    fn begin(&self, live: &Live, params: &Params, until: u64, mut before:Vec<Arc<Frame>>) -> Result<Option<Clip>, String> {
        let folder=match self.storage.writable(){
            Ok(p)=>p,
            Err(e)=>{self.status.lock().unwrap().error=e.text;return Ok(None)}
        };
        if crate::decode::free_space(&folder) < SPARE {
            self.status.lock().unwrap().error = "Motion clips paused: this device's storage is almost full.".into();
            return Ok(None);
        }
        if before.is_empty() {
            before = live.state().recent.iter().filter(|f| f.seq <= until).cloned().collect();
        }
        if self.ended.load(Ordering::Relaxed) || before.last().map(|f| f.seq) != Some(until) { return Ok(None) }
        let mut status = self.status.lock().unwrap();
        let mut writer = match Writer::new(&folder, &clip_name("motion", &status.suffix), params.clone()) {
            Ok(w)=>w,
            Err(e)=>{status.error=format!("Cannot start a motion recording: {e}");return Ok(None)}
        };
        for f in before { writer.frame(&f).map_err(|e| e.to_string())? }
        let overlap=live.state().recording.is_some();
        live.measures.lock().unwrap().start(overlap);
        status.saving = true;
        status.error.clear();
        Ok(Some(Clip { best:None,tags:Tags::new(),count:0,writer, began: Instant::now(), moved: Instant::now() }))
    }
    fn finish(&self, clip: &mut Option<Clip>) -> Result<(), String> {
        let Some(c) = clip.take() else { return Ok(()) };
        let data=serde_json::json!({"tags":c.tags,"count":c.count,"seconds":c.writer.seconds()});
        let done = c.writer.finish();
        if let Ok(path)=&done {
            if c.tags.contains(crate::parking::EVENT) { let _=std::fs::File::create_new(path.with_extension("keep")); }
            let _=std::fs::write(path.with_extension("json"),data.to_string());
            if let (Some(p),Some(name))=(c.best,path.file_name().and_then(|n|n.to_str())) {
                let folder=path.parent().unwrap().join("thumbs");
                let _=std::fs::create_dir_all(&folder);
                let _=std::fs::write(folder.join(format!("{name}.jpg")),p.jpeg);
            }
        }
        let mut status = self.status.lock().unwrap();
        status.saving = false;
        let path=done.map_err(|e| e.to_string())?;
        status.saved += 1;
        drop(status);
        prune(path.parent().unwrap(), LIMIT);
        Ok(())
    }
}
pub static FILES:Mutex<()>=Mutex::new(());
fn prune(folder: &Path, limit: u64) {
    let _lock=FILES.lock().unwrap();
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
        let path=folder.join(&name);
        if path.with_extension("keep").exists() {continue}
        if std::fs::remove_file(&path).is_ok() {
            total-=size;
            let _=std::fs::remove_file(path.with_extension("json"));
            let _=std::fs::remove_file(folder.join("thumbs").join(format!("{name}.jpg")));
        }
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
    fn protection_survives_cleanup() {
        let dir=std::env::temp_dir().join(format!("camviewer-{}",crate::util::hex(&crate::util::random::<6>())));
        std::fs::create_dir_all(&dir).unwrap();
        let files=[1,2,3].map(|day|dir.join(format!("motion_2026-01-0{day}_00-00-00_000000.mp4")));
        for f in &files {std::fs::write(f,[0;100]).unwrap();}
        let keep=files[0].with_extension("keep");
        std::fs::write(&keep,[]).unwrap();
        prune(&dir,100);
        assert!(files[0].is_file() && files[2].is_file() && !files[1].exists());
        std::fs::remove_file(&keep).unwrap();
        prune(&dir,100);
        assert!(!files[0].exists());
        std::fs::remove_dir_all(dir).unwrap();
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
