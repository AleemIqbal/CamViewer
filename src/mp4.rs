//! MP4 without re-encoding: live fragments for the page, and finished recordings.
use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub const SCALE: u32 = 90_000;
pub const PART: &str = ".part.mp4";

fn bx(name: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let size = 8 + parts.iter().map(|p| p.len()).sum::<usize>();
    let mut out = (size as u32).to_be_bytes().to_vec();
    out.extend(name);
    for p in parts { out.extend(*p) }
    out
}
fn w32(v: &[u32]) -> Vec<u8> { v.iter().flat_map(|v| v.to_be_bytes()).collect() }
const MATRIX: [u32; 9] = [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x4000_0000];

struct Bits { data: Vec<u8>, at: usize }
impl Bits {
    fn bit(&mut self) -> Option<u32> {
        let b = self.data.get(self.at / 8)? >> (7 - self.at % 8) & 1;
        self.at += 1;
        Some(b as u32)
    }
    fn bits(&mut self, n: u32) -> Option<u32> { let mut v = 0; for _ in 0..n { v = v << 1 | self.bit()? } Some(v) }
    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.bit()? == 0 { zeros += 1; if zeros > 31 { return None } }
        Some((1u32 << zeros) - 1 + self.bits(zeros)?)
    }
    fn se(&mut self) -> Option<i32> { let v = self.ue()? as i64; Some((if v % 2 == 1 { (v + 1) / 2 } else { -v / 2 }) as i32) }
}

/// The bytes without those that only keep start codes out of the data.
fn plain(sps: &[u8]) -> Vec<u8> {
    let mut data = Vec::with_capacity(sps.len());
    for (i, &b) in sps.iter().enumerate() {
        if i >= 2 && b == 3 && sps[i - 1] == 0 && sps[i - 2] == 0 { continue }
        data.push(b);
    }
    data
}
/// What an H.265 sequence parameter set says about the video.
#[derive(Clone, Debug, PartialEq)]
pub struct Hevc { vps: Vec<u8>, profile: [u8; 12], layers: u8, nested: bool, chroma: u8, luma_depth: u8, chroma_depth: u8 }
fn hevc(vps: &[u8], sps: &[u8]) -> Option<(Hevc, u32, u32)> {
    let data = plain(sps);
    let profile = data.get(3..15)?.try_into().ok()?;
    let mut r = Bits { data, at: 20 };
    let (more, nested) = (r.bits(3)?, r.bit()? == 1);
    r.at = 15 * 8;
    let mut given = vec![];
    for i in 0..if more > 0 { 8 } else { 0 } { let g = (r.bit()?, r.bit()?); if i < more { given.push(g) } }
    for (profile, level) in given { r.at += (profile * 88 + level * 8) as usize }
    r.ue()?;
    let chroma = r.ue()?;
    if chroma == 3 { r.bit()?; }
    let (w, h) = (r.ue()?, r.ue()?);
    let (mut cw, mut ch) = (0u32, 0u32);
    if r.bit()? == 1 {
        cw = r.ue()?.checked_add(r.ue()?)?.checked_mul(if chroma == 1 || chroma == 2 { 2 } else { 1 })?;
        ch = r.ue()?.checked_add(r.ue()?)?.checked_mul(if chroma == 1 { 2 } else { 1 })?;
    }
    let (luma, colour) = (r.ue()?, r.ue()?);
    let (w, h) = (w.checked_sub(cw)?, h.checked_sub(ch)?);
    if chroma > 3 || luma > 8 || colour > 8 || !(16..=8192).contains(&w) || !(16..=8192).contains(&h) { return None }
    Some((Hevc { vps: vps.into(), profile, layers: more as u8 + 1, nested, chroma: chroma as u8, luma_depth: luma as u8, chroma_depth: colour as u8 }, w, h))
}

