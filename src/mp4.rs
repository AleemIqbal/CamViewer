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

/// Picture width and height from an H.264 sequence parameter set.
pub fn size(sps: &[u8]) -> Option<(u32, u32)> {
    let mut data = Vec::with_capacity(sps.len());
    for (i, &b) in sps.iter().enumerate() {
        if i >= 2 && b == 3 && sps[i - 1] == 0 && sps[i - 2] == 0 { continue }      // emulation prevention
        data.push(b);
    }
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
pub struct Params { pub sps: Vec<u8>, pub pps: Vec<u8>, pub width: u32, pub height: u32 }
impl Params {
    pub fn codec(&self) -> String { format!("avc1.{:02X}{:02X}{:02X}", self.sps[1], self.sps[2], self.sps[3]) }
}

fn trak(p: &Params, duration: u32, tables: &[Vec<u8>]) -> Vec<u8> {
    let (w, h) = (p.width as u16, p.height as u16);
    let mut avcc = vec![1, p.sps[1], p.sps[2], p.sps[3], 0xFF, 0xE1];
    avcc.extend((p.sps.len() as u16).to_be_bytes());
    avcc.extend(&p.sps);
    avcc.push(1);
    avcc.extend((p.pps.len() as u16).to_be_bytes());
    avcc.extend(&p.pps);
    let mut entry = vec![0, 0, 0, 0, 0, 0, 0, 1];
    entry.extend([0; 16]);
    entry.extend(w.to_be_bytes());
    entry.extend(h.to_be_bytes());
    entry.extend(w32(&[0x0048_0000, 0x0048_0000, 0]));
    entry.extend([0, 1]);
    entry.extend([0; 32]);
    entry.extend([0, 0x18, 0xFF, 0xFF]);
    let stsd = bx(b"stsd", &[&w32(&[0, 1]), &bx(b"avc1", &[&entry, &bx(b"avcC", &[&avcc])])]);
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
    v.extend(w32(&[0, 0, 0, 0, 0, 0, 2]));
    bx(b"mvhd", &[&v])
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
pub struct Writer { file: BufWriter<File>, part: PathBuf, params: Params, at: u64, samples: Vec<(u32, u32, bool)> }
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
        Ok(Writer { file, part, params, at: DATA, samples: vec![] })
    }
    pub fn params(&self) -> &Params { &self.params }
    pub fn add(&mut self, data: &[u8], duration: u32, key: bool) -> std::io::Result<()> {
        self.file.write_all(data)?;
        self.at += data.len() as u64;
        self.samples.push((data.len() as u32, duration, key));
        Ok(())
    }
    pub fn finish(mut self) -> std::io::Result<PathBuf> {
        if self.samples.is_empty() {
            drop(self.file);
            std::fs::remove_file(&self.part)?;
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "no video was recorded"));
        }
        let n = self.samples.len() as u32;
        let total = self.samples.iter().map(|s| s.1 as u64).sum::<u64>().min(u32::MAX as u64) as u32;
        let mut stts: Vec<[u32; 2]> = vec![];
        for s in &self.samples {
            match stts.last_mut() { Some(l) if l[1] == s.1 => l[0] += 1, _ => stts.push([1, s.1]) }
        }
        let keys: Vec<u32> = self.samples.iter().zip(1..).filter(|(s, _)| s.2).map(|(_, i)| i).collect();
        let mut offsets = w32(&[0, n]);
        let mut at = DATA;
        for s in &self.samples { offsets.extend(at.to_be_bytes()); at += s.0 as u64 }
        let tables = [
            bx(b"stts", &[&w32(&[0, stts.len() as u32]), &w32(&stts.concat())]),
            bx(b"stss", &[&w32(&[0, keys.len() as u32]), &w32(&keys)]),
            bx(b"stsc", &[&w32(&[0, 1, 1, 1, 1])]),
            bx(b"stsz", &[&w32(&[0, 0, n]), &w32(&self.samples.iter().map(|s| s.0).collect::<Vec<_>>())]),
            bx(b"co64", &[&offsets]),
        ];
        self.file.write_all(&bx(b"moov", &[&mvhd(total), &trak(&self.params, total, &tables)]))?;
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
mod tests {
    use super::*;
    pub fn params() -> Params {
        let sps = crate::util::unb64("J03gKI1oBQBboQAAAwABAAADACgPFCKg").unwrap();
        let (width, height) = size(&sps).unwrap();
        Params { sps, pps: crate::util::unb64("KO4DEkg=").unwrap(), width, height }
    }
    #[test]
    fn camera_picture_size() {
        let p = params();
        assert_eq!((p.width, p.height, p.codec().as_str()), (1280, 720, "avc1.4DE028"));
        for n in 0..p.sps.len() { let _ = size(&p.sps[..n]); }      // must never panic
        assert_eq!(size(&[0x67, 100, 0, 40, 0xFF]), None);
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
