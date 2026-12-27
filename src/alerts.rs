use crate::analytics::{Preview,Tags};
use std::sync::{OnceLock,atomic::{AtomicBool,Ordering}};
pub static ENABLED:AtomicBool=AtomicBool::new(false);
pub static DESKTOP:OnceLock<Box<dyn Fn(String)+Send+Sync>>=OnceLock::new();
/// Asks the user to allow notifications, where the system wants that.
pub static ALLOW:OnceLock<Box<dyn Fn()+Send+Sync>>=OnceLock::new();
pub fn tell(camera:&str,tags:&Tags,preview:Option<&Preview>) {
    if !ENABLED.load(Ordering::Relaxed) {return}
    let what=tags.iter().cloned().collect::<Vec<_>>().join(" · ");
    if let Some(send)=DESKTOP.get() { send(format!("{camera} · {what}")) }
    #[cfg(not(target_os="android"))]
    let _=preview;
    #[cfg(target_os="android")]
    crate::android::notify(camera,&what,preview.map_or(&[],|p|&p.jpeg));
}