/// Picture width and height from an H.264 sequence parameter set.
pub fn size(sps: &[u8]) -> Option<(u32, u32)> {
    let data = plain(sps);
    let profile = *data.get(1)?;
    let mut r = Bits { data, at: 32 };
    r.ue()?;
    let mut chroma = 1;
    if [100, 110, 122, 244, 44, 83, 86, 118, 128].contains(&profile) {
        chroma = r.ue()?;
        if chroma == 3 { r.bit()?; }
        r.ue()?; r.ue()?; r.bit()?;
        if r.bit()? == 1 {
            for i in 0..if chroma == 3 { 12 } else { 8 } {
                if r.bit()? == 0 { continue }
                let (mut last, mut next) = (8i32, 8i32);
                for _ in 0..if i < 6 { 16 } else { 64 } {
                    if next != 0 { next = (last + r.se()? + 256) & 255 }
                    if next != 0 { last = next }
                }
            }
        }
    }
    r.ue()?;
    match r.ue()? {
        0 => { r.ue()?; }
        1 => { r.bit()?; r.se()?; r.se()?; for _ in 0..r.ue()?.min(255) { r.se()?; } }
        _ => {}
    }
    r.ue()?; r.bit()?;
    let w = (r.ue()?.checked_add(1)?).checked_mul(16)?;
    let rows = r.ue()?.checked_add(1)?;
    let field = 2 - r.bit()?;
    if field == 2 { r.bit()?; }
    r.bit()?;
    let h = rows.checked_mul(16 * field)?;
    let (mut cw, mut ch) = (0u32, 0u32);
    if r.bit()? == 1 {
        let (x, y) = (if chroma == 1 || chroma == 2 { 2 } else { 1 }, (if chroma == 1 { 2 } else { 1 }) * field);
        cw = r.ue()?.checked_add(r.ue()?)?.checked_mul(x)?;
        ch = r.ue()?.checked_add(r.ue()?)?.checked_mul(y)?;
    }
    let (w, h) = (w.checked_sub(cw)?, h.checked_sub(ch)?);
    ((16..=8192).contains(&w) && (16..=8192).contains(&h)).then_some((w, h))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Params { sps: Vec<u8>, pps: Vec<u8>, pub width: u32, pub height: u32,
    /// Only for H.265.
    hevc: Option<Hevc> }
impl Params {
    pub fn h264(sps: &[u8], pps: &[u8]) -> Option<Params> {
        size(sps).map(|(width, height)| Params { sps: sps.into(), pps: pps.into(), width, height, hevc: None })
    }
    pub fn h265(vps: &[u8], sps: &[u8], pps: &[u8]) -> Option<Params> {
        hevc(vps, sps).map(|(more, width, height)| Params { sps: sps.into(), pps: pps.into(), width, height, hevc: Some(more) })
    }
    pub fn is_h265(&self) -> bool { self.hevc.is_some() }
    /// The parameter sets, in the order decoders want them.
    pub fn sets(&self) -> Vec<&[u8]> { self.hevc.iter().map(|h| &h.vps[..]).chain([&self.sps[..], &self.pps[..]]).collect() }
    /// The name web pages know the format by.
    pub fn codec(&self) -> String {
        let Some(h) = &self.hevc else { return format!("avc1.{:02X}{:02X}{:02X}", self.sps[1], self.sps[2], self.sps[3]) };
        let p = &h.profile;
        let mut name = format!("hvc1.{}{}.{:X}.{}{}", ["", "A", "B", "C"][p[0] as usize >> 6], p[0] & 31,
            u32::from_be_bytes([p[1], p[2], p[3], p[4]]).reverse_bits(), if p[0] & 32 > 0 { 'H' } else { 'L' }, p[11]);
        for b in &p[5..11 - p[5..11].iter().rev().take_while(|b| **b == 0).count()] { name += &format!(".{b:X}") }
        name
    }
    /// How the video is described inside an MP4 file.
    fn entry(&self) -> (&'static [u8; 4], Vec<u8>) {
        let Some(h) = &self.hevc else {
            let mut c = vec![1, self.sps[1], self.sps[2], self.sps[3], 0xFF, 0xE1];
            c.extend((self.sps.len() as u16).to_be_bytes());
            c.extend(&self.sps);
            c.push(1);
            c.extend((self.pps.len() as u16).to_be_bytes());
            c.extend(&self.pps);
            return (b"avc1", bx(b"avcC", &[&c]));
        };
        let mut c = vec![1];
        c.extend(h.profile);
        c.extend([0xF0, 0, 0xFC, 0xFC | h.chroma, 0xF8 | h.luma_depth, 0xF8 | h.chroma_depth, 0, 0, h.layers << 3 | (h.nested as u8) << 2 | 3, 3]);
        for (kind, set) in [32u8, 33, 34].iter().zip(self.sets()) {
            c.extend([0x80 | kind, 0, 1]);
            c.extend((set.len() as u16).to_be_bytes());
            c.extend(set);
        }
        (b"hvc1", bx(b"hvcC", &[&c]))
    }
}

/// Sorts the units of one picture, in H.264 or H.265.
#[derive(Default)]
pub struct Sorter { hevc: bool }
pub struct Sorted { pub params: Option<Params>, pub picture: Vec<Vec<u8>>, pub key: bool }
impl Sorter {
    pub fn sort(&mut self, parts: &[&[u8]]) -> Sorted {
        // The first unit of an H.265 key picture is its VPS, a number H.264 never uses.
        match parts.first() {
            Some(n) if n[0] & 0x81 == 0 && n[0] >> 1 == 32 => self.hevc = true,
            Some(n) if matches!(n[0], 0x67 | 0x47 | 0x27) => self.hevc = false,
            _ => {}
        }
        let kind = |n: &[u8]| if self.hevc { n[0] >> 1 & 63 } else { n[0] & 31 };
        let find = |k: u8| parts.iter().find(|n| kind(n) == k);
        let params = if self.hevc { find(32).zip(find(33)).zip(find(34)).and_then(|((v, s), p)| Params::h265(v, s, p)) }
            else { find(7).zip(find(8)).and_then(|(s, p)| Params::h264(s, p)) };
        let picture: Vec<_> = parts.iter().filter(|n| if self.hevc { kind(n) <= 21 } else { matches!(kind(n), 1..=5) }).map(|n| n.to_vec()).collect();
        let key = picture.iter().any(|n| if self.hevc { kind(n) >= 16 } else { kind(n) == 5 });
        Sorted { params, picture, key }
    }
}

fn trak(p: &Params, duration: u32, tables: &[Vec<u8>]) -> Vec<u8> {
    let (w, h) = (p.width as u16, p.height as u16);
    let (name, setup) = p.entry();
    let mut entry = vec![0, 0, 0, 0, 0, 0, 0, 1];
    entry.extend([0; 16]);
    entry.extend(w.to_be_bytes());
    entry.extend(h.to_be_bytes());
    entry.extend(w32(&[0x0048_0000, 0x0048_0000, 0]));
    entry.extend([0, 1]);
    entry.extend([0; 32]);
    entry.extend([0, 0x18, 0xFF, 0xFF]);
    let stsd = bx(b"stsd", &[&w32(&[0, 1]), &bx(name, &[&entry, &setup])]);
    let stbl = bx(b"stbl", &[&stsd, &tables.concat()]);
    let dinf = bx(b"dinf", &[&bx(b"dref", &[&w32(&[0, 1]), &bx(b"url ", &[&w32(&[1])])])]);
    let minf = bx(b"minf", &[&bx(b"vmhd", &[&w32(&[1, 0, 0])]), &dinf, &stbl]);
    let hdlr = bx(b"hdlr", &[&w32(&[0, 0]), b"vide", &[0; 12], b"Video\0"]);
    let mdhd = bx(b"mdhd", &[&w32(&[0, 0, 0, SCALE, duration, 0x55C4_0000])]);
    let mut tkhd = w32(&[7, 0, 0, 1, 0, duration, 0, 0, 0, 0]);
    tkhd.extend(w32(&MATRIX));
    tkhd.extend(w32(&[p.width << 16, p.height << 16]));
    bx(b"trak", &[&bx(b"tkhd", &[&tkhd]), &bx(b"mdia", &[&mdhd, &hdlr, &minf])])
}
fn mvhd(duration: u32) -> Vec<u8> {
    let mut v = w32(&[0, 0, 0, SCALE, duration, 0x10000, 0x0100_0000, 0, 0]);
    v.extend(w32(&MATRIX));
    v.extend(w32(&[0, 0, 0, 0, 0, 0, 3]));
    bx(b"mvhd", &[&v])
}

/// Which samples there are, how long each lasts and where it is.
fn index(samples: &[Sample]) -> (u32, Vec<Vec<u8>>) {
    let n = samples.len() as u32;
    let total = samples.iter().map(|s| s.duration as u64).sum::<u64>().min(u32::MAX as u64) as u32;
    let mut stts: Vec<[u32; 2]> = vec![];
    for s in samples {
        match stts.last_mut() { Some(l) if l[1] == s.duration => l[0] += 1, _ => stts.push([1, s.duration]) }
    }
    let mut offsets = w32(&[0, n]);
    for s in samples { offsets.extend(s.at.to_be_bytes()) }
    (total, vec![
        bx(b"stts", &[&w32(&[0, stts.len() as u32]), &w32(&stts.concat())]),
        bx(b"stsc", &[&w32(&[0, 1, 1, 1, 1])]),
        bx(b"stsz", &[&w32(&[0, 0, n]), &w32(&samples.iter().map(|s| s.size).collect::<Vec<_>>())]),
        bx(b"co64", &[&offsets]),
    ])
}
// Fixed 256-sample blocks, verbatim subframe, 16 bits, mono, 8 kHz.
fn flac_frame(number:u32, samples:&[u8])->Vec<u8> {
    let mut frame=vec![0xff,0xf8,0x84,0x08];
    let bytes=match number {0..=127=>1,128..=2047=>2,2048..=65535=>3,65536..=2097151=>4,2097152..=67108863=>5,_=>6};
    if bytes==1 {frame.push(number as u8)} else {
        frame.push((0xffu8<<(8-bytes)) | (number>>(6*(bytes-1))) as u8);
        for i in (0..bytes-1).rev() {frame.push(0x80 | ((number>>(6*i)) as u8&63));}
    }
    let mut header=0u8;
    for byte in &frame {
        header^=byte;
        for _ in 0..8 {header=(header<<1)^if header&128!=0 {7}else{0}}
    }
    frame.extend([header,2]);
    for pair in samples.chunks_exact(2){frame.extend([pair[1],pair[0]]);}
    let mut check=0u16;
    for &byte in &frame {
        check^=(byte as u16)<<8;
        for _ in 0..8 {check=(check<<1)^if check&0x8000!=0 {0x8005}else{0}}
    }
    frame.extend(check.to_be_bytes());
    frame
}
fn sound_trak(s: &Sound) -> Vec<u8> {
    if s.frames.is_empty() {return vec![]}
    const RATES: [u32; 13] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];
    let Some(rate) = RATES.iter().position(|r| *r == s.rate) else { return vec![] };
    let (length, tables) = index(&s.frames);
    // AAC-LC: 5 bits kind, 4 bits rate, 4 bits channels.
    let setup = (2u16 << 11 | (rate as u16) << 7 | (s.channels as u16) << 3).to_be_bytes();
    let mut esds = vec![0, 0, 0, 0, 3, 25, 0, 2, 0, 4, 17, 0x40, 0x15, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5, 2];
    esds.extend(setup);
    esds.extend([6, 1, 2]);
    let mut entry = vec![0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, s.channels, 0, 16, 0, 0, 0, 0];
    entry.extend((s.rate << 16).to_be_bytes());
    let codec=if s.pcm.is_some() {
        // FullBox, last metadata block, STREAMINFO, 34 bytes of stream description.
        let mut info=vec![0,0,0,0,0x80,0,0,34,1,0,1,0,0,0,0,0,0,0];
        info.extend(((8000u64<<44)|(15<<36)|s.time).to_be_bytes());
        info.extend([0;16]);
        bx(b"fLaC",&[&entry,&bx(b"dfLa",&[&info])])
    }else{bx(b"mp4a", &[&entry, &bx(b"esds", &[&esds])])};
    let stsd = bx(b"stsd", &[&w32(&[0, 1]), &codec]);
    let dinf = bx(b"dinf", &[&bx(b"dref", &[&w32(&[0, 1]), &bx(b"url ", &[&w32(&[1])])])]);
    let minf = bx(b"minf", &[&bx(b"smhd", &[&w32(&[0, 0])]), &dinf, &bx(b"stbl", &[&stsd, &tables.concat()])]);
    let hdlr = bx(b"hdlr", &[&w32(&[0, 0]), b"soun", &[0; 12], b"Sound\0"]);
    let mdhd = bx(b"mdhd", &[&w32(&[0, 0, 0, s.rate, length, 0x55C4_0000])]);
    let mut tkhd = w32(&[7, 0, 0, 2, 0, (length as u64 * SCALE as u64 / s.rate as u64).min(u32::MAX as u64) as u32, 0, 0, 0, 0x0100_0000]);
    tkhd.extend(w32(&MATRIX));
    tkhd.extend(w32(&[0, 0]));
    bx(b"trak", &[&bx(b"tkhd", &[&tkhd]), &bx(b"mdia", &[&mdhd, &hdlr, &minf])])
}

