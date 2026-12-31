//! Settings, camera controls and the routes the interface uses.
use crate::audio::Speaker;
use crate::cloud::{self, Cloud};
use crate::http::{Reply, Request};
use crate::link::{self, Link};
use crate::live::{Live, Source};
use crate::motion::Motion;
use crate::mp4;
use crate::onvif::Camera;
use crate::settings;
use crate::{storage::Storage,sirens};
use crate::util::*;
use crate::v380::{Mode, Session};
use serde_json::{json, Map, Value};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

type Config = Map<String, Value>;
type Io = std::io::Result<()>;
const FIELDS: [&str; 8] = ["v380_number", "ip", "user", "password", "lan_password", "onvif_port", "rtsp_url", "name"];
const HIDDEN: &str = "********";
const PAGE_HEADERS: &[(&str, &str)] = &[("Cache-Control", "no-store"), ("Content-Security-Policy",
    "default-src 'self' 'unsafe-inline' data: blob:; connect-src 'self' blob:; frame-ancestors 'none'")];
const PAGES: [(&str, &str, &[u8]); 14] = [
    ("/backup.js","text/javascript; charset=utf-8",include_bytes!("../ui/backup.js")),
    ("/backup.css","text/css; charset=utf-8",include_bytes!("../ui/backup.css")),
    ("/health.js", "text/javascript; charset=utf-8", include_bytes!("../ui/health.js")),
    ("/health.css", "text/css; charset=utf-8", include_bytes!("../ui/health.css")),
    ("/preferences.js", "text/javascript; charset=utf-8", include_bytes!("../ui/preferences.js")),
    ("/analytics.js", "text/javascript; charset=utf-8", include_bytes!("../ui/analytics.js")),
    ("/viewer.js", "text/javascript; charset=utf-8", include_bytes!("../ui/viewer.js")),
    ("/pages.js", "text/javascript; charset=utf-8", include_bytes!("../ui/pages.js")),
    ("/camera.js", "text/javascript; charset=utf-8", include_bytes!("../ui/camera.js")),
    ("/intercom.js", "text/javascript; charset=utf-8", include_bytes!("../ui/intercom.js")),
    ("/live.js", "text/javascript; charset=utf-8", include_bytes!("../ui/live.js")),
    ("/grid.js", "text/javascript; charset=utf-8", include_bytes!("../ui/grid.js")),
    ("/link.js", "text/javascript; charset=utf-8", include_bytes!("../ui/link.js")),
    ("/mic.js", "text/javascript; charset=utf-8", include_bytes!("../ui/mic.js")),
];

fn defaults() -> Config {
    json!({"ip": "", "user": "admin", "password": "", "lan_password": "", "onvif_port": 8899, "rtsp_url": "", "v380_number": "", "name": "Camera 01"})
        .as_object().unwrap().clone()
}
fn text(c: &Config, key: &str) -> String { c.get(key).and_then(Value::as_str).unwrap_or("").to_string() }
fn volume_percent(value: &Value) -> Option<u64> {
    value.as_u64().filter(|&n| n <= 100)
}
fn video_address(c: &Config) -> Option<Url> {
    let mut address = text(c, "rtsp_url");
    if address.is_empty() && !text(c, "ip").is_empty() { address = format!("rtsp://{}:554/live/ch00_0", text(c, "ip")) }
    Url::parse(&address).map(|mut u| {
        if u.user.is_empty() { (u.user, u.password) = (text(c, "user"), text(c, "password")) }
        u
    })
}
/// One picture from the camera saved in `dir`, for the phone's widget. Works without the rest of the app.
pub fn still(dir: &Path, out: &Path) -> Res<PathBuf> {
    link::open(dir);
    let mut c = defaults();
    if let Some(saved) = fs::read(dir.join("config.json")).ok().and_then(|d| serde_json::from_slice::<Config>(&d).ok()) { c.extend(saved) }
    let address = video_address(&c).ok_or_else(|| bad("Tap to add your camera"))?;
    crate::live::still(address, out, Duration::from_secs(12))
}
/// A QR code as an SVG picture.
fn qr(text: &str) -> Res<String> {
    let q = qrcodegen::QrCode::encode_text(text, qrcodegen::QrCodeEcc::Medium).map_err(|_| other("The code could not be drawn."))?;
    let n = q.size();
    let dots: String = (0..n).flat_map(|y| (0..n).map(move |x| (x, y))).filter(|(x, y)| q.get_module(*x, *y))
        .map(|(x, y)| format!("M{} {}h1v1h-1z", x + 4, y + 4)).collect();
    let all = n + 8;
    Ok(format!("<svg viewBox=\"0 0 {all} {all}\" role=\"img\" aria-label=\"Pairing code\" shape-rendering=\"crispEdges\"><path fill=\"#fff\" d=\"M0 0h{all}v{all}H0z\"/><path fill=\"#000\" d=\"{dots}\"/></svg>"))
}
/// The parts of the settings that belong to one camera.
fn profile(c: &Config) -> Value {
    let base = defaults();
    let mut out: Config = FIELDS.iter().map(|k| (k.to_string(), c.get(*k).or(base.get(*k)).cloned().unwrap_or_default())).collect();
    out.insert("id".into(), json!(text(c, "id")));
    Value::Object(out)
}

/// One grid's hold on an extra camera. The connection outlives it for a moment, in case the user comes straight back.
struct Lease { app: Arc<App>, key: String, live: Arc<Live> }
impl Lease {
    fn new(app: &Arc<App>, id: &str, source: Source) -> Lease {
        let key = match &source { Source::Address(u, _) => format!("{id} {}:{}@{}", u.user, u.password, u.plain()), Source::V380(..) => id.into() };
        let mut all = app.extras.lock().unwrap();
        let held = all.entry(key.clone()).or_insert_with(|| (Live::extra(source), 0));
        held.1 += 1;
        Lease { app: app.clone(), live: held.0.clone(), key }
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(held) = self.app.extras.lock().unwrap().get_mut(&self.key) { held.1 -= 1 }
        let (app, key) = (self.app.clone(), std::mem::take(&mut self.key));
        std::thread::spawn(move || {
            if app.is_active() { std::thread::sleep(Duration::from_secs(6)) }
            let mut all = app.extras.lock().unwrap();
            if all.get(&key).is_some_and(|h| h.1 == 0) { all.remove(&key).unwrap().0.close() }
        });
    }
}

/// rec_ or motion_, a date and time, and perhaps microseconds and a camera number.
pub(crate) fn parse_clip(name: &str) -> Option<&str> {
    let rest = name.strip_suffix(".mp4")?;
    let rest = rest.strip_prefix("rec_").or_else(|| rest.strip_prefix("motion_"))?;
    let stamp = rest.get(..19)?;
    let shape = b"0000-00-00_00-00-00";
    if !stamp.bytes().zip(shape).all(|(b, s)| if *s == b'0' { b.is_ascii_digit() } else { b == *s }) { return None }
    let mut id = "main";
    let mut tail = &rest[19..];
    if let Some(t) = tail.strip_prefix('_').filter(|t| t.len() == 6 || t.as_bytes().get(6) == Some(&b'_')) {
        if !t.as_bytes()[..6].iter().all(|b| b.is_ascii_digit()) { return None }
        tail = &t[6..];
    }
    if let Some(t) = tail.strip_prefix('_') {
        if t.len() != 8 || !t.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) { return None }
        (id, tail) = (t, "");
    }
    tail.is_empty().then_some(id)
}
pub fn clip_name(name: &str) -> bool { parse_clip(name).is_some() }

#[derive(Default)]
struct Controls { generation: u64, camera: Option<Camera>, error: Option<Fail>, failed: Option<Instant>, busy: bool }

struct Monitor { live:Arc<Live>, worker:Arc<Motion>, address:Url }
impl Drop for Monitor {
    fn drop(&mut self){self.worker.shutdown(); self.live.close(); self.worker.wait_for_clip();}
}
pub struct App {
    pub(crate) drive:crate::drive::Drive,
    history:Mutex<crate::health::History>,
    storage:Arc<Storage>,
    monitors:Mutex<HashMap<String,Monitor>>,
    dir: PathBuf, config: Mutex<Config>, live: Arc<Live>, motion: Arc<Motion>, speaker: Arc<Speaker>, hushed: AtomicBool, siren_error: Mutex<String>,
    controls: Mutex<Controls>, connecting: Mutex<()>, settings: Mutex<()>, snapshot: Mutex<Vec<u8>>,
    key: String, port: u16, active: AtomicBool, link: Arc<Link>, cloud: Arc<Cloud>, card: crate::card::Card,
    /// Extra cameras the grid shows, each with the number of grids that show it.
    extras: Mutex<HashMap<String, (Arc<Live>, usize)>>,
    /// Makes CamViewer start with Windows, or stops it. Only the Windows window sets this.
    startup: OnceLock<fn(bool) -> Res<()>>,
}
/// A camera in the grid. Without a source it is the one in view, which is connected already.
struct Tile { id: String, name: String, v380: bool, source: Option<Source> }

/// Paired devices may reach the saved cameras, on the ports this app itself uses, and nothing else.
impl link::Home for App {
    fn allows(&self, host: &str, port: u16) -> bool {
        let c = self.config().clone();
        let mut all = vec![profile(&c)];
        all.extend(c["others"].as_array().into_iter().flatten().cloned());
        all.iter().filter_map(Value::as_object).any(|c| {
            let video = video_address(c);
            !host.is_empty() && (text(c, "ip") == host && (matches!(port, 554 | crate::v380::PORT) || c["onvif_port"] == port)
                || video.is_some_and(|u| u.host == host && u.port.unwrap_or(554) == port))
        })
    }
    fn camera(&self) -> Value { profile(&self.config()) }
    fn library(&self,name:&str)->Res<(u64,Box<dyn link::Recording+Send>)>{
        if self.config().get("share_clips")!=Some(&json!(true)) {return Err(bad("Sharing is off."))}
        if name.is_empty(){
            let data=self.clips().to_string().into_bytes();
            return Ok((data.len() as u64,Box::new(std::io::Cursor::new(data))))
        }
        let path=self.storage.find(name).ok_or_else(||bad("Recording unavailable."))?;
        let file=fs::File::open(path).map_err(|_|bad("Clip missing."))?;
        let size=file.metadata().map_err(|_|bad("Recording unavailable."))?.len();
        Ok((size,Box::new(file)))
    }
}

/// Some cameras accept a delete and keep the position. Leave out the ones marked as deleted,
/// and forget a mark once the camera has really let go of its position.
fn hide_deleted(positions: &mut Value, mark: impl Fn(u64) -> PathBuf) {
    let Some(list) = positions["pos_mark_details"].as_array_mut() else { return };
    for n in (0..32).filter(|n| !list.contains(&json!(n))) { let _ = fs::remove_file(mark(n)); }
    list.retain(|n| !n.as_u64().is_some_and(|n| mark(n).exists()));
    let left = list.len();
    positions["pos_mark_cnt"] = json!(left);
}

