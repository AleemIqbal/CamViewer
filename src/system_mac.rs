//! Notifications and the folder picker of the Mac.
use block2::{Block, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, NSObject};
use objc2::{class, define_class, msg_send, ClassType};
use objc2_foundation::NSString;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::OnceLock;

#[link(name = "UserNotifications", kind = "framework")]
extern "C" {}

type Open = Box<dyn Fn() + Send + Sync>;
/// What to do when the user clicks a notification.
static CLICKED: OnceLock<Open> = OnceLock::new();

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "CamViewerNotifications"]
    struct Listener;
    impl Listener {
        /// Show it also while CamViewer is in front: in the list and as a banner.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn arrives(&self, _center: &AnyObject, _what: &AnyObject, done: &Block<dyn Fn(usize)>) { done.call((1 << 3 | 1 << 4,)); }
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn clicked(&self, _center: &AnyObject, _what: &AnyObject, done: &Block<dyn Fn()>) {
            if let Some(open) = CLICKED.get() { open() }
            done.call(());
        }
    }
);

/// The Mac's notifications belong to an app. The bare program, as cargo makes it, has none, and asking would end it.
fn center() -> Option<Retained<AnyObject>> {
    unsafe {
        let bundle: *mut AnyObject = msg_send![class!(NSBundle), mainBundle];
        let name: *mut AnyObject = msg_send![bundle, bundleIdentifier];
        if name.is_null() { return None }
        msg_send![AnyClass::get(c"UNUserNotificationCenter")?, currentNotificationCenter]
    }
}
/// Hear about clicks. The Mac wants this before the app has finished starting.
pub fn listen(open: Open) {
    let Some(center) = center() else { return };
    let _ = CLICKED.set(open);
    unsafe {
        let listener: Retained<Listener> = msg_send![Listener::class(), new];
        let _: () = msg_send![&*center, setDelegate: &*listener];
        std::mem::forget(listener);         // the Mac does not keep it alive itself
    }
}
/// The Mac asks the user once, and remembers the answer.
fn allowed(then: impl Fn() + 'static) {
    const BANNERS: usize = 1 << 2;
    let Some(center) = center() else { return };
    let answer = RcBlock::new(move |yes: Bool, _problem: *mut AnyObject| if yes.as_bool() { then() });
    unsafe { let _: () = msg_send![&*center, requestAuthorizationWithOptions: BANNERS, completionHandler: &*answer]; }
}
pub fn allow() { allowed(|| {}) }
pub fn tell(title: &str, text: &str) {
    let (title, text) = (title.to_string(), text.to_string());
    allowed(move || {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let id = format!("{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
        let Some(center) = center() else { return };
        unsafe {
            let content: Retained<AnyObject> = msg_send![class!(UNMutableNotificationContent), new];
            let _: () = msg_send![&*content, setTitle: &*NSString::from_str(&title)];
            let _: () = msg_send![&*content, setBody: &*NSString::from_str(&text)];
            let at_once: *mut AnyObject = std::ptr::null_mut();
            let request: Retained<AnyObject> = msg_send![class!(UNNotificationRequest), requestWithIdentifier: &*NSString::from_str(&id),
                content: &*content, trigger: at_once];
            let _: () = msg_send![&*center, addNotificationRequest: &*request, withCompletionHandler: None::<&Block<dyn Fn(*mut AnyObject)>>];
        }
    });
}

/// Let the user pick a folder. Call this on the main thread: it returns at once, and the answer comes later.
pub fn pick_folder(answer: Sender<Option<String>>) {
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, activateIgnoringOtherApps: true];
        let panel: Retained<AnyObject> = msg_send![class!(NSOpenPanel), openPanel];
        let _: () = msg_send![&*panel, setCanChooseFiles: false];
        let _: () = msg_send![&*panel, setCanChooseDirectories: true];
        let _: () = msg_send![&*panel, setCanCreateDirectories: true];
        let _: () = msg_send![&*panel, setAllowsMultipleSelection: false];
        let _: () = msg_send![&*panel, setMessage: &*NSString::from_str("Choose a location for CamViewer Recordings")];
        let _: () = msg_send![&*panel, setPrompt: &*NSString::from_str("Choose")];
        let own = panel.clone();
        let done = RcBlock::new(move |button: isize| {
            let mut path = None;
            if button == 1 {
                let url: *mut AnyObject = msg_send![&*own, URL];
                if !url.is_null() {
                    let text: Option<Retained<NSString>> = msg_send![url, path];
                    path = text.map(|t| t.to_string());
                }
            }
            let _ = answer.send(path);
        });
        let _: () = msg_send![&*panel, beginWithCompletionHandler: &*done];
    }
}