/// The start of a live stream.
pub fn header(p: &Params) -> Vec<u8> {
    let empty = [bx(b"stts", &[&w32(&[0, 0])]), bx(b"stsc", &[&w32(&[0, 0])]), bx(b"stsz", &[&w32(&[0, 0, 0])]), bx(b"stco", &[&w32(&[0, 0])])];
    let mut out = bx(b"ftyp", &[b"iso5", &w32(&[512]), b"iso5iso6mp41"]);
    out.extend(bx(b"moov", &[&mvhd(0), &trak(p, 0, &empty), &bx(b"mvex", &[&bx(b"trex", &[&w32(&[0, 1, 1, 0, 0, 0])])])]));
    out
}
/// One picture of a live stream.
pub fn fragment(number: u32, time: u64, duration: u32, key: bool, data: &[u8]) -> Vec<u8> {
    let flags = if key { 0x0200_0000 } else { 0x0101_0000 };
    let build = |offset: u32| bx(b"moof", &[&bx(b"mfhd", &[&w32(&[0, number])]), &bx(b"traf", &[
        &bx(b"tfhd", &[&w32(&[0x20000, 1])]),
        &bx(b"tfdt", &[&w32(&[0x0100_0000, (time >> 32) as u32, time as u32])]),
        &bx(b"trun", &[&w32(&[0x701, 1, offset, duration, data.len() as u32, flags])])])]);
    let mut out = build(build(0).len() as u32 + 8);
    out.extend(bx(b"mdat", &[data]));
    out
}

