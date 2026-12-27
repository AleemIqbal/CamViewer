//! Look for people in saved clips: people <clip.film>...
//! A film is, per picture: size (4 bytes), whether it stands alone (1), and the picture with start codes.
use camviewer::{decode::*, motion::Watcher, person::*};
use std::time::{Duration, Instant};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (mut looks, mut spent) = (0u32, Duration::ZERO);
    for f in &a {
        let film = std::fs::read(f).unwrap();
        let mut scene = Scene::default();
        let mut decoder = Decoder::new(1280, 720, false).unwrap();
        let (mut watcher, mut eyes, mut rest, mut n) = (Watcher::default(), Eyes::new().unwrap(), &film[..], 0u64);
        let (mut moving, mut most, mut shown, start) = (0, 0, vec![], Instant::now());
        while let Some((size, r)) = rest.split_first_chunk::<4>() {
            let end = 1 + u32::from_le_bytes(*size) as usize;
            let want = if n % 5 == 0 { Want::Whole } else { Want::Nothing };
            n += 1;
            let view = decoder.decode(&r[1..end], n * 6000, want).unwrap();
            rest = &r[end..];
            let Some(view) = view else { continue };
            let fresh = scene.new_in(&view.small, view.columns, false, &eyes.crowd.areas());
            let movement = watcher.moved(view.small, view.columns, false, false, true);
            if !movement && eyes.crowd.areas().is_empty() { continue }
            let look = Look { picture: view.whole.unwrap(), changed: watcher.changed.clone(), fresh, movement };
            let t = Instant::now();
            moving += eyes.follow(&look, start + Duration::from_millis(n * 67)).unwrap() as u32;
            (spent, looks, most) = (spent + t.elapsed(), looks + 1, most.max(eyes.crowd.people().len()));
            shown.push(!eyes.crowd.people().is_empty());
        }
        let name = f.rsplit('/').next().unwrap();
        println!("{name}: a person moved in {moving} looks and showed in {} of {}, at most {most} at once", shown.iter().filter(|s| **s).count(), shown.len());
    }
    println!("{looks} looks, {:.0} ms each", spent.as_secs_f64() * 1000. / looks.max(1) as f64);
}
