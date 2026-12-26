//! Compare models on saved clips: people <model.onnx> <clip.film>...
//! A film is, per picture: size (4 bytes), whether it stands alone (1), and the picture with start codes.
use camviewer::{decode::*, motion::Watcher, person::*};
use std::time::{Duration, Instant};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let finder = Finder::load(Box::leak(std::fs::read(&a[0]).unwrap().into_boxed_slice())).unwrap();
    let (mut looks, mut spent) = (0u32, Duration::ZERO);
    for f in &a[1..] {
        let film = std::fs::read(f).unwrap();
        let mut decoder = Decoder::new(1280, 720, false).unwrap();
        let (mut watcher, mut crowd, mut rest, mut n) = (Watcher::default(), Crowd::default(), &film[..], 0u64);
        let (mut moving, mut most, start) = (0, 0, Instant::now());
        while let Some((size, r)) = rest.split_first_chunk::<4>() {
            let end = 1 + u32::from_le_bytes(*size) as usize;
            let want = if n % 5 == 0 { Want::Whole } else { Want::Nothing };
            n += 1;
            let view = decoder.decode(&r[1..end], n * 6000, want).unwrap();
            rest = &r[end..];
            let Some(view) = view else { continue };
            let movement = watcher.moved(view.small, view.columns, false, false, true);
            if !movement && crowd.areas().is_empty() { continue }
            let look = Look { picture: view.whole.unwrap(), changed: watcher.changed.clone(), movement };
            let t = Instant::now();
            moving += finder.follow(&mut crowd, &look, start + Duration::from_millis(n * 67)).unwrap() as u32;
            (spent, looks, most) = (spent + t.elapsed(), looks + 1, most.max(crowd.people().len()));
        }
        println!("{f}: a person moved in {moving} looks, at most {most} at once");
    }
    println!("{looks} looks, {:.0} ms each", spent.as_secs_f64() * 1000. / looks.max(1) as f64);
}
