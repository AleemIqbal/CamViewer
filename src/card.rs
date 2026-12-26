//! Recordings on the camera's own memory card, over V380's protocol: what is there on a day, and the video itself.
//! This only reads. Nothing here can change or delete what is on the card.
use crate::mp4::{Sorter, Writer};
use crate::rtsp::Audio;
use crate::util::*;
use crate::v380::*;
use chrono::{Local, LocalResult, NaiveDate, TimeZone};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const LIST: u32 = 0x30220;
const PLAY: u32 = 0x30222;
const MEDIA: u64 = 0x30224;
/// What a relay is told a connection is for.
pub const SEARCH: u8 = 3;
pub const REPLAY: u8 = 4;
const EMPTY: i64 = 1111;
const BUSY: i64 = 1109;
/// The camera sends this many frames, then waits to be asked for more.
const FRAMES: u32 = 100;
const TIME_ID: u64 = 1;
/// All-day recordings are long. In parts of this many seconds one is quick to fetch.
const PART: u64 = 300;
/// How many fetched parts stay on this device.
const KEEP: usize = 10;
const LARGEST: u64 = 600 << 20;

/// Part of a recording: card_<camera>_<start of the recording, ms>_<seconds into it>_<seconds long>_<kind>.mp4
#[derive(Clone, Debug, PartialEq)]
pub struct Clip { pub camera: String, pub start: u64, pub from: u64, pub seconds: u64, pub kind: u64 }
impl Clip {
    pub fn parse(name: &str) -> Option<Clip> {
        let p: Vec<&str> = name.strip_prefix("card_")?.strip_suffix(".mp4")?.split('_').collect();
        let [camera, start, from, seconds, kind] = p[..] else { return None };
        let n = |t: &str| t.parse::<u64>().ok();
        let clip = Clip { camera: camera.into(), start: n(start)?, from: n(from)?, seconds: n(seconds)?, kind: n(kind)? };
        let known = camera == "main" || camera.len() == 8 && camera.bytes().all(|b| b.is_ascii_hexdigit());
        // Written the same way back, so a name is never a path.
        (known && clip.name() == name && clip.start < 1 << 43 && clip.from < 86_400 && (1..=PART + 60).contains(&clip.seconds) && clip.kind < 16).then_some(clip)
    }
    pub fn name(&self) -> String { format!("card_{}_{}_{}_{}_{}.mp4", self.camera, self.start, self.from, self.seconds, self.kind) }
    fn at(&self) -> u64 { self.start + self.from * 1000 }
    /// The name of a copy among this device's own recordings.
    pub fn saved_as(&self) -> String {
        let when = Local.timestamp_millis_opt(self.at() as i64).single().unwrap_or_default().format("%Y-%m-%d_%H-%M-%S");
        if self.camera == "main" { format!("rec_{when}.mp4") } else { format!("rec_{when}_{}.mp4", self.camera) }
    }
}
/// A recording in parts, without a last one of a few seconds.
fn parts(camera: &str, start: u64, length: u64, kind: u64) -> Vec<Clip> {
    let total = length.div_ceil(1000).clamp(1, 86_400);
    let count = ((total + PART - 60) / PART).max(1);
    (0..count).map(|i| Clip { camera: camera.into(), start, from: i * PART, seconds: if i + 1 == count { total - i * PART } else { PART }, kind }).collect()
}

fn day(text: &str) -> Res<(u64, u64)> {
    let wrong = || bad("Choose a day.");
    let first = NaiveDate::parse_from_str(text, "%Y-%m-%d").ok().filter(|_| text.len() == 10).ok_or_else(wrong)?;
    let midnight = |d: NaiveDate| (0..4).find_map(|h| match Local.from_local_datetime(&d.and_hms_opt(h, 0, 0)?) {
        LocalResult::Single(t) | LocalResult::Ambiguous(t, _) => u64::try_from(t.timestamp_millis()).ok(),
        LocalResult::None => None,           // clocks went forward at midnight
    });
    let next = first.succ_opt().and_then(midnight).ok_or_else(wrong)?;
    Ok((midnight(first).ok_or_else(wrong)?, next - 1))
}