/// A recording. It keeps a temporary name until it is complete.
pub struct Writer { ticks:u64, file: BufWriter<File>, part: PathBuf, params: Params, at: u64, samples: Vec<Sample>, sound: Option<Sound> }
struct Sample { at: u64, size: u32, duration: u32, key: bool }
/// AAC beside the pictures. Times are in samples of the sound itself.
struct Sound { pcm:Option<Vec<u8>>, rate: u32, channels: u8, frames: Vec<Sample>, time: u64 }
const AAC_FRAME: u32 = 1024;
const DATA: u64 = 28 + 16;

impl Writer {
    pub fn new(folder: &Path, name: &str, params: Params) -> std::io::Result<Writer> {
        std::fs::create_dir_all(folder)?;
        let part = folder.join(format!("{name}{PART}"));
        let mut file = BufWriter::with_capacity(1 << 18, File::create(&part)?);
        file.write_all(&bx(b"ftyp", &[b"isom", &w32(&[512]), b"isomiso2avc1"]))?;
        file.write_all(&w32(&[1]))?;
        file.write_all(b"mdat")?;
        file.write_all(&0u64.to_be_bytes())?;
        Ok(Writer { ticks:0, file, part, params, at: DATA, samples: vec![], sound: None })
    }
    pub fn frame(&mut self, f:&crate::live::Frame) -> std::io::Result<()> {
        let when=self.ticks*1000/SCALE as u64;
        self.add(&f.data, f.duration, f.key)?;
        for packet in &f.sound {
            match packet {
                crate::live::AudioPacket::Aac{data,rate,channels}=>self.add_sound(data,*rate,*channels,when)?,
                crate::live::AudioPacket::Pcm(data)=>self.add_pcm(data)?,
            }
        }
        self.ticks+=f.duration as u64;
        Ok(())
    }
    // Cameras without AAC already supply decoded 8 kHz mono samples for Listen.
    // Store those samples in lossless FLAC frames with no external codec or subprocess.
    fn add_pcm(&mut self,data:&[u8])->std::io::Result<()> {
        let s=self.sound.get_or_insert_with(||Sound{pcm:Some(Vec::new()),rate:8000,channels:1,frames:vec![],time:0});
        let Some(samples)=s.pcm.as_mut() else {return Ok(())};
        samples.extend_from_slice(data);
        let mut frames=samples.chunks_exact(512);
        for samples in &mut frames {
            let block=flac_frame(s.frames.len() as u32,samples);
            self.file.write_all(&block)?;
            s.frames.push(Sample{at:self.at,size:block.len() as u32,duration:256,key:true});
            self.at+=block.len() as u64;
            s.time+=256;
        }
        let used=samples.len()-frames.remainder().len();
        samples.drain(..used);
        Ok(())
    }
    pub fn seconds(&self)->f64 {self.ticks as f64/SCALE as f64}
    pub fn params(&self) -> &Params { &self.params }
    pub fn add(&mut self, data: &[u8], duration: u32, key: bool) -> std::io::Result<()> {
        self.file.write_all(data)?;
        self.samples.push(Sample { at: self.at, size: data.len() as u32, duration, key });
        self.at += data.len() as u64;
        Ok(())
    }
    /// One AAC frame without its header, and when it is heard, in milliseconds from the first picture.
    pub fn add_sound(&mut self, data: &[u8], rate: u32, channels: u8, when: u64) -> std::io::Result<()> {
        let s = self.sound.get_or_insert_with(|| Sound { pcm:None, rate, channels, frames: vec![], time: 0 });
        if s.pcm.is_some() || (s.rate, s.channels) != (rate, channels) { return Ok(()) }
        // Where sound is missing, what follows would come too early.
        let late = (when * rate as u64 / 1000).saturating_sub(s.time);
        if late > rate as u64 / 5 {
            if let Some(last) = s.frames.last_mut() { last.duration = last.duration.saturating_add(late as u32); s.time += late }
        }
        s.time += AAC_FRAME as u64;
        self.file.write_all(data)?;
        s.frames.push(Sample { at: self.at, size: data.len() as u32, duration: AAC_FRAME, key: true });
        self.at += data.len() as u64;
        Ok(())
    }
    /// Leave nothing behind.
    pub fn discard(self) {
        drop(self.file);
        let _ = std::fs::remove_file(&self.part);
    }
    pub fn finish(mut self) -> std::io::Result<PathBuf> {
        if self.samples.is_empty() {
            drop(self.file);
            std::fs::remove_file(&self.part)?;
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "no video was recorded"));
        }
        let (total, mut tables) = index(&self.samples);
        let keys: Vec<u32> = self.samples.iter().zip(1..).filter(|(s, _)| s.key).map(|(_, i)| i).collect();
        tables.push(bx(b"stss", &[&w32(&[0, keys.len() as u32]), &w32(&keys)]));
        let sound = self.sound.as_ref().map_or(vec![], sound_trak);
        self.file.write_all(&bx(b"moov", &[&mvhd(total), &trak(&self.params, total, &tables), &sound]))?;
        self.file.seek(SeekFrom::Start(DATA - 8))?;
        self.file.write_all(&(self.at - DATA + 16).to_be_bytes())?;
        self.file.flush()?;
        drop(self.file);
        let name = self.part.file_name().unwrap().to_string_lossy().replace(PART, ".mp4");
        let done = self.part.with_file_name(name);
        std::fs::rename(&self.part, &done)?;
        Ok(done)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    pub fn params() -> Params {
        let sps = crate::util::unb64("J03gKI1oBQBboQAAAwABAAADACgPFCKg").unwrap();
        Params::h264(&sps, &crate::util::unb64("KO4DEkg=").unwrap()).unwrap()
    }
    #[test]
    fn camera_picture_size() {
        let p = params();
        assert_eq!((p.width, p.height, p.codec().as_str()), (1280, 720, "avc1.4DE028"));
        for n in 0..p.sps.len() { let _ = size(&p.sps[..n]); }      // must never panic
        assert_eq!(size(&[0x67, 100, 0, 40, 0xFF]), None);
    }
    /// Twenty pictures of 320 by 180, the first and eleventh complete, each after its length.
    pub fn h265_clip() -> Vec<Vec<u8>> {
        let (mut rest, mut out) = (&include_bytes!("../assets/test-h265.bin")[..], vec![]);
        while let Some((n, more)) = rest.split_first_chunk::<4>() {
            let (picture, after) = more.split_at(u32::from_be_bytes(*n) as usize);
            out.push(picture.to_vec());
            rest = after;
        }
        out
    }
    #[test]
    fn h265() {
        let (clip, mut sorter) = (h265_clip(), Sorter::default());
        let all: Vec<Sorted> = clip.iter().map(|p| sorter.sort(&crate::v380::nals(p))).collect();
        assert_eq!(all.iter().map(|s| s.key).collect::<Vec<_>>(), (0..20).map(|i| i % 10 == 0).collect::<Vec<_>>());
        assert!(all.iter().all(|s| s.picture.len() == 1 && s.params.is_some() == s.key));
        let p = all[0].params.clone().unwrap();
        assert_eq!((p.width, p.height, p.is_h265(), p.sets().len()), (320, 180, true, 3));
        assert!(p.codec().starts_with("hvc1.1.6.L"), "{}", p.codec());
        for n in 0..p.sps.len() { let _ = Params::h265(&[], &p.sps[..n], &[]); }      // must never panic
        // H.264 afterwards is still told apart.
        let old = params();
        assert!(!sorter.sort(&old.sets()).params.unwrap().is_h265());
    }
    #[test]
    fn local_recording_keeps_aac_in_preroll() {
        let dir=std::env::temp_dir().join(format!("camviewer-{}",crate::util::hex(&crate::util::random::<6>())));
        let mut w=Writer::new(&dir,"rec_x",params()).unwrap();
        let frame=crate::live::Frame{seq:1,time:0,duration:5760,key:true,at:std::time::Instant::now(),data:vec![0,1,2,3],
            sound:vec![crate::live::AudioPacket::Aac{data:vec![1,2,3,4],rate:16000,channels:1}]};
        w.frame(&frame).unwrap();
        let bytes=std::fs::read(w.finish().unwrap()).unwrap();
        assert!(bytes.windows(4).any(|w|w==b"mp4a"));
        assert!(bytes.windows(4).any(|w|w==b"soun"));
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn pcm_audio_preserves_whole_blocks() {
        let dir=std::env::temp_dir().join(format!("camviewer-{}",crate::util::hex(&crate::util::random::<6>())));
        let mut w=Writer::new(&dir,"rec_pcm",params()).unwrap();
        w.add(&[0],5760,true).unwrap();
        w.add_pcm(&[4;510]).unwrap();w.add_pcm(&[1;514]).unwrap();
        assert_eq!(w.sound.as_ref().unwrap().time,512);
        let bytes=std::fs::read(w.finish().unwrap()).unwrap();
        assert!(bytes.windows(4).any(|w|w==b"fLaC"));
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn recording_layout() {
        let dir = std::env::temp_dir().join(format!("camviewer-{}", crate::util::hex(&crate::util::random::<6>())));
        let mut w = Writer::new(&dir, "rec_x", params()).unwrap();
        w.add(b"first", 5000, true).unwrap();
        w.add(b"second", 5000, false).unwrap();
        assert!(dir.join("rec_x.part.mp4").exists());
        let path = w.finish().unwrap();
        let data = std::fs::read(&path).unwrap();
        assert_eq!(&data[4..8], b"ftyp");
        assert_eq!(&data[28 + 4..28 + 8], b"mdat");
        assert_eq!(&data[44..55], b"firstsecond");
        assert_eq!(u64::from_be_bytes(data[36..44].try_into().unwrap()), 16 + 11);
        assert_eq!(&data[55 + 4..55 + 8], b"moov");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