/// Float the camera when another app covers the window. One switch stood for this and minimizing before 1.9.6.
fn covers(c: &Config) -> bool {
    c.get("pip_on_cover").or_else(|| c.get("pip_on_minimize")).and_then(Value::as_bool).unwrap_or(false)
}
impl App {
    /// Open the settings and recordings in `dir`, connect, and serve the interface. Returns its address.
    pub fn start(dir: &Path) -> std::io::Result<(Arc<App>, String)> {
        let _ = fs::create_dir_all(dir);
        let mut config = defaults();
        config.extend(json!({"id": "main", "others": [], "motion_clips": false, "motion_people": false, "person_siren": false, "person_highlight": false}).as_object().unwrap().clone());
        let path = dir.join("config.json");
        match fs::read(&path).map(|d| serde_json::from_slice::<Config>(&d)) {
            Ok(Ok(saved)) => config.extend(saved),
            // Keep a damaged file instead of writing over it.
            Ok(Err(_)) => { let _ = fs::rename(&path, dir.join("config.damaged.json")); }
            Err(_) => {}
        }
        // A fixed address keeps the page's own settings between runs.
        let listener = std::net::TcpListener::bind(("127.0.0.1", 47380)).or_else(|_| std::net::TcpListener::bind(("127.0.0.1", 0)))?;
        let port = listener.local_addr()?.port();
        let live = Live::new();
        let link = link::open(dir);
        let storage=Storage::new(dir.join("recordings"),config.get("recording_paths"));
        let app = Arc::new(App {
            drive:crate::drive::Drive::open(dir,storage.clone(),port),
            history:Mutex::new(crate::health::History::open(dir)),
            monitors:Default::default(), dir: dir.into(), config: Mutex::new(config), motion: Motion::with_storage(storage.clone(), live.clone()), live,storage,
            speaker: Default::default(), hushed: AtomicBool::new(false), siren_error: Default::default(), controls: Default::default(), connecting: Mutex::new(()), settings: Mutex::new(()),
            snapshot: Default::default(), key: hex(&random::<16>()), port, active: AtomicBool::new(true), link, cloud: cloud::open(dir),
            extras: Default::default(), startup: OnceLock::new(), card: crate::card::Card::new(dir) });
        if cfg!(windows) { app.link.host(app.clone()) }
        app.apply(&app.config());
        let backup=Arc::downgrade(&app);
        std::thread::spawn(move ||loop {
            let delay={
                let Some(app)=backup.upgrade() else{break};
                if app.is_active() {
                    let weak={
                        let state=app.live.state();
                        (state.fps>0. && state.fps<10.) || state.status.starts_with("Stream lost") ||
                            state.recent.back().is_some_and(|f|f.at.elapsed().as_secs()>3)
                    };
                    app.drive.tick(weak)
                }else{Duration::from_secs(2)}
            };
            std::thread::sleep(delay);
        });
        let weak=Arc::downgrade(&app);
        std::thread::spawn(move ||loop {
            std::thread::sleep(Duration::from_secs(5));
            let Some(app)=weak.upgrade() else {break};
            if app.is_active(){
                let sample=app.health();
                let mut history=app.history.lock().unwrap();
                if app.is_active(){history.sample(&sample,crate::health::now());}
            }
        });
        let me = app.clone();
        std::thread::spawn(move || me.match_v380());
        let me = app.clone();
        std::thread::spawn(move || me.guard());
        let me = app.clone();
        std::thread::spawn(move || crate::http::serve(listener, move |q, r| me.handle(q, r)));
        let address = format!("http://127.0.0.1:{port}/?key={}", app.key);
        Ok((app, address))
    }
    /// Finish recordings and let go of the camera, or pick it up again.
    pub fn set_active(&self, on: bool) {
        if self.active.swap(on, Ordering::Relaxed) == on { return }
        self.watch_for(&self.config());
        if !on { self.speaker.stop_any() }
        self.live.pause(!on);
        // A phone in the background keeps no connections open. The home PC goes on serving its phones until it closes.
        if !on && !cfg!(windows) { self.link.rest() }
    }
    fn options(c:&Config,id:&str)->crate::analytics::Options {
        c.get("analytics").and_then(|v|v.get(id)).and_then(|v|serde_json::from_value(v.clone()).ok()).filter(crate::analytics::Options::valid).unwrap_or_default()
    }
    fn watch_for(&self, c: &Config) {
        let (id,name)=self.view(c);
        let active=self.is_active();
        let audio=c.get("local_audio")==Some(&json!(true));
        self.live.record_audio.store(audio,Ordering::Relaxed);
        crate::alerts::ENABLED.store(c.get("notifications")==Some(&json!(true)),Ordering::Relaxed);
        let mut all=self.monitors.lock().unwrap();
        let mut keep=vec![];
        if active && self.server(c)!="v380" {
            for item in c["others"].as_array().into_iter().flatten().filter_map(Value::as_object) {
                let key=text(item,"id");
                let options=Self::options(c,&key);
                if !options.monitor || key==id {continue}
                let Some(address)=video_address(item) else {continue};
                if all.get(&key).is_some_and(|m|m.address!=address) {all.remove(&key);}
                let monitor=all.entry(key.clone()).or_insert_with(||{
                    let mut url=address.clone();
                    let spare=if let Some(prefix)=url.path.strip_suffix("/ch00_0") {
                        url.path=format!("{prefix}/ch00_1");Some(address.clone())
                    } else {None};
                    let live=Live::extra(Source::Address(url,spare));
                    let worker=Motion::worker(self.storage.clone(),live.clone());
                    Monitor{live,worker,address}
                });
                monitor.live.record_audio.store(audio,Ordering::Relaxed);
                let mut m=monitor.worker.status.lock().unwrap();
                monitor.worker.image.lock().unwrap().select(&self.dir,&key);
                m.inspect=true;
                m.suffix=if key=="main" {String::new()} else {format!("_{key}")};
                m.options=options; m.camera=text(item,"name");
                keep.push(key);
            }
        }
        all.retain(|k,_|keep.contains(k));
        drop(all);
        let mut m=self.motion.status.lock().unwrap();
        self.motion.image.lock().unwrap().select(&self.dir,&id);
        m.inspect=active;
        m.options=if active {Self::options(c,&id)} else {Default::default()};
        m.camera=name;
        let on = |key: &str| self.is_active() && c[key] == true;
        (m.on, m.people, m.siren, m.highlight) = (on("motion_clips"), c["motion_people"] == true, on("person_siren"), on("person_highlight"));
    }
    fn sound_id<'a>(c:&'a Config,id:&str)->&'a str {
        c.get("siren_sounds").and_then(|v|v.get(id)).and_then(Value::as_str).unwrap_or(sirens::DEFAULT)
    }
    fn alarm_samples(&self)->Res<Option<Vec<i16>>>{
        let c=self.config();
        let sound=Self::sound_id(&c,&self.view(&c).0).to_owned();
        drop(c);
        sirens::samples(&self.dir,&sound)
    }
    fn siren_library(&self)->Value {
        let c=self.config();
        let (id,name)=self.view(&c);
        let selected=Self::sound_id(&c,&id).to_owned();
        drop(c);
        let (sounds,selected)=sirens::list(&self.dir,&selected);
        json!({"camera":id,"name":name,"selected":selected,"sounds":sounds})
    }
    /// Keep the camera's siren on while a person is in view.
    fn guard(&self) {
        const LEFT: Duration = Duration::from_secs(3);          // out of view this long
        let mut wait = Instant::now();
        loop {
            std::thread::sleep(Duration::from_millis(250));
            // Stopped by hand: quiet until that person has gone.
            if self.hushed.load(Ordering::Relaxed) {
                if self.motion.someone(Duration::from_secs(10)) { continue }
                self.hushed.store(false, Ordering::Relaxed);
            }
            let wanted = || self.motion.status.lock().unwrap().siren && !self.hushed.load(Ordering::Relaxed) && self.motion.someone(LEFT);
            if !wanted() || Instant::now() < wait || self.speaker.busy() { continue }
            let result = self.place().and_then(|(h, p)| {
                let sound=self.alarm_samples()?;
                let mode=if sound.is_some(){Mode::Speak}else{Mode::Alarm};
                self.speaker.guard_sound(|| crate::v380::Talk::new(&h, &p, mode), wanted,sound)
            });
            if result.is_err() { wait = Instant::now() + Duration::from_secs(20) }
            *self.siren_error.lock().unwrap() = result.err().map(|e| e.text).unwrap_or_default();
        }
    }
    /// The user wants quiet, or the speaker for something else.
    fn hush(&self) {
        if !self.speaker.guarding.load(Ordering::Relaxed) { return }
        self.hushed.store(true, Ordering::Relaxed);
        self.speaker.stop_any();
        for _ in 0..30 {
            if !self.speaker.guarding.load(Ordering::Relaxed) { break }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    /// The Windows window is there: it can stay in the background and start with Windows.
    pub fn desktop(&self, startup: fn(bool) -> Res<()>) {
        let _ = self.startup.set(startup);
        // Also writes the program's new place after it was moved.
        let _ = startup(self.wants("start_with_windows"));
    }
    fn wants(&self, what: &str) -> bool { self.config().get(what) != Some(&json!(false)) }
    pub fn keeps_running(&self) -> bool { self.wants("keep_running") }
    pub fn pip_on_minimize(&self) -> bool {
        self.config().get("pip_on_minimize").and_then(Value::as_bool).unwrap_or(false)
    }
    pub fn pip_on_cover(&self) -> bool { covers(&self.config()) }
    /// Where the small picture-in-picture window was left: x, y, width and height in screen pixels.
    pub fn pip_place(&self) -> Option<[i32; 4]> {
        let c = self.config();
        let v: Vec<i32> = c.get("pip_place")?.as_array()?.iter().filter_map(|n| n.as_i64()?.try_into().ok()).collect();
        v.try_into().ok().filter(|p: &[i32; 4]| p[2] > 0 && p[3] > 0)
    }
    pub fn keep_pip_place(&self, place: [i32; 4]) {
        let mut c = self.config();
        if c.insert("pip_place".into(), json!(place)) != Some(json!(place)) { let _ = self.save(&c); }
    }
    /// The window closed while the app stays. True the first time, when the user should be told.
    pub fn window_closed(&self) -> bool {
        self.speaker.stop_any();
        let mut c = self.config();
        let first = c.insert("told_background".into(), json!(true)) != Some(json!(true));
        if first { let _ = self.save(&c); }
        first
    }
    fn background(&self) -> Value {
        json!({"background": self.startup.get().map(|_| json!({
            "keep_running": self.wants("keep_running"), "start_with_windows": self.wants("start_with_windows"),
            "pip_on_minimize": self.pip_on_minimize(), "pip_on_cover": self.pip_on_cover()
        }))})
    }

    /// Find out which V380 camera each saved camera is, by asking the camera itself.
    fn match_v380(&self) {
        // Windows' firewall would stop the cameras' answers and might bother the user about it.
        if cfg!(windows) || !self.cloud.signed_in() { return }
        let c = self.config().clone();
        let mut all = vec![(text(&c, "id"), text(&c, "ip"))];
        all.extend(c["others"].as_array().into_iter().flatten().filter_map(Value::as_object).map(|o| (text(o, "id"), text(o, "ip"))));
        let (open, free) = self.cloud.unmatched(&all.iter().map(|a| a.0.clone()).collect::<Vec<_>>());
        all.retain(|a| open.contains(&a.0));
        let hosts: Vec<String> = all.iter().map(|a| a.1.clone()).collect();
        for (host, number) in crate::v380::numbers(&hosts, &free, Duration::from_millis(700)) {
            if let Some((id, _)) = all.iter().find(|a| a.1 == host) { let _ = self.cloud.matched(id, number); }
        }
    }

    // --------------------------------------------------------- grid ---
    fn tiles(&self) -> Vec<Tile> {
        let c = self.config().clone();
        let server = self.server(&c);
        let own = |v: (u64, String, Option<String>), seen: bool|
            Tile { id: format!("v380-{}", v.0), name: v.1, v380: true, source: (!seen).then(|| Source::V380(v.0, self.cloud.clone())) };
        if server == "v380" {
            let seen = self.cloud.viewing().map(|v| v.0);
            return self.cloud.reachable().into_iter().map(|v| { let s = seen == Some(v.0); own(v, s) }).collect();
        }
        let mut out = vec![];
        if let Some(_) = video_address(&c) { out.push(Tile { id: text(&c, "id"), name: text(&c, "name"), v380: false, source: None }) }
        for o in c["others"].as_array().into_iter().flatten().filter_map(Value::as_object) {
            let Some(url) = video_address(o) else { continue };
            // The camera's small picture is enough for a tile.
            let small = url.path.strip_suffix("/ch00_0").map(|p| Url { path: format!("{p}/ch00_1"), ..url.clone() });
            let source = match small { Some(s) => Source::Address(s, Some(url)), None => Source::Address(url, None) };
            out.push(Tile { id: text(o, "id"), name: text(o, "name"), v380: false, source: Some(source) });
        }
        out.sort_by_key(|t| t.name.to_lowercase());
        // Cameras that only the V380 account knows, if V380 may be used at all.
        if self.cloud.allowed_to_help() { out.extend(self.cloud.reachable().into_iter().filter(|v| v.2.is_none()).map(|v| own(v, false))) }
        out
    }
    // Read existing connections only. Opening Health must not wake idle cameras.
    fn health(&self) -> Value {
        let now = crate::live::tick();
        let mut cameras: Vec<_> = self.tiles().into_iter().map(|tile| {
            let active = tile.source.is_none();
            let source = if active { Some((self.live.clone(), Some(self.motion.clone()))) }
                else if let Some(m) = self.monitors.lock().unwrap().get(&tile.id) {
                    Some((m.live.clone(), Some(m.worker.clone())))
                } else {
                    self.extras.lock().unwrap().get(&tile.id).map(|(l,_)| (l.clone(), None))
                };
            let stream = source.map(|(live, worker)| {
                let mut info = live.health(now);
                if let Some(worker) = worker {
                    let m = worker.status.lock().unwrap();
                    info["saving"] = json!(m.saving);
                    info["monitor"] = json!(m.options.monitor);
                    info["image"]=worker.image.lock().unwrap().report();
                    if !m.error.is_empty() { info["error"] = json!(m.error); }
                    if m.options.parking { info["parking"] = json!(worker.parking()); }
                    if !m.saving && info["recording"]!=true {info["written"]=Value::Null;}
                }
                info
            });
            json!({"id":tile.id,"name":tile.name,"v380":tile.v380,"active":active,"stream":stream})
        }).collect();
        let (available,capacity)=self.storage.capacity();
        let free=capacity.filter(|_|available);
        crate::health::assess(&mut cameras,free);
        json!({"cameras":cameras,"available":available,"free":free})
    }
    /// All cameras in one answer, because a browser opens only six at once. Each part is: camera (1 byte), kind (1 byte),
    /// length (4 bytes), data. Kinds: 0 the list of cameras, 1 what a camera is doing, 2 its video format, 3 video.
    fn grid(self: &Arc<Self>, r: &mut Reply) -> Io {
        let round = self.controls.lock().unwrap().generation;
        self.match_v380();
        let mut tiles = self.tiles();
        tiles.truncate(32);
        r.head(200, &[("Content-Type", "application/octet-stream"), ("Cache-Control", "no-store")])?;
        let (out, over) = (Mutex::new(r), AtomicBool::new(false));
        let send = |camera: usize, kind: u8, data: &[u8]| {
            let mut all = vec![camera as u8, kind];
            all.extend((data.len() as u32).to_be_bytes());
            all.extend(data);
            if out.lock().unwrap().write(&all).is_err() { over.store(true, Ordering::Relaxed) }
        };
        // A camera saved here may also be one of V380's, and then shows twice until the user says so.
        let own: Vec<String> = tiles.iter().filter(|t| !t.v380).map(|t| t.id.clone()).collect();
        let twice = own.len() < tiles.len() && !self.cloud.unmatched(&own).0.is_empty();
        send(0, 0, json!({"twice": twice, "cameras": tiles.iter().map(|t| json!({"id": t.id, "name": t.name, "v380": t.v380, "active": t.source.is_none()})).collect::<Vec<_>>()}).to_string().as_bytes());
        // Ends when the page leaves, and when the cameras or the server change: the page then asks again.
        let going = || !over.load(Ordering::Relaxed) && self.is_active() && self.controls.lock().unwrap().generation == round;
        std::thread::scope(|all| for (i, tile) in tiles.into_iter().enumerate() {
            let (send, going) = (&send, &going);
            all.spawn(move || {
                let monitored=self.monitors.lock().unwrap().get(&tile.id).map(|m|m.live.clone());
                let lease = tile.source.filter(|_|monitored.is_none()).map(|s| Lease::new(self, &tile.id, s));
                let live = monitored.as_ref().unwrap_or_else(||lease.as_ref().map_or(&self.live, |l| &l.live));
                while going() {
                    let Some((params, epoch)) = live.open(Duration::from_secs(1)) else {
                        let status = live.state().status.clone();
                        send(i, 1, status.as_bytes());
                        continue;
                    };
                    send(i, 2, params.codec().as_bytes());
                    send(i, 3, &mp4::header(&params));
                    let (mut seq, mut number, mut idle) = (None, 0, 0);
                    while let Some(frames) = live.next(seq, epoch, Duration::from_secs(1)) {
                        if !going() { return }
                        idle = if frames.is_empty() { idle + 1 } else { 0 };
                        if idle > 0 { send(i, 1, b"Waiting for video") }
                        if idle > 10 { break }
                        let mut data = vec![];
                        for f in frames {
                            seq = Some(f.seq);
                            number += 1;
                            data.extend(mp4::fragment(number, f.time, f.duration, f.key, &f.data));
                        }
                        if !data.is_empty() { send(i, 3, &data) }
                    }
                }
            });
        });
        Ok(())
    }
    pub fn is_active(&self) -> bool { self.active.load(Ordering::Relaxed) }
    pub fn close(&self) {
        self.set_active(false);
        self.history.lock().unwrap().flush(crate::health::now());
        for _ in 0..30 {                     // let a motion clip and the siren finish
            if !self.motion.status.lock().unwrap().saving && !self.speaker.guarding.load(Ordering::Relaxed) { break }
            std::thread::sleep(Duration::from_millis(100));
        }
        self.link.rest();
    }

    fn config(&self) -> std::sync::MutexGuard<'_, Config> { self.config.lock().unwrap_or_else(|e| e.into_inner()) }
    fn save(&self, c: &Config) -> Res<()> {
        let failed = |e| other(format!("Settings could not be saved: {e}"));
        let new = self.dir.join("config.json.new");
        fs::write(&new, serde_json::to_vec_pretty(c).unwrap()).map_err(failed)?;
        fs::rename(&new, self.dir.join("config.json")).map_err(failed)
    }
    /// The server the user picked. One that is no longer set up counts as the usual way.
    fn server(&self, c: &Config) -> &'static str {
        match c.get("server").and_then(Value::as_str) {
            Some("home") if self.link.paired() => "home",
            Some("v380") if self.cloud.signed_in() => "v380",
            _ => "local",
        }
    }
    /// The camera in view: the id its recordings and positions are kept under, and its name.
    fn view(&self, c: &Config) -> (String, String) {
        if self.server(c) == "v380" {
            return match self.cloud.viewing() {
                Some((_, name, Some(own))) => (own, name),
                Some((id, name, None)) => (format!("{id:08x}"), name),
                None => ("00000000".into(), "Choose a camera".into()),
            }
        }
        (text(c, "id"), text(c, "name"))
    }
    fn apply(&self, c: &Config) {
        self.speaker.stop_any();
        let server = self.server(c);
        self.cloud.set_server(server == "v380", server == "home");
        self.link.set_only_home(server == "home");
        {
            let mut m = self.motion.status.lock().unwrap();
            let id = self.view(c).0;
            m.suffix = if id == "main" { String::new() } else { format!("_{id}") };
        }
        self.motion.forget();
        self.cloud.use_camera(&text(c, "id"));
        for one in std::iter::once(c).chain(c["others"].as_array().into_iter().flatten().filter_map(Value::as_object)) {
            let lan = text(one, "lan_password");
            crate::v380::know(&text(one, "ip"), if lan.is_empty() { text(one, "password") } else { lan });
            // A camera from before that service: by what the user typed, else as V380's list has it.
            let typed = text(one, "v380_number").trim().parse().ok().map(|device| crate::old::Account { device, user: text(one, "user"), password: text(one, "password") });
            crate::old::know(&text(one, "ip"), typed.or_else(|| self.cloud.entry_of(&text(one, "id"))));
        }
        self.watch_for(c);
        // V380 finds the camera by its number. The address only tells one camera from another.
        self.live.set_url(if server == "v380" { Url::parse(&format!("rtsp://v380/{}", self.cloud.viewing().map_or(0, |v| v.0))) } else { video_address(c) });
        let mut controls = self.controls.lock().unwrap();
        *controls = Controls { generation: controls.generation + 1, ..Default::default() };
    }

    // -------------------------------------------------------- ONVIF ---
    fn camera(&self) -> Res<Camera> {
        if self.cloud.active() || self.cloud.forced() { return Err(other("This control does not work through V380. It needs your home network or home PC.")) }
        let wanted = self.controls.lock().unwrap().generation;
        let ready = || -> Option<Res<Camera>> {
            let c = self.controls.lock().unwrap();
            if c.generation != wanted { return Some(Err(other("Camera changed. Try again."))) }
            if let Some(cam) = &c.camera { return Some(Ok(cam.clone())) }
            // Don't hammer an unreachable camera: retry every 10 seconds.
            c.error.clone().filter(|_| c.failed.is_some_and(|f| f.elapsed().as_secs() < 10)).map(Err)
        };
        if let Some(r) = ready() { return r }
        let _one = self.connecting.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(r) = ready() { return r }
        let c = self.config().clone();
        let ip = text(&c, "ip");
        if ip.is_empty() { return Err(other("Camera not configured")) }
        let port = c["onvif_port"].as_u64().and_then(|p| u16::try_from(p).ok()).filter(|p| *p > 0).unwrap_or(8899);
        let result = Camera::connect(&ip, port, &text(&c, "user"), &text(&c, "password"));
        let mut c = self.controls.lock().unwrap();
        if c.generation != wanted { return Err(other("Camera changed. Try again.")) }
        match &result {
            Ok(cam) => { c.camera = Some(cam.clone()); c.error = None }
            Err(e) => { c.error = Some(e.clone()); c.failed = Some(Instant::now()) }
        }
        result
    }
    /// Answer at once; connect in the background when needed.
    fn control_status(self: &Arc<Self>) -> Value {
        if self.cloud.forced() && !self.cloud.active() { return json!({"ok": false, "ptz": false, "error": "", "connecting": true}) }
        if text(&self.config(), "ip").is_empty() && !self.cloud.forced() { return json!({"ok": false, "ptz": false, "error": "Camera not configured"}) }
        if self.cloud.active() { return json!({"ok": true, "ptz": true, "info": {"maker": "", "model": "Connected through V380"}}) }
        let mut c = self.controls.lock().unwrap();
        if let Some(cam) = &c.camera { return json!({"ok": true, "ptz": cam.has_ptz(), "info": {"maker": cam.maker, "model": cam.model}}) }
        let waiting = c.failed.is_some_and(|f| f.elapsed().as_secs() < 10);
        if !c.busy && !waiting {
            c.busy = true;
            let (me, generation) = (self.clone(), c.generation);
            std::thread::spawn(move || {
                let _ = me.camera();
                let mut c = me.controls.lock().unwrap();
                if c.generation == generation { c.busy = false }
            });
        }
        json!({"ok": false, "ptz": false, "error": c.error.as_ref().map_or("", |e| &e.text), "connecting": c.error.is_none()})
    }

    // -------------------------------------------------------- routes ---
    fn handle(self: &Arc<Self>, q: &Request, r: &mut Reply) -> Io {
        // Other apps and web pages on this device can reach this port, so every request needs the key
        // that only this window was given.
        let home = format!("127.0.0.1:{}", self.port);
        if q.header("host") != home { return r.send(403, "text/plain", &[], b"Open this page from the CamViewer app: press Open in Chrome.") }
        if q.method=="GET" && q.path=="/drive/callback"{return self.drive.callback(q,r)}
        if q.path == "/" && q.get("key") == self.key {
            return r.head(303, &[("Location", "/"), ("Content-Length", "0"),
                ("Set-Cookie", &format!("camviewer={}; Path=/; HttpOnly; SameSite=Strict", self.key))]);
        }
        let from = q.header("origin");
        if q.cookie("camviewer") != self.key || !(from.is_empty() || from == format!("http://{home}")) {
            return r.send(403, "text/plain", &[], b"Open this page from the CamViewer app: press Open in Chrome.");
        }
        if q.method == "GET" { self.get(q, r) } else if q.method == "POST" { self.post(q, r) } else { r.json(405, &json!({"error": "not allowed"})) }
    }

    fn get(self: &Arc<Self>, q: &Request, r: &mut Reply) -> Io {
        if q.path == "/" {
            // Restore even a muted slider before Listen or the local test can start.
            let volume = self.config().get("local_volume").and_then(volume_percent).unwrap_or(65);
            let page = include_str!("../ui/index.html").replace("{{local_volume}}", &volume.to_string())
                .replace("{{version}}", env!("CARGO_PKG_VERSION"));
            return r.send(200, "text/html; charset=utf-8", PAGE_HEADERS, page.as_bytes());
        }
        if let Some((_, kind, data)) = PAGES.iter().find(|p| p.0 == q.path) {
            return r.send(200, kind, PAGE_HEADERS, data);
        }
        match q.path.as_str() {
            "/api/live" => self.stream(r),
            "/api/drive/status"=>r.json(200,&self.drive.status()),
            "/api/drive/clips"=>self.answer(r,self.drive.library()),
            "/api/grid" => self.grid(r),
            "/api/health" => {
                let mut data=self.health();
                if !q.get("range").is_empty(){
                    if let Some(cameras)=data["cameras"].as_array(){
                        if let Some(id)=cameras.iter().find(|c|c["id"]==q.get("camera"))
                            .or_else(||cameras.iter().find(|c|c["active"]==true)).or_else(||cameras.first())
                            .and_then(|c|c["id"].as_str()) {
                            data["history"]=self.history.lock().unwrap().series(id,q.get("range"),crate::health::now());
                        }
                    }
                }
                r.json(200,&data)
            },
            "/api/app" => r.json(200, &self.background()),
            "/api/storage" => r.json(200,&self.storage.describe()),
            "/api/sirens" => r.json(200,&self.siren_library()),
            "/api/sirens/preview" => self.answer(r,sirens::samples(&self.dir,q.get("id")).and_then(|clip|{
                let samples=clip.ok_or_else(||bad("The camera default has no local preview."))?;
                let raw:Vec<_>=samples.into_iter().flat_map(i16::to_le_bytes).collect();
                Ok(json!({"pcm":b64(&raw)}))
            })),
            "/api/analytics" => {
                let c=self.config();
                let id=self.view(&c).0;
                let monitors:Vec<_>=self.monitors.lock().unwrap().iter().map(|(key,m)|{
                    let state=m.live.state().status.clone();
                    let s=m.worker.status.lock().unwrap();
                    json!({"id":key,"camera":s.camera,"state":state,"error":s.error,"saving":s.saving})
                }).collect();
                r.json(200,&json!({"id":id,"options":Self::options(&c,&id),"monitors":monitors,"parking":self.motion.parking(),
                    "audio":c.get("local_audio")==Some(&json!(true)), "has_audio":self.live.has_audio(),
                    "notifications":crate::alerts::ENABLED.load(Ordering::Relaxed),"desktop":cfg!(windows),
                    "sharing":c.get("share_clips")==Some(&json!(true)), "paired":self.link.paired(),
                    "canMonitor":self.server(&c)!="v380"}))
            }
            "/api/heat" => r.json(200,&json!({"cells":self.motion.heat()})),
            "/api/status" => {
                let controls = self.control_status();
                let c = self.config();
                let (server, (id, name)) = (self.server(&c), self.view(&c));
                let camera = json!({"id": id, "name": name});
                let configured = server == "v380" || !text(&c, "ip").is_empty() || !text(&c, "rtsp_url").is_empty();
                drop(c);
                let extra_saved:u32=self.monitors.lock().unwrap().values().map(|m|m.worker.status.lock().unwrap().saved).sum();
                let m = self.motion.status.lock().unwrap().clone();
                let s = self.live.state();
                let out = json!({"video": s.status, "fps": (s.fps * 10.).round() / 10., "recording": s.recording.is_some(),
                    "image_flags":self.motion.image.lock().unwrap().report()["flags"],
                    "record_error": s.record_error, "configured": configured, "server": server, "route": if self.cloud.active() { "v380" } else { self.link.route() }, "controls": controls, "camera": camera,
                    "motion": {"on": m.on, "people": m.people, "siren": m.siren, "highlight": m.highlight, "saving": m.saving, "saved": m.saved+extra_saved, "error": m.error, "zoom":m.options.zoom, "labels":m.options.labels, "heat":m.options.heat,"rules":m.options.rules() || m.options.monitor}});
                drop(s);
                r.json(200, &out)
            }
            "/api/people" => r.json(200, &json!({"people": self.motion.people(), "animals":self.motion.animals(), "siren": self.speaker.guarding.load(Ordering::Relaxed),
                "error": *self.siren_error.lock().unwrap()})),
            "/api/config" => {
                let Value::Object(mut c) = profile(&self.config()) else { unreachable!() };
                c.remove("id");
                for k in ["password", "lan_password"] { if !text(&c, k).is_empty() { c[k] = json!(HIDDEN) } }
                r.json(200, &Value::Object(c))
            }
            "/api/cameras" => {
                let c = self.config().clone();
                if self.server(&c) == "v380" {
                    let (v, current) = (self.cloud.status(), self.cloud.viewing().map(|v| v.0));
                    let own = |id: u64| v["chosen_all"].as_object().and_then(|m| m.iter().find(|(_, d)| d.as_u64() == Some(id))).map(|(k, _)| k.clone());
                    let all: Vec<Value> = v["devices"].as_array().into_iter().flatten().filter_map(|d| {
                        let id = d["id"].as_u64()?;
                        Some(json!({"id": id, "name": d["name"], "ip": format!("V380 ID {id}"), "active": current == Some(id), "old": d["old"],
                            "cover": own(id).unwrap_or_else(|| format!("{id:08x}"))}))
                    }).collect();
                    return r.json(200, &json!({"server": "v380", "cameras": all}));
                }
                let row = |c: &Value, active: bool| json!({"id": c["id"], "name": c["name"], "ip": c["ip"], "active": active});
                let empty = text(&c, "ip").is_empty() && text(&c, "rtsp_url").is_empty();
                let mut all = if empty { vec![] } else { vec![row(&profile(&c), true)] };
                all.extend(c["others"].as_array().into_iter().flatten().map(|o| row(o, false)));
                all.sort_by_key(|c| c["name"].as_str().unwrap_or("").to_lowercase());
                r.json(200, &json!({"cameras": all}))
            }
            "/api/link" => r.json(200, &self.link.status()),
            "/api/v380" => r.json(200, &self.cloud.status()),
            "/api/presets" => self.answer(r, self.camera().and_then(|c| c.presets()).map(|p| json!({"presets":
                p.iter().map(|(token, name)| json!({"token": token, "name": name})).collect::<Vec<_>>()}))),
            "/api/day-night" => self.answer(r, self.camera().and_then(|c| c.day_night(None)).map(|(modes, mode)| json!({"modes": modes, "mode": mode}))),
            "/api/discover" => r.json(200, &json!({"cameras": crate::scan::cameras()})),
            "/api/pc/clips" => self.answer(r,self.link.pc_clips()),
            "/api/clips" => r.json(200, &self.clips()),
            "/api/clip" | "/api/download" => self.clip(q, r),
            "/api/cloud/days" => self.answer(r, self.cloud.days(q.get("camera").parse().unwrap_or(0)).map(|d| json!({"days": d}))),
            "/api/cloud/clips" => self.answer(r, self.cloud.videos(q.get("camera").parse().unwrap_or(0), q.get("day")).map(|c| json!({"clips": c}))),
            "/api/cloud/thumb" => match self.cloud.still(q.get("name")) {
                Ok(data) => r.send(200, "image/jpeg", &[("Cache-Control", "private, max-age=86400")], &data),
                Err(e) => r.json(404, &json!({"error": e.text})),
            },
            "/api/card/clips" => self.answer(r, self.card_clips(q.get("day"))),
            "/api/card/progress" => r.json(200, &json!({"percent": self.card.progress(q.get("name"))})),
            "/api/thumb" => {
                let name=q.get("name");
                let Some(path)=self.storage.find(name) else {return r.json(404,&json!({"error":"Missing recording."}))};
                self.picture(r,&path.parent().unwrap().join("thumbs").join(format!("{name}.jpg")))
            }
            "/api/position-picture" => match q.get("id").parse::<u32>() {
                Ok(n) if n < 32 => {
                    let camera = self.view(&self.config()).0;
                    if !q.get("camera").is_empty() && q.get("camera") != camera {
                        return r.json(404, &json!({"error":"Camera changed."}))
                    }
                    self.picture(r, &self.dir.join("positions").join(format!("{camera}_{n}.jpg")))
                }
                _ => r.json(404, &json!({"error": "No picture yet."})),
            },
            "/api/snapshot" => {
                let data = self.snapshot.lock().unwrap().clone();
                if data.is_empty() { return r.json(404, &json!({"error": "No picture yet."})) }
                let name = chrono::Local::now().format("attachment; filename=snap_%Y-%m-%d_%H-%M-%S.jpg").to_string();
                r.send(200, "image/jpeg", &[("Cache-Control", "no-store"), ("Content-Disposition", &name)], &data)
            }
            _ => r.json(404, &json!({"error": "not found"})),
        }
    }
    fn answer(&self, r: &mut Reply, result: Res<Value>) -> Io {
        match result {
            Ok(v) => r.json(200, &v),
            Err(e) => {
                let mut out = json!({"error": e.text});
                if e.kind == Kind::LanPassword { out["code"] = json!("lan_password") }
                r.json(e.status(), &out)
            }
        }
    }
    fn picture(&self, r: &mut Reply, path: &Path) -> Io {
        match fs::read(path) {
            Ok(data) => r.send(200, "image/jpeg", &[("Cache-Control", "private, max-age=86400")], &data),
            Err(_) => r.json(404, &json!({"error": "No picture yet."})),
        }
    }

    /// Live video as MP4 pieces, without re-encoding.
    fn stream(&self, r: &mut Reply) -> Io {
        let Some((params, epoch)) = self.live.open(Duration::from_secs(8)) else { return r.json(503, &json!({"error": "No video yet"})) };
        r.head(200, &[("Content-Type", "application/octet-stream"), ("Cache-Control", "no-store"), ("X-Codec", &params.codec())])?;
        r.write(&mp4::header(&params))?;
        let (mut seq, mut number, mut idle) = (None, 0, 0);
        while let Some(frames) = self.live.next(seq, epoch, Duration::from_secs(2)) {
            idle = if frames.is_empty() { idle + 1 } else { 0 };
            if idle > 5 { break }
            let mut out = vec![];
            for f in frames {
                seq = Some(f.seq);
                number += 1;
                out.extend(mp4::fragment(number, f.time, f.duration, f.key, &f.data));
            }
            r.write(&out)?;
        }
        Ok(())
    }

    fn found(&self) -> Vec<(String, u64, PathBuf)> {
        let busy = self.live.state().recording.clone();
        let mut seen=std::collections::HashSet::new();
        self.storage.all().into_iter().flat_map(|p|fs::read_dir(p).into_iter().flatten().flatten()).filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let info = fs::symlink_metadata(e.path()).ok()?;
            (clip_name(&name) && info.is_file() && busy.as_ref() != Some(&name) && seen.insert(name.clone())).then_some((name, info.len(),e.path()))
        }).collect()
    }
    fn clips(&self) -> Value {
        let c = self.config().clone();
        let others = c["others"].as_array().cloned().unwrap_or_default();
        let v380 = |id: &str| u64::from_str_radix(id, 16).ok().filter(|_| id.len() == 8).and_then(|n| self.cloud.name_of(n));
        let owner = |id: &str| if let Some(name) = v380(id) { json!(name) } else if others.is_empty() { json!("") } else if c["id"] == id { c["name"].clone() } else {
            others.iter().find(|o| o["id"] == id).map_or(json!("Removed camera"), |o| o["name"].clone())
        };
        let mut found = self.found();
        found.sort_by(|a, b| b.0.split_once('_').map(|p| p.1).cmp(&a.0.split_once('_').map(|p| p.1)));
        json!({"clips": found.iter().map(|(n, size,path)| {
            let sidecar=path.with_extension("json");
            let meta:Value=fs::symlink_metadata(&sidecar).ok().filter(|f|f.is_file() && f.len()<4096).and_then(|_|fs::read(sidecar).ok()).and_then(|s|serde_json::from_slice(&s).ok()).unwrap_or_default();
            json!({"name":n,"size":size,"motion":n.starts_with("motion_"), "protected":path.with_extension("keep").is_file(),
                "tags":meta["tags"],"count":meta["count"],"seconds":meta["seconds"], "camera":owner(parse_clip(n).unwrap_or("main"))})
        }).collect::<Vec<_>>()})
    }
    /// Recordings on the memory card of the camera in view.
    fn card_clips(&self, day: &str) -> Res<Value> {
        let (host, password) = self.place()?;
        let (id, name) = self.view(&self.config());
        let session = Session::new(&host, &password, crate::card::SEARCH).map_err(|e| if e.kind == Kind::Unavailable && !self.cloud.active() {
            Fail::new(e.kind, format!("{} Recordings on the memory card need it.", e.text)) } else { e })?;
        Ok(json!({"camera": name, "clips": crate::card::clips(&session, &id, day)?}))
    }
    fn card_video(&self, name: &str) -> Res<PathBuf> {
        if let Some(path) = self.card.have(name) { return Ok(path) }
        let owner = crate::card::Clip::parse(name).ok_or_else(|| bad("Recording unavailable."))?.camera;
        self.card.video(name, || {
            if self.view(&self.config()).0 != owner { return Err(bad("This recording is on another camera. Choose that camera first.")) }
            let (host, password) = self.place()?;
            crate::v380::Line::open(&host, &password, crate::card::REPLAY)
        })
    }
    /// A copy among this device's recordings.
    fn keep(&self, path: &Path, name: &str) -> Res<Value> {
        let folder = self.storage.writable()?;
        let failed = |_| other("The video could not be saved. Check the free space on this device.");
        fs::create_dir_all(&folder).map_err(failed)?;
        if !folder.join(name).exists() {
            let part = folder.join(format!("{name}.part"));
            fs::copy(path, &part).and_then(|_| fs::rename(&part, folder.join(name))).map_err(failed)?;
        }
        Ok(json!({"name": name}))
    }
    fn recording_file(&self,name:&str)->Res<Option<PathBuf>>{
        if crate::replay::Clip::parse(name).is_some(){return self.cloud.video(name).map(Some)}
        if crate::card::Clip::parse(name).is_some(){return self.card_video(name).map(Some)}
        Ok(self.storage.find(name))
    }
    #[cfg(windows)]
    fn drive_copy(&self,b:&Value)->Res<Value>{
        use std::io::Write;
        let name=b["name"].as_str().ok_or_else(||bad("Select a recording first."))?;
        let pc=b["pc"]==true;
        if !(clip_name(name) || (!pc && (crate::card::Clip::parse(name).is_some() || crate::replay::Clip::parse(name).is_some()))){
            return Err(bad("Invalid recording name."))
        }
        let Some(folder)=crate::storage::pick(true)? else{return Ok(json!({"cancelled":true}))};
        let filename=if pc{
            let size=self.link.library(name,0,0,|_|Ok(()))?;
            crate::storage::export_video(Path::new(&folder),name,size,|out|{
                self.link.library(name,0,size,|data|out.write_all(data))?;Ok(())
            })?
        }else{
            let path=self.recording_file(name)?.ok_or_else(||bad("Recording unavailable."))?;
            let mut video=fs::File::open(path)?;
            crate::storage::export_video(Path::new(&folder),name,video.metadata()?.len(),|out|{
                std::io::copy(&mut video,out)?;Ok(())
            })?
        };
        Ok(json!({"file":filename}))
    }
    fn clip(&self, q: &Request, r: &mut Reply) -> Io {
        if !q.get("drive").is_empty(){return self.drive.media(q,r)}
        let name = q.get("name");
        let remote=q.get("pc")=="1";
        let path = if remote && clip_name(name) {PathBuf::new()}
        else if remote {return r.json(400,&json!({"error":"Invalid recording name."}))}
        else {match self.recording_file(name){
            Ok(Some(p))=>p,Ok(None)=>return r.json(404,&json!({"error":"Recording unavailable."})),
            Err(e)=>return r.json(e.status(),&json!({"error":e.text}))
        }};
        let mut file = if remote {None} else {Some(fs::File::open(path)?)};
        let size = match &file {
            Some(f)=>f.metadata()?.len(),
            None=>match self.link.library(name,0,0,|_|Ok(())) {
                Ok(n)=>n,Err(e)=>return r.json(e.status(),&json!({"error":e.text}))
            }
        };
        let (mut from, mut to, mut code) = (0, size.saturating_sub(1), 200);
        if let Some((a, b)) = q.header("range").strip_prefix("bytes=").and_then(|v| v.split_once('-')) {
            (from, to) = match (a.parse::<u64>(), b.parse::<u64>()) {
                (Ok(a), b) => (a, b.unwrap_or(to).min(to)),
                (_, Ok(last)) => (size.saturating_sub(last), to),
                _ => (0, to),
            };
            code = 206;
            if from > to { return r.head(416, &[("Content-Range", &format!("bytes */{size}")), ("Content-Length", "0")]) }
        }
        let (length, range, attach) = ((to + 1).min(size) - from, format!("bytes {from}-{to}/{size}"), format!("attachment; filename={name}"));
        let length_text = length.to_string();
        let mut headers = vec![("Content-Type", "video/mp4"), ("Content-Length", length_text.as_str()), ("Accept-Ranges", "bytes"), ("Cache-Control", "no-store")];
        if code == 206 { headers.push(("Content-Range", &range)) }
        if q.path == "/api/download" { headers.push(("Content-Disposition", &attach)) }
        r.head(code, &headers)?;
        let Some(mut file)=file.take() else {
            return self.link.library(name,from,length,|data|r.write(data)).map(|_|()).map_err(|e|std::io::Error::other(e.text))
        };
        file.seek(SeekFrom::Start(from))?;
        let (mut left, mut buf) = (length, vec![0; 1 << 17]);
        while left > 0 {
            let want = buf.len().min(left as usize);
            let n = file.read(&mut buf[..want])?;
            if n == 0 { break }
            r.write(&buf[..n])?;
            left -= n as u64;
        }
        Ok(())
    }

    fn position_file(&self, n: u32) -> PathBuf { self.dir.join("positions").join(format!("{}_{n}.jpg", self.view(&self.config()).0)) }
    /// Marks a deleted position that the camera still lists.
    fn deleted_file(&self, n: u64) -> PathBuf { self.position_file(n as u32).with_extension("deleted") }
    /// Which saved positions have a picture, with a number that changes when it does.
    fn position_pictures(&self) -> Value {
        (0..32).filter_map(|n| {
            let when = fs::metadata(self.position_file(n)).ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
            Some((n.to_string(), json!(when.as_millis() as u64)))
        }).collect::<Map<_, _>>().into()
    }

    fn post(self: &Arc<Self>, q: &Request, r: &mut Reply) -> Io {
        if let Some(action) = q.path.strip_prefix("/api/audio/") { return self.audio(action, q, r) }
        match q.path.as_str() {
            "/api/snapshot" | "/api/thumb" => {
                if !q.body.starts_with(&[0xFF, 0xD8, 0xFF]) { return r.json(400, &json!({"error": "That picture cannot be used."})) }
                if q.path == "/api/snapshot" {
                    *self.snapshot.lock().unwrap() = q.body.clone();
                    let id=self.view(&self.config()).0;
                    let backup=self.drive.snapshot(&q.body,&id);
                    return r.json(200,&json!({"ok": true,"backup_error":backup.is_err()}))
                }
                let name = q.get("name");
                let Some(path)=self.storage.find(name).filter(|_|q.body.len()<=200_000) else {return r.json(400,&json!({"error":"That picture cannot be used."}))};
                let folder = path.parent().unwrap().join("thumbs");
                fs::create_dir_all(&folder)?;
                fs::write(folder.join(format!("{name}.jpg")), &q.body)?;
                return r.json(200, &json!({"ok": true}));
            }
            _ => {}
        }
        let body: Value = if q.body.is_empty() { json!({}) } else {
            match serde_json::from_slice(&q.body) { Ok(b) => b, Err(_) => return r.json(400, &json!({"error": "bad json"})) }
        };
        let result = match q.path.strip_prefix("/api/camera/") {
            Some(action) => self.camera_settings(action, &body),
            None => self.command(&q.path, &body),
        };
        self.answer(r, result)
    }

    fn command(self: &Arc<Self>, path: &str, b: &Value) -> Res<Value> {
        let done = json!({"ok": true});
        let token = || b["token"].as_str().ok_or_else(|| bad("Unknown position."));
        match path {
            #[cfg(windows)]
            "/api/drive/export"=>self.drive_copy(b),
            p if p.starts_with("/api/drive/")=>self.drive.command(&p[11..],b),
            "/api/health/display"=>{
                let id=self.view(&self.config()).0;
                if b["id"]==id {
                    let fps=self.live.state().fps;
                    self.live.measures.lock().unwrap().display(b,fps);
                }
                Ok(done)
            }
            "/api/health/reference"=>{
                let c=self.config();
                let key=if self.server(&c)=="v380"{
                    self.cloud.viewing().map(|v|format!("v380-{}",v.0))
                }else{Some(self.view(&c).0)};
                if key.is_none() || b["id"].as_str()!=key.as_deref() {return Err(bad("Open this camera in Live to set its reference."))}
                if !self.motion.image.lock().unwrap().save(){
                    return Err(bad("Could not save reference. Check the view, lighting and storage, then retry."))
                }
                Ok(done)
            }
            "/api/config" => {
                let port = match &b["onvif_port"] {
                    Value::Null => 8899,
                    v => v.as_u64().or_else(|| v.as_str()?.parse().ok()).filter(|p| (1..=65535).contains(p)).ok_or_else(|| bad("The ONVIF port must be a number."))?,
                };
                let mut c = self.config();
                let mut new = c.clone();
                if b["add"] == true && !(text(&c, "ip").is_empty() && text(&c, "rtsp_url").is_empty()) {
                    new["others"].as_array_mut().ok_or_else(|| other("The saved cameras are damaged."))?.push(profile(&c));
                    new.extend(defaults());
                    new["id"] = json!(hex(&random::<4>()));
                }
                for k in FIELDS {
                    let Some(v) = b.get(k).and_then(Value::as_str) else { continue };
                    if k.contains("password") && v == HIDDEN { continue }
                    if k == "rtsp_url" && !v.is_empty() && Url::parse(v).map_or(true, |u| u.scheme != "rtsp") { return Err(bad("The video address must start with rtsp://")) }
                    if k == "ip" && v.contains(|c: char| !(c.is_ascii_alphanumeric() || ".-_".contains(c))) { return Err(bad("Check the camera IP address.")) }
                    if k == "v380_number" && !v.trim().is_empty() && v.trim().parse::<u32>().is_err() { return Err(bad("The V380 number has digits only.")) }
                    new[k] = json!(v);
                }
                let name: String = text(&new, "name").trim().chars().take(40).collect();
                new["name"] = json!(if name.is_empty() { "Camera 01" } else { &name });
                new["onvif_port"] = json!(port);
                // The address just entered is for the camera on the user's own network.
                if new.get("server").is_some_and(|s| s == "v380") { new.insert("server".into(), json!("local")); }
                self.save(&new)?;
                *c = new;
                self.apply(&c);
                Ok(done)
            }
            "/api/local-volume" => {
                let volume = volume_percent(&b["value"]).ok_or_else(|| bad("Choose a volume from 0 to 100."))?;
                let mut c = self.config();
                if c.get("local_volume").and_then(volume_percent) != Some(volume) {
                    let mut new = c.clone();
                    new.insert("local_volume".into(), json!(volume));
                    self.save(&new)?;
                    *c = new;
                }
                Ok(done)
            }
            "/api/app" => {
                let startup = self.startup.get().ok_or_else(|| bad("This is a setting of the Windows app."))?;
                let mut c = self.config();
                let mut new = c.clone();
                // Changing one of the two leaves the other as it was, also after the time of the single switch.
                if b["pip_on_minimize"].is_boolean() { new.insert("pip_on_cover".into(), json!(covers(&new))); }
                for k in ["keep_running", "start_with_windows", "pip_on_minimize", "pip_on_cover"] {
                    let Some(on) = b[k].as_bool() else { continue };
                    if k == "start_with_windows" { startup(on)? }
                    new.insert(k.into(), json!(on));
                }
                self.save(&new)?;
                *c = new;
                drop(c);
                Ok(self.background())
            }
            "/api/reconnect" => {
                self.link.reset();
                self.cloud.reset();
                let c = self.config();
                self.apply(&c);
                Ok(done)
            }
            "/api/v380/sign-in" => {
                self.cloud.sign_in(b["account"].as_str().unwrap_or(""), b["password"].as_str().unwrap_or(""), b["remember"] == true)?;
                self.v380_changed()
            }
            "/api/v380/sign-in-saved" => { self.cloud.sign_in_saved()?; self.v380_changed() }
            "/api/v380/forget" => { self.cloud.forget_login()?; Ok(self.cloud.status()) }
            // Fetches the video, so that the page can say it is on its way or why it is not.
            "/api/cloud/fetch" => { let path = self.cloud.video(b["name"].as_str().unwrap_or(""))?; Ok(json!({"size": fs::metadata(path)?.len()})) }
            "/api/cloud/save" => {
                let name = b["name"].as_str().unwrap_or("");
                let path = self.cloud.video(name)?;
                let clip = crate::replay::Clip::parse(name).ok_or_else(|| bad("Recording unavailable."))?;
                let own = self.cloud.own(clip.camera).unwrap_or_else(|| format!("{:08x}", clip.camera));
                self.keep(&path, &clip.saved_as(&own))
            }
            "/api/card/fetch" => { let path = self.card_video(b["name"].as_str().unwrap_or(""))?; Ok(json!({"size": fs::metadata(path)?.len()})) }
            "/api/card/save" => {
                let name = b["name"].as_str().unwrap_or("");
                let clip = crate::card::Clip::parse(name).ok_or_else(|| bad("Recording unavailable."))?;
                self.keep(&self.card_video(name)?, &clip.saved_as())
            }
            "/api/v380/sign-out" => { self.cloud.sign_out()?; self.v380_changed() }
            "/api/v380/on" => { self.cloud.set_on(b["on"] == true)?; self.v380_changed() }
            "/api/v380/choose" => { self.cloud.choose(b["id"].as_u64())?; self.v380_changed() }
            "/api/v380/test" => self.v380_test(),
            "/api/link/host" => self.link.set_host(b["on"] == true).map(|_| self.link.status()),
            "/api/link/code" => {
                let code = self.link.new_code()?;
                let picture = qr(&format!("camviewer://pair/{code}"))?;
                Ok(json!({"code": code, "picture": picture}))
            }
            "/api/link/remove" => self.link.remove(b["id"].as_str().unwrap_or("")).map(|_| self.link.status()),
            "/api/link/leave" => { self.link.leave()?; let c = self.config(); self.apply(&c); Ok(self.link.status()) }
            "/api/link/join" => {
                let name = b["name"].as_str().map(str::to_string).filter(|n| !n.is_empty()).unwrap_or_else(link::device_name);
                let camera = self.link.join(b["code"].as_str().unwrap_or(""), &name)?;
                // A new phone starts with the camera from home. One that has a camera keeps its own.
                let empty = { let c = self.config(); text(&c, "ip").is_empty() && text(&c, "rtsp_url").is_empty() };
                if empty && camera.is_object() { self.command("/api/config", &camera)?; } else { let c = self.config(); self.apply(&c); }
                Ok(self.link.status())
            }
            "/api/server" => {
                let to = b["to"].as_str().unwrap_or("");
                match to {
                    "local" => {}
                    "home" if self.link.paired() => {}
                    "v380" if self.cloud.signed_in() => {}
                    "home" => return Err(bad("Pair with your home PC first.")),
                    "v380" => return Err(bad("Sign in to V380 first.")),
                    _ => return Err(bad("not found")),
                }
                let mut c = self.config();
                let picked = if to == "v380" { self.cloud.start_viewing()? } else { true };
                let mut new = c.clone();
                new.insert("server".into(), json!(to));
                self.save(&new)?;
                *c = new;
                self.link.reset();
                self.cloud.reset();
                self.apply(&c);
                Ok(json!({"server": to, "picked": picked}))
            }
            "/api/v380/refresh" => { self.cloud.refresh()?; Ok(self.cloud.status()) }
            "/api/cameras/select" => {
                let mut c = self.config();
                if self.server(&c) == "v380" {
                    self.cloud.view(b["id"].as_u64().ok_or_else(|| bad("That camera is no longer saved."))?)?;
                    self.apply(&c);
                    return Ok(done);
                }
                if b["id"] == c["id"] { return Ok(done) }
                let mut new = c.clone();
                let list = new["others"].as_array_mut().ok_or_else(|| other("The saved cameras are damaged."))?;
                let at = list.iter().position(|o| o["id"] == b["id"]).ok_or_else(|| bad("That camera is no longer saved."))?;
                let chosen = list.remove(at);
                list.push(profile(&c));
                new.extend(profile(chosen.as_object().ok_or_else(|| bad("That camera is no longer saved."))?).as_object().unwrap().clone());
                self.save(&new)?;
                *c = new;
                self.apply(&c);
                Ok(done)
            }
            "/api/cameras/remove" => {
                let mut c = self.config();
                let mut new = c.clone();
                let list = new["others"].as_array_mut().ok_or_else(|| other("The saved cameras are damaged."))?;
                let in_view = b["id"] == c["id"];
                if in_view {
                    // The camera used before it takes its place. After the last one the app is as new, but with
                    // another id, so that a camera added later does not take over the old recordings.
                    let next = list.pop().and_then(|n| n.as_object().cloned()).unwrap_or_else(|| {
                        let mut n = defaults();
                        n.insert("id".into(), json!(hex(&random::<4>())));
                        n
                    });
                    new.extend(profile(&next).as_object().unwrap().clone());
                } else { list.retain(|o| o["id"] != b["id"]) }
                self.save(&new)?;
                *c = new;
                if in_view { self.apply(&c) } else { self.watch_for(&c) }
                self.cloud.forget_camera(b["id"].as_str().unwrap_or(""));
                Ok(done)
            }
            "/api/sirens/save"=>{
                let _lock=self.settings.lock().unwrap();
                let id=sirens::save(&self.dir,b)?;
                Ok(json!({"id":id}))
            }
            "/api/sirens/select"|"/api/sirens/delete"=>{
                let _lock=self.settings.lock().unwrap();
                let id=b["id"].as_str().ok_or_else(||bad("Select a sound."))?;
                let mut c=self.config();
                if path.ends_with("delete"){
                    if c.get("siren_sounds").and_then(Value::as_object).is_some_and(|sounds|sounds.values().any(|v|v==id)){
                        return Err(bad("Choose another siren on every camera using this recording first."))
                    }
                    sirens::remove(&self.dir,id)?;
                }else{
                    let key=self.view(&c).0;
                    if b["camera"]!=key {return Err(bad("Camera changed. Choose the sound again."))}
                    sirens::samples(&self.dir,id)?;
                    let mut new=c.clone();
                    new.entry("siren_sounds").or_insert(json!({}))[&key]=json!(id);
                    self.save(&new)?;
                    *c=new;
                }
                Ok(done)
            }
            #[cfg(windows)]
            "/api/storage/browse" => crate::storage::browse(),
            "/api/storage" => {
                let folder=self.storage.prepare(b)?;
                let mut c=self.config();
                self.storage.select(folder,|paths|{
                    let mut new=c.clone();
                    new.insert("recording_paths".into(),paths);
                    self.save(&new)?;
                    *c=new;
                    Ok(())
                })?;
                drop(c);
                Ok(self.storage.describe())
            }
            "/api/protect" => {
                let name=b["name"].as_str().unwrap_or("");
                let _lock=crate::motion::FILES.lock().unwrap();
                let flag=self.storage.find(name).ok_or_else(||bad("Recording unavailable."))?.with_extension("keep");
                let protect=b["protected"].as_bool().ok_or_else(||bad("Select a protection setting."))?;
                if protect && !flag.exists() {fs::File::create_new(&flag).map(|_|())} else if !protect && flag.exists(){fs::remove_file(&flag)} else {Ok(())}
                    .map_err(|_|other("Could not update clip protection."))?;
                if protect{self.drive.protected(name,&flag.with_extension("mp4"))?;}
                Ok(done)
            }
            "/api/analytics" => {
                let mut c=self.config();
                let id=self.view(&c).0;
                let mut new=c.clone();
                if let Some(options)=b.get("options") {
                    if b["id"]!=id {return Err(bad("Camera changed. Please try again."))}
                    let mut o:crate::analytics::Options=serde_json::from_value(options.clone()).map_err(|_|bad("Check AI options."))?;
                    if b["capture"]==true && o.parking {
                        o.parked_view=self.motion.parked_view(o.zone).ok_or_else(||bad("Wait for a live parking check and try again."))?;
                        if !crate::parking::valid_pattern(&o.parked_view) {return Err(bad("Too little detail. Include the vehicle edges and try again."))}
                    }
                    if !o.valid() {return Err(bad("Check the parking zone, tripwire and detection times."))}
                    new.entry("analytics").or_insert(json!({}))[&id]=json!(o);
                }
                for (key,field) in [("notifications","notifications"),("sharing","share_clips"),("audio","local_audio")] {
                    if let Some(on)=b[key].as_bool() { new.insert(field.into(),json!(on)); }
                }
                self.save(&new)?;
                *c=new;
                self.watch_for(&c);
                if b["reset"]==true {self.motion.clear_heat();}
                if b["capture"]==true {return Ok(json!({"options":Self::options(&c,&id)}))}
                Ok(done)
            }
            "/api/motion" => {
                let mut c = self.config();
                let mut new = c.clone();
                if let Some(on) = b["on"].as_bool() { new["motion_clips"] = json!(on) }
                if let Some(people) = b["people"].as_bool() {
                    new["motion_people"] = json!(people);
                    if people { new["motion_clips"] = json!(true) }          // nothing would be saved otherwise
                }
                for (name, key) in [("siren", "person_siren"), ("highlight", "person_highlight")] {
                    if let Some(on) = b[name].as_bool() { new[key] = json!(on) }
                }
                self.save(&new)?;
                *c = new;
                self.watch_for(&c);
                self.siren_error.lock().unwrap().clear();
                let mut m = self.motion.status.lock().unwrap();
                m.error.clear();
                Ok(json!({"on": m.on, "people": m.people, "siren": m.siren, "highlight": m.highlight}))
            }
            "/api/siren" => {
                self.hush();
                Ok(done)
            }
            "/api/autodetect" => {
                let uri = self.camera()?.stream_uri()?;
                let mut c = self.config();
                let mut new = c.clone();
                new["rtsp_url"] = json!(uri);
                self.save(&new)?;
                *c = new;
                self.apply(&c);
                Ok(json!({"rtsp_url": uri}))
            }
            "/api/record" => {
                if b["on"] == true {
                    let id = self.view(&self.config()).0;
                    let suffix = if id == "main" { String::new() } else { format!("_{id}") };
                    let name = self.live.start_recording(&self.storage.writable()?, &suffix)?;
                    Ok(json!({"recording": true, "file": name}))
                } else {
                    let name = self.live.stop_recording();
                    let error = self.live.state().record_error.clone();
                    if name.is_none() && !error.is_empty() { return Err(other(error)) }
                    Ok(json!({"recording": false, "file": name}))
                }
            }
            "/api/day-night" => {
                let (modes, mode) = self.camera()?.day_night(Some(b["mode"].as_str().unwrap_or("")))?;
                Ok(json!({"modes": modes, "mode": mode}))
            }
            "/api/ptz/move" => {
                self.motion.ignore(15);          // shortened again when the button is released
                if self.cloud.active() || self.live.local() { self.cloud.steer.turn(b["x"].as_f64().unwrap_or(0.), b["y"].as_f64().unwrap_or(0.)); return Ok(done) }
                self.camera()?.move_by(b["x"].as_f64().unwrap_or(0.), b["y"].as_f64().unwrap_or(0.)).map(|_| done)
            }
            "/api/ptz/stop" => {
                self.motion.ignore(4);
                if self.cloud.active() || self.live.local() { self.cloud.steer.stop(); return Ok(done) }
                self.camera()?.stop().map(|_| done)
            }
            "/api/ptz/home" => { self.motion.ignore(10); self.camera()?.home(b["save"] == true).map(|_| done) }
            "/api/presets/goto" => { self.motion.ignore(10); self.camera()?.preset("GotoPreset", token()?).map(|_| done) }
            "/api/presets/save" => self.camera()?.preset("SetPreset", b["name"].as_str().unwrap_or("Position")).map(|_| done),
            "/api/presets/delete" => self.camera()?.preset("RemovePreset", token()?).map(|_| done),
            _ => Err(bad("not found")),
        }
    }

    /// Connections in progress start over by the new rules. One that never touched V380 is left alone.
    fn v380_changed(&self) -> Res<Value> {
        self.match_v380();
        let live = self.live.state().status == "Live";
        if self.cloud.active() || self.cloud.forced() || !live { let c = self.config(); self.apply(&c); }
        Ok(self.cloud.status())
    }
    /// Fetch one picture through V380's servers, whatever else works, and say how long it took.
    fn v380_test(&self) -> Res<Value> {
        self.cloud.reset();
        let start = Instant::now();
        let (width, height, sound) = crate::v380::sample(self.cloud.watch_by(false)?, Duration::from_secs(25))?;
        Ok(json!({"ok": true, "width": width, "height": height, "sound": sound, "seconds": (start.elapsed().as_secs_f64() * 10.).round() / 10.}))
    }

    fn place(&self) -> Res<(String, String)> {
        let c = self.config();
        let lan = text(&c, "lan_password");
        if self.cloud.forced() { return Ok((String::new(), String::new())) }       // V380 finds the camera by its number
        if text(&c, "ip").is_empty() { return Err(bad("Connect your camera first.")) }
        Ok((text(&c, "ip"), if lan.is_empty() { text(&c, "password") } else { lan }))
    }
    /// Settings held by the camera itself, over the local V380 service.
    fn camera_settings(&self, action: &str, b: &Value) -> Res<Value> {
        let (host, password) = self.place()?;
        let number = b["position"].as_u64().filter(|n| *n < 32);
        if action == "picture" {
            let number = number.ok_or_else(|| bad("Unknown position."))?;
            let data = b["image"].as_str().and_then(unb64).filter(|d| d.starts_with(&[0xFF, 0xD8, 0xFF]) && d.len() <= 200_000)
                .ok_or_else(|| bad("That picture cannot be used."))?;
            let camera = self.view(&self.config()).0;
            if b["camera"].as_str().is_some_and(|id| id != camera) {
                return Err(bad("Camera changed. Try again."))
            }
            let path = self.dir.join("positions").join(format!("{camera}_{number}.jpg"));
            fs::create_dir_all(path.parent().unwrap()).and_then(|_| fs::write(&path, data)).map_err(|_| other("The picture could not be saved."))?;
            return Ok(json!({"pictures": self.position_pictures()}));
        }
        let _one = self.settings.lock().unwrap_or_else(|e| e.into_inner());
        let name = b["name"].as_str().unwrap_or("");
        let session = Session::new(&host, &password, cloud::SETTINGS)?;
        let deleted = |n| self.deleted_file(n);
        let mut out = match action {
            "read" => settings::overview(&session)?,
            "set" => settings::write(&session, name, &b["value"])?,
            "do" => {
                self.motion.ignore(match name { "go" | "guard" => 10, "calibrate" | "reboot" => 60, _ => 4 });
                let out = settings::act(&session, name, &b["position"])?;
                match (name, number) {
                    ("save", Some(n)) => { let _ = fs::remove_file(deleted(n)); }
                    ("delete", Some(n)) => {
                        let mark = deleted(n);
                        fs::create_dir_all(mark.parent().unwrap()).and_then(|_| fs::write(&mark, "")).map_err(|_| other("The position could not be deleted."))?;
                        let _ = fs::remove_file(self.position_file(n as u32));
                    }
                    _ => {}
                }
                out
            }
            _ => return Err(bad("not found")),
        };
        if let Some(p) = out.get_mut("positions") { hide_deleted(p, deleted) }
        if action == "read" || matches!(name, "save" | "delete") { out.insert("position_pictures".into(), self.position_pictures()); }
        Ok(Value::Object(out))
    }

    fn audio(&self, action: &str, q: &Request, r: &mut Reply) -> Io {
        let token = q.header("x-talk-token");
        let result = match action {
            "check" => self.place().and_then(|(h, p)| crate::v380::Talk::new(&h, &p, Mode::Check)).map(|t| json!({"codec": t.codec, "v380": true})),
            "start" => {
                self.hush();
                let mode = if q.header("x-camviewer-mode") == "alarm" { Mode::Alarm } else { Mode::Speak };
                self.place().and_then(|(h, p)| {
                    let sound=if mode==Mode::Alarm{self.alarm_samples()?}else{None};
                    self.speaker.start(&h,&p,mode,sound)
                }).map(|(token, codec)| json!({"token": token, "codec": codec}))
            }
            "send" => self.speaker.push(token, &q.body).map(|_| json!({"ok": true})),
            "stop" => { self.speaker.stop(token); Ok(json!({"ok": true})) }
            "listen" => match self.live.listen() {
                Ok(sound) => {
                    r.head(200, &[("Content-Type", "application/octet-stream"), ("Cache-Control", "no-store")])?;
                    while let Ok(data) = sound.recv_timeout(Duration::from_secs(10)) { r.write(&data)? }
                    return Ok(());
                }
                Err(e) => Err(e),
            },
            _ => Err(bad("Unknown audio action.")),
        };
        self.answer(r, result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn clip_names() {
        for (name, id) in [("rec_2026-12-22_00-55-55.mp4", "main"), ("rec_2026-12-22_00-55-55_059122.mp4", "main"),
                ("motion_2026-12-22_00-55-55_059122_0a1b2c3d.mp4", "0a1b2c3d"), ("rec_2026-12-22_00-55-55_0a1b2c3d.mp4", "0a1b2c3d")] {
            assert_eq!(parse_clip(name), Some(id), "{name}");
        }
        for name in ["", "../config.json", "rec_2026-12-22_00-55-55.part.mp4", "rec_2026-12-22_00-55-55_05912.mp4", "rec_2026-12-22_00-55-55_059122_x.mp4", "rec_é.mp4", "rec_2026-12-22_00-55-55_ééé_.mp4"] {
            assert_eq!(parse_clip(name), None, "{name}");
        }
    }
    fn ask(port: &str, text: &str) -> (u16, String) {
        let mut s = std::net::TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
        s.write_all(text.as_bytes()).unwrap();
        let mut out = vec![];
        let _ = s.read_to_end(&mut out);
        let out = String::from_utf8_lossy(&out).into_owned();
        (out.split(' ').nth(1).unwrap().parse().unwrap(), out)
    }
    #[test]
    fn server_is_private_and_works() {
        let dir = std::env::temp_dir().join(format!("camviewer-{}", hex(&random::<6>())));
        fs::create_dir_all(dir.join("recordings")).unwrap();
        fs::write(dir.join("recordings/rec_2026-01-01_10-00-00.mp4"), b"0123456789").unwrap();
        // Signed in to V380 with two cameras, one of them the camera saved here. Nothing answers on port 1.
        unsafe { std::env::set_var("CAMVIEWER_V380", "1") }
        let device = |id: u32, name: &str| json!({"id": id, "name": name, "model": "", "key": b64(&[5; 32])});
        fs::write(dir.join("v380.json"), json!({"on": false, "account": "a", "token": "t", "devices": [device(77, "Yard"), device(78, "Hall")], "chosen": {"main": 77}}).to_string()).unwrap();
        let (app, address) = App::start(&dir).unwrap();
        let (port, key) = address.strip_prefix("http://127.0.0.1:").unwrap().split_once("/?key=").unwrap();
        let host = format!("Host: 127.0.0.1:{port}\r\n");
        let cookie = format!("{host}Cookie: camviewer={key}\r\n");
        assert_eq!(ask(port, &format!("GET / HTTP/1.1\r\n{host}\r\n")).0, 403);
        assert_eq!(ask(port, &format!("GET /?key=wrong HTTP/1.1\r\n{host}\r\n")).0, 403);
        assert_eq!(ask(port, &format!("GET /?key={key} HTTP/1.1\r\n{host}\r\n")).0, 303);
        assert_eq!(ask(port, &format!("GET /?key={key} HTTP/1.1\r\nHost: evil.example\r\n\r\n")).0, 403);
        assert_eq!(ask(port, &format!("GET / HTTP/1.1\r\n{cookie}\r\n")).0, 200);
        let post = |path: &str, extra: &str, body: &str| ask(port, &format!("POST {path} HTTP/1.1\r\n{cookie}{extra}Content-Length: {}\r\n\r\n{body}", body.len()));
        assert_eq!(post("/api/motion", "Origin: http://127.0.0.1:1\r\n", "{}").0, 403);
        let page = || ask(port, &format!("GET / HTTP/1.1\r\n{cookie}\r\n")).1;
        assert!(page().contains("for=\"volume\">65%</output>"));
        for n in [100, 32, 0] {
            assert_eq!(post("/api/local-volume", "", &json!({"value":n}).to_string()).0, 200);
            let html = page();
            assert!(html.contains(&format!("for=\"volume\">{n}%</output>")));
            assert!(html.contains(&format!("autocomplete=\"off\" value=\"{n}\"")));
            let saved: Value = serde_json::from_slice(&fs::read(dir.join("config.json")).unwrap()).unwrap();
            assert_eq!(saved["local_volume"], n);
            assert!(saved.get("volume").is_none());
        }
        for value in [json!(-1), json!(101), json!(0.5), json!("75"), Value::Null, json!(false)] {
            assert_eq!(post("/api/local-volume", "", &json!({"value":value}).to_string()).0, 400);
        }
        assert!(page().contains("for=\"volume\">0%</output>"));
        let clip="rec_2026-01-01_10-00-00.mp4";
        assert!(app.alarm_samples().unwrap().is_none());
        assert_eq!(post("/api/sirens/select","",r#"{"camera":"other","id":"sweep"}"#).0,400);
        assert_eq!(post("/api/sirens/select","",r#"{"camera":"main","id":"sweep"}"#).0,200);
        assert_eq!(app.siren_library()["selected"],"sweep");
        assert!(app.alarm_samples().unwrap().unwrap().len()>8000);
        let id=sirens::save(&dir,&json!({"name":"Hello","pcm":b64(&[1;8000])})).unwrap();
        let voice=json!({"camera":"main","id":id}).to_string();
        assert_eq!(post("/api/sirens/select","",&voice).0,200);
        assert_eq!(post("/api/sirens/delete","",&voice).0,400);
        assert_eq!(post("/api/sirens/select","",r#"{"camera":"main","id":"camera"}"#).0,200);
        assert_eq!(post("/api/sirens/delete","",&voice).0,200);
        assert!(app.alarm_samples().unwrap().is_none());
        assert!(link::Home::library(&*app,clip).is_err());
        assert_eq!(post("/api/analytics","",r#"{"id":"wrong","options":{}}"#).0,400);
        assert_eq!(post("/api/analytics","",r#"{"id":"main","options":{"line":[0,0,0,0]}}"#).0,400);
        assert_eq!(post("/api/analytics","",r#"{"id":"main","options":{"parking":true,"zone":[0.6,0,0.5,1]}}"#).0,400);
        assert_eq!(post("/api/analytics","",r#"{"id":"main","options":{"missing":0}}"#).0,400);
        assert_eq!(post("/api/analytics","",r#"{"id":"main","options":{"parking":true,"labels":true}}"#).0,200);
        assert!(app.motion.status.lock().unwrap().options.parking);
        assert!(app.motion.status.lock().unwrap().options.labels);
        assert_eq!(post("/api/analytics","",r#"{"id":"main","sharing":true,"audio":true,"options":{"dwell":15,"vehicles":true}}"#).0,200);
        assert!(app.motion.status.lock().unwrap().options.vehicles);
        assert!(app.live.record_audio.load(Ordering::Relaxed));
        assert_eq!(link::Home::library(&*app,clip).unwrap().0,10);
        assert!(link::Home::library(&*app,"../config.json").is_err());
        assert!(link::Home::library(&*app,"motion_2026-01-01_10-00-00.mp4").is_err());
        assert_eq!(post("/api/analytics","",r#"{"id":"main","sharing":false,"audio":false,"options":{}}"#).0,200);
        assert!(link::Home::library(&*app,clip).is_err());
        assert_eq!(post("/api/protect","",&json!({"name":clip,"protected":true}).to_string()).0,200);
        assert_eq!(app.clips()["clips"][0]["protected"],true);
        assert_eq!(post("/api/protect","",&json!({"name":clip,"protected":false}).to_string()).0,200);
        // People only brings motion clips with it, and stays remembered when those are turned off.
        for (ask, on, people) in [("{}", false, false), (r#"{"people":true}"#, true, true), (r#"{"on":false}"#, false, true), (r#"{"on":true}"#, true, true), (r#"{"people":false}"#, true, false), (r#"{"on":false}"#, false, false)] {
            assert_eq!(post("/api/motion", "", ask).0, 200);
            let c = app.config();
            assert_eq!((&c["motion_clips"], &c["motion_people"]), (&json!(on), &json!(people)), "{ask}");
            let m = app.motion.status.lock().unwrap();
            assert_eq!((m.on, m.people), (on, people), "{ask}");
        }
        assert_eq!(post("/api/motion", "", r#"{"siren":true,"highlight":true}"#).0, 200);
        let flags = || { let m = app.motion.status.lock().unwrap(); (m.on, m.siren, m.highlight) };
        assert_eq!(flags(), (false, true, true));
        app.set_active(false);
        assert_eq!(flags(), (false, false, false), "nothing sounds or looks while the app rests");
        app.set_active(true);
        assert_eq!(flags(), (false, true, true));
        assert!(ask(port, &format!("GET /api/people HTTP/1.1\r\n{cookie}\r\n")).1.contains(r#""people":[]"#));
        assert_eq!((post("/api/siren", "", "{}").0, post("/api/motion", "", r#"{"siren":false,"highlight":false}"#).0), (200, 200));
        assert_eq!(post("/api/config", "", r#"{"name":" Door ","user":"admin","password":"secret-x","onvif_port":8899}"#).0, 200);
        let (_, shown) = ask(port, &format!("GET /api/config HTTP/1.1\r\n{cookie}\r\n"));
        assert!(shown.contains("\"Door\"") && shown.contains(HIDDEN) && !shown.contains("secret-x"));
        assert_eq!(post("/api/config", "", r#"{"password":"********"}"#).0, 200);
        assert_eq!(app.config()["password"], "secret-x");
        for bad in [r#"{"onvif_port":"x"}"#, r#"{"rtsp_url":"http://a/"}"#, r#"{"ip":"a/b"}"#, "{"] { assert_eq!(post("/api/config", "", bad).0, 400, "{bad}"); }
        let clip = |name: &str, extra: &str| ask(port, &format!("GET /api/clip?name={name} HTTP/1.1\r\n{cookie}{extra}\r\n"));
        assert!(clip("rec_2026-01-01_10-00-00.mp4", "").1.ends_with("0123456789"));
        let part = clip("rec_2026-01-01_10-00-00.mp4", "Range: bytes=2-4\r\n");
        assert!(part.0 == 206 && part.1.ends_with("\r\n\r\n234") && part.1.contains("bytes 2-4/10"));
        assert!(clip("rec_2026-01-01_10-00-00.mp4", "Range: bytes=-3\r\n").1.ends_with("\r\n\r\n789"));
        assert_eq!(clip("rec_2026-01-01_10-00-00.mp4", "Range: bytes=99-\r\n").0, 416);
        assert_eq!(clip("..%2Fconfig.json", "").0, 404);
        assert_eq!(post("/api/camera/read", "", "{}").0, 400);
        assert_eq!(ask(port, &format!("GET /api/status HTTP/1.1\r\n{cookie}\r\n")).0, 200);
        // Two cameras: add, switch back, remove.
        app.command("/api/config", &json!({"ip": "192.0.2.1", "rtsp_url": "rtsp://127.0.0.1:1/x"})).unwrap();
        app.command("/api/config", &json!({"add": true, "name": "Two", "rtsp_url": "rtsp://127.0.0.1:1/y"})).unwrap();
        let c = app.config().clone();
        assert_eq!((&c["name"], &c["others"][0]["name"]), (&json!("Two"), &json!("Door")));
        // The grid: the camera in view and an extra connection for the other. It ends when the cameras change.
        assert_eq!(app.tiles().iter().map(|t| (t.name.as_str(), t.source.is_none())).collect::<Vec<_>>(), [("Door", false), ("Two", true)]);
        let mut grid = std::net::TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
        grid.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        grid.write_all(format!("GET /api/grid HTTP/1.1\r\n{cookie}\r\n").as_bytes()).unwrap();
        let mut seen = vec![];
        while !String::from_utf8_lossy(&seen).contains("Cannot") {
            let mut part = [0; 4096];
            let n = grid.read(&mut part).unwrap();
            assert!(n > 0);
            seen.extend(&part[..n]);
        }
        assert!(String::from_utf8_lossy(&seen).contains(r#""name":"Door","v380":false,"active":false"#) && app.extras.lock().unwrap().len() == 1);
        app.command("/api/reconnect", &json!({})).unwrap();
        let mut rest = vec![];
        grid.read_to_end(&mut rest).unwrap();
        // Staying in the background is a setting of the window, and is on until turned off.
        assert!(app.background()["background"].is_null() && app.command("/api/app", &json!({"keep_running": false})).is_err());
        app.desktop(|_| Ok(()));
        assert!(app.keeps_running() && app.background()["background"]["start_with_windows"] == true);
        assert_eq!(app.pip_place(), None);
        app.keep_pip_place([-1200, 40, 640, 360]);
        assert_eq!(app.pip_place(), Some([-1200, 40, 640, 360]));
        assert!(fs::read_to_string(app.dir.join("config.json")).unwrap().contains("pip_place"));
        for odd in [json!([1, 2, 3]), json!([0, 0, 0, 0]), json!("x"), json!([0, 0, 5_000_000_000u64, 9])] {
            app.config().insert("pip_place".into(), odd);
            assert_eq!(app.pip_place(), None);
        }
        assert!(!app.pip_on_minimize());
        app.command("/api/app", &json!({"pip_on_minimize":true})).unwrap();
        assert!(app.pip_on_minimize());
        assert_eq!(app.background()["background"]["pip_on_minimize"], true);
        assert!(!app.pip_on_cover());
        app.command("/api/app", &json!({"pip_on_cover":true})).unwrap();
        app.command("/api/app", &json!({"pip_on_minimize":false})).unwrap();
        assert!(!app.pip_on_minimize() && app.pip_on_cover());
        assert_eq!(app.background()["background"]["pip_on_cover"], true);
        app.command("/api/app", &json!({"pip_on_cover":false})).unwrap();
        assert!(!app.pip_on_minimize() && !app.pip_on_cover());
        // Settings from the time of the single switch: it stood for both.
        app.config().remove("pip_on_cover");
        app.config().insert("pip_on_minimize".into(), json!(true));
        assert!(app.pip_on_minimize() && app.pip_on_cover());
        app.command("/api/app", &json!({"pip_on_minimize":false})).unwrap();
        assert!(!app.pip_on_minimize() && app.pip_on_cover());
        app.command("/api/app", &json!({"pip_on_cover":false})).unwrap();
        app.command("/api/app", &json!({"keep_running": false, "start_with_windows": false})).unwrap();
        assert!(!app.keeps_running() && app.background()["background"]["start_with_windows"] == false);
        assert!(app.window_closed() && !app.window_closed());
        app.command("/api/cameras/select", &json!({"id": "main"})).unwrap();
        let c = app.config().clone();
        assert_eq!(c["local_volume"], 0);
        assert_eq!((&c["name"], &c["password"]), (&json!("Door"), &json!("secret-x")));
        let id = c["others"][0]["id"].clone();
        app.command("/api/cameras/remove", &json!({"id": id})).unwrap();
        assert_eq!(app.config()["others"], json!([]));
        // Removing the camera in view brings back the other one. Nothing of the last one stays in the file.
        let before = app.config().clone();
        app.command("/api/config", &json!({"add": true, "name": "Three", "password": "secret-y", "rtsp_url": "rtsp://127.0.0.1:1/z"})).unwrap();
        let three = app.config()["id"].clone();
        app.command("/api/cameras/remove", &json!({"id": three})).unwrap();
        let c = app.config().clone();
        assert_eq!((&c["id"], &c["name"], &c["others"]), (&json!("main"), &json!("Door"), &json!([])));
        app.command("/api/cameras/remove", &json!({"id": "main"})).unwrap();
        let file = fs::read_to_string(dir.join("config.json")).unwrap();
        assert!(!file.contains("secret-") && !file.contains("192.0.2.1") && app.config()["id"].as_str().unwrap().len() == 8);
        {
            let mut c = app.config();
            app.save(&before).unwrap();
            *c = before;
            app.apply(&c);
            app.cloud.choose(Some(77)).unwrap();        // removing the camera forgot this too
        }
        // Servers: the usual way first, then V380 with its own camera list.
        let get = |path: &str| -> Value { serde_json::from_str(ask(port, &format!("GET {path} HTTP/1.1\r\n{cookie}\r\n")).1.split_once("\r\n\r\n").unwrap().1).unwrap() };
        assert_eq!(get("/api/status")["server"], "local");
        assert!(app.command("/api/server", &json!({"to": "home"})).is_err() && app.command("/api/server", &json!({"to": "x"})).is_err());
        assert_eq!(app.command("/api/server", &json!({"to": "v380"})).unwrap()["picked"], true);
        assert_eq!((&get("/api/status")["server"], &get("/api/status")["camera"]), (&json!("v380"), &json!({"id": "main", "name": "Yard"})));
        app.command("/api/cameras/select", &json!({"id": 78})).unwrap();
        assert!(app.command("/api/cameras/select", &json!({"id": 79})).is_err());
        let list = get("/api/cameras");
        assert_eq!((&list["cameras"][0]["cover"], &list["cameras"][1]["cover"], &list["cameras"][1]["active"]), (&json!("main"), &json!("0000004e"), &json!(true)));
        assert_eq!(get("/api/status")["camera"], json!({"id": "0000004e", "name": "Hall"}));
        assert!(app.camera().is_err() && crate::cloud::forced().is_some());
        assert_eq!(serde_json::from_slice::<Value>(&fs::read(dir.join("config.json")).unwrap()).unwrap()["server"], "v380");
        // The camera saved here is untouched, and comes back.
        app.command("/api/server", &json!({"to": "local"})).unwrap();
        assert!(crate::cloud::forced().is_none() && get("/api/status")["camera"] == json!({"id": "main", "name": "Door"}));
        // Signing out of V380 ends its use.
        app.command("/api/server", &json!({"to": "v380"})).unwrap();
        app.command("/api/v380/sign-out", &json!({})).unwrap();
        assert!(crate::cloud::forced().is_none() && get("/api/status")["server"] == "local");
        app.close();
        let _ = fs::remove_dir_all(dir);
    }
    #[test]
    fn deleted_positions_stay_hidden() {
        let dir = std::env::temp_dir().join(format!("camviewer-deleted-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mark = |n: u64| dir.join(format!("main_{n}.deleted"));
        let after = |list: Value| { let mut p = json!({"pos_mark_cnt": 9, "pos_mark_details": list}); hide_deleted(&mut p, mark); p };
        fs::write(mark(1), "").unwrap();
        assert_eq!(after(json!([0, 1])), json!({"pos_mark_cnt": 1, "pos_mark_details": [0]}));
        assert!(mark(1).exists());
        after(json!([0]));                                     // the camera let go of it, so a new one there counts
        assert_eq!(after(json!([0, 1]))["pos_mark_cnt"], 2);
        let mut odd = json!({});
        hide_deleted(&mut odd, mark);
        fs::remove_dir_all(dir).unwrap();
    }
}