/// Everything recorded on a day, newest first.
pub fn clips(session: &Session, camera: &str, date: &str) -> Res<Vec<Value>> {
    let (start, end) = day(date)?;
    let ident = session.send(LIST, json!({"filter": 15, "mode": 2, "start": start, "end": end}))?;
    let mut found: Vec<(u64, u64, u64)> = vec![];
    let limit = Instant::now() + Duration::from_secs(40);
    loop {
        // A long list comes in several answers.
        let m = session.wait(|m| m["id"].as_u64() == Some(ident))?;
        match m["result"]["code"].as_i64() {
            Some(OK) => {}
            Some(EMPTY) => { if found.is_empty() { why_empty(session)? } break }
            Some(BUSY) => return Err(other("The camera is busy with its memory card. Try again in a minute.")),
            code => return Err(other(format!("The camera did not give the list of its recordings (code {}).", code.unwrap_or(-1)))),
        }
        for r in m["data"]["list"].as_array().into_iter().flatten() {
            let (Some(s), Some(d)) = (r["s"].as_i64(), r["d"].as_u64()) else { continue };
            let Some(at) = start.checked_add_signed(s) else { continue };
            // One that began the evening before belongs to that day.
            if d > 0 && (start..=end).contains(&at) { found.push((at, d, r["t"].as_u64().unwrap_or(1))) }
        }
        if m["data"]["flag"].as_i64().unwrap_or(0) == 0 { break }
        if Instant::now() > limit || found.len() > 50_000 { return Err(other("The camera's list of recordings did not end. Try again.")) }
    }
    found.sort_unstable();
    found.dedup();
    let mut all: Vec<Clip> = found.into_iter().flat_map(|(s, d, k)| parts(camera, s, d, k)).filter(|c| Clip::parse(&c.name()).is_some()).collect();
    all.sort_by_key(|c| std::cmp::Reverse(c.at()));
    Ok(all.iter().map(|c| json!({"name": c.name(), "seconds": c.seconds, "kind": match c.kind { 2 => "Alarm", 8 => "Time lapse", _ => "Recorded" }})).collect())
}
/// An empty day is normal, unless the camera says something is wrong with the card.
fn why_empty(session: &Session) -> Res<()> {
    let state = crate::settings::read(session, &["sd_status"]).ok().and_then(|v| v.get("sd_status").and_then(|s| s.as_u64().or_else(|| s.as_str()?.parse().ok())));
    Err(other(match state {
        Some(5) => "This camera says it has no memory card. If there is one, take it out and put it back in, then restart the camera.",
        Some(2) => "This camera reports an error with its memory card.",
        Some(4) => "This camera is formatting its memory card.",
        Some(8) => "This camera says its memory card has to be formatted before it can record. Formatting erases the card.",
        _ => return Ok(()),
    }))
}

