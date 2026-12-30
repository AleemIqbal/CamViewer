pub mod alerts;
pub mod analytics;
pub mod app;
pub mod audio;
pub mod card;
pub mod cloud;
pub mod decode;
pub mod http;
pub mod link;
pub mod live;
pub mod motion;
pub mod mp4;
pub mod old;
pub mod onvif;
mod parking;
pub mod person;
pub mod replay;
pub mod rtsp;
pub mod scan;
pub mod settings;
mod sirens;
pub mod storage;
#[cfg(windows)]
pub mod startup;
pub mod util;
pub mod v380;
pub mod vault;
#[cfg(target_os = "android")]
mod android;