struct Job { name: String, stop: AtomicBool, percent: AtomicU32 }
pub struct Card { folder: PathBuf, job: Mutex<Option<Arc<Job>>>, one: Mutex<()> }
impl Card {
    pub fn new(dir: &Path) -> Card {
        let folder = dir.join("card-videos");
        // What was left unfinished when the app closed.
        for f in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            if f.path().extension().is_some_and(|e| e != "mp4") { let _ = std::fs::remove_file(f.path()); }
        }
        Card { folder, job: Default::default(), one: Default::default() }
    }
    fn job(&self) -> std::sync::MutexGuard<'_, Option<Arc<Job>>> { self.job.lock().unwrap_or_else(|e| e.into_inner()) }
    /// How much of the part being fetched is here, in percent.
    pub fn progress(&self, name: &str) -> u32 { self.job().as_ref().filter(|j| j.name == name).map_or(0, |j| j.percent.load(Ordering::Relaxed)) }
    pub fn have(&self, name: &str) -> Option<PathBuf> { Clip::parse(name).map(|_| self.folder.join(name)).filter(|p| p.is_file()) }
    /// The part as a file on this device, fetched the first time. The camera plays one at a time, so a newer wish ends an older one.
    pub fn video(&self, name: &str, open: impl Fn() -> Res<Line>) -> Res<PathBuf> {
        let clip = Clip::parse(name).ok_or_else(|| bad("Recording unavailable."))?;
        if let Some(path) = self.have(name) { return Ok(path) }
        let job = {
            let mut now = self.job();
            match now.as_ref() {
                Some(j) if j.name == name && !j.stop.load(Ordering::Relaxed) => j.clone(),
                before => {
                    if let Some(j) = before { j.stop.store(true, Ordering::Relaxed) }
                    now.insert(Arc::new(Job { name: name.into(), stop: false.into(), percent: 0.into() })).clone()
                }
            }
        };
        let _one = self.one.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(path) = self.have(name) { return Ok(path) }
        let result = fetch(&clip, &self.folder, &job, open);
        {
            let mut now = self.job();
            if now.as_ref().is_some_and(|j| Arc::ptr_eq(j, &job)) { *now = None }
        }
        let path = result?;
        let mut all: Vec<_> = std::fs::read_dir(&self.folder).into_iter().flatten().flatten()
            .filter(|f| f.file_name().to_str().is_some_and(|n| Clip::parse(n).is_some()))
            .filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path()))).collect();
        all.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, old) in all.into_iter().skip(KEEP) { if old != path { let _ = std::fs::remove_file(old); } }
        Ok(path)
    }
}

enum Ended { Done(PathBuf), Elsewhere }
fn fetch(clip: &Clip, folder: &Path, job: &Job, open: impl Fn() -> Res<Line>) -> Res<PathBuf> {
    // V380's app names the start in the phone's own time and the position in real time. Cameras differ in what they
    // make of that, so the plain times go first, and what arrives has to be from the right moment.
    let shift = Local.timestamp_millis_opt(clip.at() as i64).single().map_or(0, |t| t.offset().local_minus_utc() as i64 * 1000);
    let mut ways = vec![(0, 0), (shift, 0), (shift, shift)];
    ways.dedup();
    let mut last = other("The camera sent no video for this recording.");
    for (a, b) in ways {
        if job.stop.load(Ordering::Relaxed) { break }
        let Line { mut sock, peer } = open()?;
        let (sts, pts) = (clip.start.saturating_add_signed(a), clip.at().saturating_add_signed(b));
        let result = receive_clip(&mut sock, &peer, clip, sts, pts, folder, job);
        let _ = write_message(&mut sock, &peer, PLAY, json!({"sts": sts, "pts": 0, "time_id": TIME_ID, "rtype": clip.kind}), 0);
        peer.leave(&mut sock);
        match result { Ok(Ended::Done(path)) => return Ok(path), Ok(Ended::Elsewhere) => {} Err(e) => { if e.kind != Kind::Bad { return Err(e) } last = other(e.text) } }
    }
    Err(if job.stop.load(Ordering::Relaxed) { other("Another recording was chosen.") } else { last })
}
/// A failure of kind Bad means the camera did not accept these times.
fn receive_clip(sock: &mut std::net::TcpStream, peer: &Peer, clip: &Clip, sts: u64, pts: u64, folder: &Path, job: &Job) -> Res<Ended> {
    sock.set_read_timeout(Some(Duration::from_secs(8)))?;
    let ident = write_message(sock, peer, PLAY, json!({"sts": sts, "pts": pts + 1, "time_id": TIME_ID, "frames": FRAMES, "speed": 10, "mode": 2,
        "video": 1, "audio": 1, "rtype": clip.kind}), 0)?;
    let failed = |_| other("The video could not be stored on this device. Check its free space.");
    let stem = clip.name().trim_end_matches(".mp4").to_string();
    let length = clip.seconds * 1000;
    let (mut writer, mut sorter, mut sound): (Option<Writer>, _, _) = (None, Sorter::default(), None);
    // The picture that waits for the next one, which tells how long it lasts.
    let mut held: Option<(Vec<u8>, bool, u64)> = None;
    let (mut first, mut passed, mut bytes, mut count, mut asked, mut checked) = (None, 0, 0, 0, Instant::now(), false);
    let started = Instant::now();
    let result = loop {
        if job.stop.load(Ordering::Relaxed) { break Err(other("Another recording was chosen.")) }
        if started.elapsed() > Duration::from_secs(900) || bytes > LARGEST { break Err(other("This recording takes too long to fetch.")) }
        let received = match receive_any(sock, &peer.key) {
            Ok(r) => r,
            // Not every camera says when a recording ends.
            Err(_) if passed + 10_000 >= length || passed * 10 >= length * 9 => break Ok(()),
            Err(e) if first.is_none() => break Err(Fail::new(Kind::Bad, format!("The camera sent no video for this recording. {}", e.text))),
            Err(e) => break Err(other(format!("The camera stopped sending the recording. {}", e.text))),
        };
        let media = match received {
            Received::Other => continue,
            Received::Media(data, sealed) => match open_media(data, &peer.key, sealed) { Some(m) => m, None => break Err(other("The camera sent damaged video.")) },
            Received::Message(m) => {
                let number = |v: &Value| v.as_u64().or_else(|| v.as_str()?.parse().ok());
                match m["method_id"].as_u64() {
                    Some(NETCHECK) => if let Some(sent) = m["params"].get("tms1") {
                        write_message(sock, peer, NETCHECK as u32, json!({"flag": 2, "tms1": sent, "decode_tms": 0}), 0)?;
                    }
                    Some(MEDIA) => match number(&m["params"]["info_id"]) {
                        Some(1) => {
                            let a = &m["params"]["info"]["aattr"];
                            sound = sound_format(number(&a["codec"]), number(&a["samplerate"]), number(&a["chns"]));
                        }
                        Some(3) if first.is_none() => break Err(bad("The camera sent no video for this recording.")),
                        Some(3) => break Ok(()),
                        // It is waiting for us.
                        Some(4) if asked.elapsed() > Duration::from_millis(500) => {
                            (count, asked) = (0, Instant::now());
                            write_message(sock, peer, PLAY, json!({"frames": FRAMES}), 0)?;
                        }
                        _ => {}
                    },
                    _ => match m["result"]["code"].as_i64() {
                        Some(BUSY) => break Err(other("The camera is already playing a recording for someone. Try again in a minute.")),
                        Some(c) if c != OK && m["id"].as_u64() == Some(ident) => break Err(bad(format!("The camera refused to play this recording (code {c})."))),
                        _ => {}
                    },
                }
                continue;
            }
        };
        count += 1;
        if count >= FRAMES - 10 {
            (count, asked) = (0, Instant::now());
            write_message(sock, peer, PLAY, json!({"frames": FRAMES}), 0)?;
        }
        if !checked {
            checked = true;
            // Cameras stamp frames with the time of day. Small numbers count from the start instead.
            let near = |t: u64| media.stamp + 60_000 >= t && media.stamp <= t + length + 60_000;
            if media.stamp > 1 << 38 && !near(pts) && !near(sts + clip.from * 1000) { return Ok(Ended::Elsewhere) }
        }
        bytes += media.data.len() as u64;
        if media.kind == SOUND {
            // ADTS: a 7-byte header, or 9 with a checksum, before each AAC frame.
            if let (Some(Audio::Aac { rate, channels }), [0xFF, second, ..], Some(w), Some(first)) = (&sound, &media.data[..], &mut writer, first) {
                let frame = media.data.get(if second & 1 == 1 { 7 } else { 9 }..).unwrap_or(&[]);
                if media.stamp >= first && !frame.is_empty() { w.add_sound(frame, *rate, *channels, media.stamp - first).map_err(failed)? }
            }
            continue;
        }
        let units = nals(&media.data);
        let sorted = sorter.sort(&units);
        if sorted.picture.is_empty() { continue }
        if writer.is_none() {
            let Some(p) = sorted.params.filter(|_| sorted.key) else { continue };
            writer = Some(Writer::new(folder, &stem, p).map_err(failed)?);
            first = Some(media.stamp);
        }
        let (Some(w), Some(start)) = (&mut writer, first) else { continue };
        let data: Vec<u8> = sorted.picture.iter().flat_map(|n| (n.len() as u32).to_be_bytes().into_iter().chain(n.iter().copied())).collect();
        if let Some((before, key, stamp)) = held.replace((data, sorted.key, media.stamp)) {
            // Time lapse has pictures seconds apart. Hours apart is a clock that jumped.
            let gap = media.stamp.saturating_sub(stamp).clamp(1, 60_000);
            w.add(&before, gap as u32 * 90, key).map_err(failed)?;
        }
        passed = media.stamp.saturating_sub(start);
        job.percent.store((passed * 100 / length).min(99) as u32, Ordering::Relaxed);
        if passed >= length { break Ok(()) }
    };
    let (w, done) = match (writer, result) {
        (Some(w), Ok(())) => (w, held),
        (w, result) => { if let Some(w) = w { w.discard() } return Err(result.err().unwrap_or_else(|| other("The camera sent no video for this recording."))) }
    };
    let mut w = w;
    if let Some((data, key, _)) = done { w.add(&data, 6000, key).map_err(failed)? }
    Ok(Ended::Done(w.finish().map_err(failed)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    /// What is on the card of the user's own camera, and its shortest part of the last days as a file. It only reads.
    /// cargo test --lib real_card -- --ignored --nocapture
    #[test]
    #[ignore = "needs a camera"]
    fn real_card() {
        let c: Value = serde_json::from_slice(&std::fs::read("../config.json").unwrap()).unwrap();
        let password = ["lan_password", "password"].iter().filter_map(|k| c[*k].as_str()).find(|p| !p.is_empty()).unwrap_or("");
        let host = c["ip"].as_str().unwrap();
        let mut all = vec![];
        for back in 0..3 {
            let day = (Local::now() - chrono::Duration::days(back)).format("%Y-%m-%d").to_string();
            match Session::new(host, password, SEARCH).and_then(|s| clips(&s, "main", &day)) {
                Ok(list) => { println!("{day}: {} parts", list.len()); all.extend(list) }
                Err(e) => println!("{day}: {}", e.text),
            }
        }
        let Some(one) = all.iter().min_by_key(|c| c["seconds"].as_u64()) else { return };
        let dir = std::env::temp_dir().join(format!("camviewer-card-{}", hex(&random::<6>())));
        let start = Instant::now();
        let result = Card::new(&dir).video(one["name"].as_str().unwrap(), || Line::open(host, password, REPLAY));
        println!("{one}: {:?} after {:.1} s", result.map(|p| std::fs::metadata(p).unwrap().len()).map_err(|e| e.text), start.elapsed().as_secs_f64());
        let _ = std::fs::remove_dir_all(dir);
    }
    #[test]
    fn names_and_parts() {
        let c = Clip { camera: "0000004e".into(), start: 1_766_700_000_000, from: 300, seconds: 300, kind: 1 };
        assert_eq!((c.name().as_str(), Clip::parse(&c.name())), ("card_0000004e_1766700000000_300_300_1.mp4", Some(c.clone())));
        assert!(c.saved_as().ends_with("_0000004e.mp4") && c.saved_as().starts_with("rec_2025-12-2"));
        for wrong in ["card_.._1_0_5_1.mp4", "card_main_1_0_0_1.mp4", "card_main_01_0_5_1.mp4", "card_main_1_0_5_1_1.mp4", "card_main_1_0_5.mp4", "card_/etc/pas_1_0_5_1.mp4", "card_main_1_0_9999_1.mp4"] { assert!(Clip::parse(wrong).is_none(), "{wrong}") }
        let long = |ms| parts("main", 0, ms, 1).iter().map(|c| (c.from, c.seconds)).collect::<Vec<_>>();
        assert_eq!((long(400), long(300_000), long(330_000), long(905_000)), (vec![(0, 1)], vec![(0, 300)], vec![(0, 330)], vec![(0, 300), (300, 300), (600, 305)]));
        assert_eq!(long(3_600_000).iter().map(|p| p.1).sum::<u64>(), 3600);
        let (a, b) = day("2026-12-26").unwrap();
        assert_eq!(b - a, 86_399_999);
        assert!(day("26-12-2026").is_err() && day("x").is_err());
    }
}
