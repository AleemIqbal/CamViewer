#![windows_subsystem = "windows"]
//! The Windows window.
#[cfg(windows)]
fn main() {
    if let Err(e) = window::run() {
        use windows::{core::*, Win32::UI::WindowsAndMessaging::*};
        unsafe { MessageBoxW(None, &HSTRING::from(format!("CamViewer could not start.\n\n{e}")), w!("CamViewer"), MB_ICONERROR); }
    }
}
#[cfg(not(windows))]
fn main() {}

/// The web view's loader travels inside this program, so there is a single file to keep.
#[cfg(windows)]
mod loader {
    use std::ffi::c_void;
    use windows::{core::*, Win32::System::LibraryLoader::*};
    type Create = unsafe extern "system" fn(*const u16, *const u16, *mut c_void, *mut c_void) -> HRESULT;
    #[no_mangle]
    unsafe extern "system" fn CreateCoreWebView2EnvironmentWithOptions(browser: *const u16, data: *const u16, options: *mut c_void, done: *mut c_void) -> HRESULT {
        match load() { Ok(f) => f(browser, data, options, done), Err(e) => e.code() }
    }
    unsafe fn load() -> Result<Create> {
        const FILE: &[u8] = include_bytes!("../assets/webview2/WebView2Loader.dll");
        let folder = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("CamViewer");
        std::fs::create_dir_all(&folder)?;
        let path = folder.join("WebView2Loader.dll");
        if std::fs::read(&path).ok().as_deref() != Some(FILE) { std::fs::write(&path, FILE)? }
        let library = LoadLibraryExW(&HSTRING::from(path.as_path()), None, LOAD_LIBRARY_FLAGS(0))?;
        let f = GetProcAddress(library, s!("CreateCoreWebView2EnvironmentWithOptions")).ok_or_else(Error::from_win32)?;
        Ok(std::mem::transmute::<unsafe extern "system" fn() -> isize, Create>(f))
    }
    #[used]
    #[export_name = "__imp_CreateCoreWebView2EnvironmentWithOptions"]
    static IMPORT: Create = CreateCoreWebView2EnvironmentWithOptions;
}

#[cfg(windows)]
mod window {
    use camviewer::app::App;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};
    use tao::event::{Event, WindowEvent};
    use camviewer::util::*;
    use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
    use tao::dpi::LogicalSize;
    use tao::platform::windows::WindowExtWindows;
    use tao::window::{Fullscreen, Theme, Window, WindowBuilder};
    use wry::{WebContext, WebView, WebViewBuilder};

    /// Beside the program when possible, so it finds the settings and recordings already there.
    fn folder() -> PathBuf {
        if let Some(d) = std::env::var_os("CAMVIEWER_DATA") { return d.into() }
        let own = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("CamViewer");
        let Some(beside) = std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from)) else { return own };
        let probe = beside.join(".camviewer-write-test");
        let writable = std::fs::write(&probe, b"").is_ok();
        let _ = std::fs::remove_file(probe);
        let here = if writable { beside } else { own.clone() };
        kept_folder(&here, &own.join(KEPT)).unwrap_or(here)
    }
    /// Names the settings folder of an older copy that this one replaced from another folder.
    const KEPT: &str = "settings-folder.txt";
    fn kept_folder(here: &Path, note: &Path) -> Option<PathBuf> {
        if here.join("config.json").exists() { return None }
        let old = PathBuf::from(std::fs::read_to_string(note).ok()?);
        old.join("config.json").exists().then_some(old)
    }
    /// One CamViewer per settings folder. A copy kept for tests does not mix with the user's own.
    fn name(what: &str) -> windows::core::HSTRING {
        let test = std::env::var("CAMVIEWER_DATA").unwrap_or_default().replace(['\\', '/', ':'], "-");
        windows::core::HSTRING::from(format!("Local\\CamViewer-{what}{test}"))
    }
    /// Another CamViewer is running, perhaps without a window. Ask it to show itself, unless this start is a quiet one.
    fn already_open(quiet: bool) -> bool {
        use windows::Win32::{Foundation::*, System::Threading::*, UI::WindowsAndMessaging::*};
        unsafe {
            let _keep = std::mem::ManuallyDrop::new(CreateMutexW(None, false, &name("app")));
            if GetLastError() != ERROR_ALREADY_EXISTS { return false }
            if quiet { return true }
            match older::replace() {
                older::Found::Closed(folder) => { keep_settings(folder); return false }
                older::Found::Stuck => {
                    MessageBoxW(None, windows::core::w!("An older CamViewer is still running and could not be closed.\n\nRight-click its icon next to the clock, choose Quit, then open this one again."),
                        windows::core::w!("CamViewer"), MB_ICONWARNING);
                    return true
                }
                older::Found::None => {}
            }
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            if let Ok(e) = OpenEventW(EVENT_MODIFY_STATE, false, &name("show")) { let _ = SetEvent(e); }
            true
        }
    }
    /// Go on with the cameras of the copy just replaced, when this program has no settings of its own yet.
    fn keep_settings(old: Option<PathBuf>) {
        if std::env::var_os("CAMVIEWER_DATA").is_some() { return }
        let own = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("CamViewer");
        let Some(old) = old.filter(|o| o.join("config.json").exists()) else { return };
        if let Some(text) = old.to_str() { let _ = std::fs::create_dir_all(&own).and_then(|_| std::fs::write(own.join(KEPT), text)); }
    }
    /// An update opened while an older CamViewer still runs: that one makes way.
    mod older {
        use std::path::{Path, PathBuf};
        use windows::{core::*, Win32::{Foundation::*, Storage::FileSystem::*, System::Threading::*, UI::{Shell::*, WindowsAndMessaging::*}}};
        pub type Version = (u16, u16, u16);
        pub enum Found { None, Closed(Option<PathBuf>), Stuck }

        pub fn own() -> Version {
            let mut n = env!("CARGO_PKG_VERSION").split('.').map(|p| p.parse().unwrap_or(0));
            (n.next().unwrap_or(0), n.next().unwrap_or(0), n.next().unwrap_or(0))
        }
        /// Zeros for a program that names no version.
        pub fn version(file: &Path) -> Version {
            let name = HSTRING::from(file);
            unsafe {
                let size = GetFileVersionInfoSizeW(&name, None);
                let mut data = vec![0u8; size as usize];
                if size == 0 || GetFileVersionInfoW(&name, None, size, data.as_mut_ptr().cast()).is_err() { return (0, 0, 0) }
                let (mut at, mut length) = (std::ptr::null_mut(), 0);
                if !VerQueryValueW(data.as_ptr().cast(), w!("\\"), &mut at, &mut length).as_bool()
                    || (length as usize) < std::mem::size_of::<VS_FIXEDFILEINFO>() { return (0, 0, 0) }
                let v = at.cast::<VS_FIXEDFILEINFO>().read_unaligned();
                ((v.dwFileVersionMS >> 16) as u16, v.dwFileVersionMS as u16, (v.dwFileVersionLS >> 16) as u16)
            }
        }
        /// Tests name the only program they may close, so they never touch the user's own.
        fn allowed(id: u32) -> bool {
            std::env::var_os("CAMVIEWER_DATA").is_none() || std::env::var("CAMVIEWER_REPLACE").is_ok_and(|t| t.parse() == Ok(id))
        }
        pub fn replace() -> Found {
            let mut last = None;
            // Each running CamViewer has one hidden window for its icon next to the clock.
            while let Ok(window) = unsafe { FindWindowExW(None, last, w!("CamViewerTray"), None) } {
                last = Some(window);
                let mut id = 0;
                unsafe { GetWindowThreadProcessId(window, Some(&mut id)); }
                if id == 0 || id == std::process::id() || !allowed(id) { continue }
                let Ok(process) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, id) }) else { continue };
                let found = unsafe { close(window, process) };
                unsafe { let _ = CloseHandle(process); }
                if !matches!(found, Found::None) { return found }
            }
            Found::None
        }
        unsafe fn close(window: HWND, process: HANDLE) -> Found {
            let (mut path, mut size) = ([0u16; 1024], 1024);
            if QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut size).is_err() { return Found::None }
            let file = PathBuf::from(String::from_utf16_lossy(&path[..size as usize]));
            if version(&file) >= own() { return Found::None }
            // Every version finishes its recordings when Windows says it is shutting down. End it only after that.
            if SendMessageTimeoutW(window, WM_ENDSESSION, WPARAM(1), LPARAM(0), SMTO_NORMAL, 20_000, None).0 == 0 { return Found::Stuck }
            let icon = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: window, uID: 1, ..Default::default() };
            let _ = Shell_NotifyIconW(NIM_DELETE, &icon);
            let _ = TerminateProcess(process, 0);
            if WaitForSingleObject(process, 10_000) != WAIT_OBJECT_0 { return Found::Stuck }
            Found::Closed(file.parent().map(PathBuf::from))
        }
    }
    #[test]
    fn reads_versions_of_programs() {
        assert_eq!(older::version(&std::env::current_exe().unwrap().with_file_name("missing.exe")), (0, 0, 0));
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32").join("notepad.exe");
        assert!(older::version(&system).0 >= 6);
        assert!(older::own() > (1, 9, 3));
    }
    #[test]
    fn keeps_the_settings_of_a_replaced_copy() {
        let root = std::env::temp_dir().join(format!("camviewer-kept-{}", hex(&random::<4>())));
        let (new, old, note) = (root.join("new"), root.join("old"), root.join("note.txt"));
        for f in [&new, &old] { std::fs::create_dir_all(f).unwrap() }
        assert_eq!(kept_folder(&new, &note), None);
        std::fs::write(&note, old.to_str().unwrap()).unwrap();
        assert_eq!(kept_folder(&new, &note), None);               // the old folder has nothing to go on with
        std::fs::write(old.join("config.json"), "{}").unwrap();
        assert_eq!(kept_folder(&new, &note), Some(old));
        std::fs::write(new.join("config.json"), "{}").unwrap();
        assert_eq!(kept_folder(&new, &note), None);               // its own settings come first
        std::fs::remove_dir_all(root).unwrap();
    }
    /// Wait for a second start of the program, and show the window then.
    fn listen(send: EventLoopProxy<String>) {
        use windows::Win32::System::Threading::*;
        std::thread::spawn(move || unsafe {
            let Ok(asked) = CreateEventW(None, false, false, &name("show")) else { return };
            while WaitForSingleObject(asked, INFINITE).0 == 0 { if send.send_event("show".into()).is_err() { return } }
        });
    }
    /// Start with Windows, without a window. A copy with its own test folder leaves Windows alone.
    fn startup(on: bool) -> Res<()> {
        if std::env::var_os("CAMVIEWER_DATA").is_some() { return Ok(()) }
        let program = std::env::current_exe().map_err(|_| other("CamViewer could not find its own program file."))?;
        let command = format!("\"{}\" --background", program.display());
        camviewer::startup::set("CamViewer", on.then_some(command.as_str()))
    }

    /// The icon next to the clock.
    mod tray {
        use camviewer::app::App;
        use std::sync::{Arc, Mutex, OnceLock};
        use tao::event_loop::EventLoopProxy;
        use windows::{core::*, Win32::{Foundation::*, System::LibraryLoader::GetModuleHandleW, UI::{Shell::*, WindowsAndMessaging::*}}};
        const CALL: u32 = WM_APP + 1;
        static SEND: OnceLock<(Mutex<EventLoopProxy<String>>, Arc<App>)> = OnceLock::new();
        fn say(what: &str) { if let Some((s, _)) = SEND.get() { let _ = s.lock().unwrap().send_event(what.into()); } }
        fn data(window: HWND) -> NOTIFYICONDATAW {
            NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: window, uID: 1, ..Default::default() }
        }
        fn write(to: &mut [u16], text: &str) { for (a, b) in to.iter_mut().zip(text.encode_utf16().chain([0])) { *a = b } }
        unsafe fn add(window: HWND) {
            let mut d = data(window);
            d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
            d.uCallbackMessage = CALL;
            let own = GetModuleHandleW(None).ok().and_then(|m| LoadImageW(Some(m.into()), PCWSTR(1 as _), IMAGE_ICON,
                GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), LR_SHARED).ok());
            d.hIcon = own.map_or_else(|| LoadIconW(None, IDI_APPLICATION).unwrap_or_default(), |i| HICON(i.0));
            write(&mut d.szTip, "CamViewer");
            let _ = Shell_NotifyIconW(NIM_ADD, &d);
        }
        unsafe fn menu(window: HWND) {
            let Ok(m) = CreatePopupMenu() else { return };
            let _ = AppendMenuW(m, MF_STRING, 1, w!("Open CamViewer"));
            let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
            let _ = AppendMenuW(m, MF_STRING, 2, w!("Quit"));
            let _ = SetMenuDefaultItem(m, 1, 0);
            let mut at = POINT::default();
            let _ = GetCursorPos(&mut at);
            let _ = SetForegroundWindow(window);        // or the menu stays when the user clicks elsewhere
            let picked = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, at.x, at.y, None, window, None);
            let _ = DestroyMenu(m);
            match picked.0 { 1 => say("show"), 2 => say("quit"), _ => {} }
        }
        unsafe extern "system" fn hear(window: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            static BAR: OnceLock<u32> = OnceLock::new();
            match m {
                CALL => match l.0 as u32 { WM_LBUTTONUP | NIN_BALLOONUSERCLICK => say("show"), WM_RBUTTONUP => menu(window), _ => {} },
                WM_DISPLAYCHANGE => say("screens"),
                WM_SETTINGCHANGE if w.0 == SPI_SETWORKAREA.0 as usize => say("screens"),
                WM_QUERYENDSESSION => return LRESULT(1),
                // Windows is shutting down: finish the recordings first.
                WM_ENDSESSION => if let (true, Some((_, app))) = (w.0 != 0, SEND.get()) { app.close() },
                // Explorer started again and forgot its icons.
                m if m == *BAR.get_or_init(|| RegisterWindowMessageW(w!("TaskbarCreated"))) => add(window),
                _ => return DefWindowProcW(window, m, w, l),
            }
            LRESULT(0)
        }
        pub struct Tray(HWND);
        impl Tray {
            pub fn new(send: EventLoopProxy<String>, app: Arc<App>) -> Result<Tray> {
                let _ = SEND.set((Mutex::new(send), app));
                unsafe {
                    let module = GetModuleHandleW(None)?;
                    RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(hear), hInstance: module.into(), lpszClassName: w!("CamViewerTray"), ..Default::default() });
                    let window = CreateWindowExW(WINDOW_EX_STYLE(0), w!("CamViewerTray"), w!("CamViewer tray"), WINDOW_STYLE(0), 0, 0, 0, 0, None, None, Some(module.into()), None)?;
                    add(window);
                    Ok(Tray(window))
                }
            }
            pub fn tell(&self, title: &str, text: &str) {
                let mut d = data(self.0);
                d.uFlags = NIF_INFO;
                write(&mut d.szInfoTitle, title);
                write(&mut d.szInfo, text);
                unsafe { let _ = Shell_NotifyIconW(NIM_MODIFY, &d); }
            }
            pub fn remove(&self) { unsafe { let _ = Shell_NotifyIconW(NIM_DELETE, &data(self.0)); } }
        }
    }

    const REST: Duration = Duration::from_millis(700);
    const COVER_INTERVAL: Duration = Duration::from_millis(110);
    const SMALLEST: LogicalSize<f64> = LogicalSize::new(360., 480.);
    type Place = (tao::dpi::PhysicalPosition<i32>, tao::dpi::PhysicalSize<u32>, bool);

    // GetWindowRect includes invisible resize borders on tiled windows.
    fn overlaps(a: [i32; 4], b: [i32; 4]) -> bool {
        a[2].min(b[2]).saturating_sub(a[0].max(b[0])) > 16 &&
        a[3].min(b[3]).saturating_sub(a[1].max(b[1])) > 16
    }
    fn class(window: windows::Win32::Foundation::HWND) -> String {
        let mut name = [0u16; 80];
        let len = unsafe { windows::Win32::UI::WindowsAndMessaging::GetClassNameW(window, &mut name) } as usize;
        String::from_utf16_lossy(&name[..len])
    }
    /// The program's file name in small letters, or nothing when Windows does not tell.
    fn program(id: u32) -> String {
        use windows::{core::PWSTR, Win32::{Foundation::CloseHandle, System::Threading::*}};
        let (mut path, mut size) = ([0u16; 1024], 1024);
        unsafe {
            let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id) else { return String::new() };
            let found = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut size).is_ok();
            let _ = CloseHandle(process);
            if !found { return String::new() }
        }
        String::from_utf16_lossy(&path[..size as usize]).rsplit('\\').next().unwrap_or_default().to_lowercase()
    }
    /// The taskbar, hidden icons, Start, search, quick settings, calendar and the like come and go over
    /// the viewer without the user turning to another app. Of Explorer only its folder windows are an app.
    fn part_of_windows(program: &str, class: &str) -> bool {
        match program {
            "explorer.exe" => !matches!(class, "CabinetWClass" | "ExploreWClass" | "ApplicationFrameWindow"),
            "shellhost.exe" | "shellexperiencehost.exe" | "startmenuexperiencehost.exe" | "searchhost.exe" | "searchapp.exe" | "searchui.exe" |
            "textinputhost.exe" | "widgetboard.exe" | "widgets.exe" | "microsoftstartfeedprovider.exe" | "lockapp.exe" => true,
            _ => matches!(class, "" | "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "NotifyIconOverflowWindow" |
                "TopLevelWindowForOverflowXamlIsland" | "MultitaskingViewFrame" | "XamlExplorerHostIslandWindow" | "#32768" | "tooltips_class32"),
        }
    }
    #[test]
    fn windows_own_popups_are_not_other_apps() {
        use windows::{core::w, Win32::UI::WindowsAndMessaging::*};
        for (p, c) in [("explorer.exe", "TopLevelWindowForOverflowXamlIsland"), ("explorer.exe", "Windows.UI.Core.CoreWindow"), ("explorer.exe", "Shell_TrayWnd"),
            ("shellhost.exe", "Windows.UI.Core.CoreWindow"), ("startmenuexperiencehost.exe", "Windows.UI.Core.CoreWindow"), ("searchhost.exe", "Windows.UI.Core.CoreWindow"),
            ("", "TopLevelWindowForOverflowXamlIsland"), ("whatsapp.exe", "#32768")] { assert!(part_of_windows(p, c), "{p} {c}") }
        for (p, c) in [("explorer.exe", "CabinetWClass"), ("chrome.exe", "Chrome_WidgetWin_1"), ("applicationframehost.exe", "ApplicationFrameWindow"), ("notepad.exe", "Notepad"), ("", "Notepad")] {
            assert!(!part_of_windows(p, c), "{p} {c}")
        }
        // The real windows of this computer, where it has them.
        for name in [w!("TopLevelWindowForOverflowXamlIsland"), w!("Shell_TrayWnd")] {
            let Ok(found) = (unsafe { FindWindowW(name, None) }) else { continue };
            let mut id = 0;
            unsafe { GetWindowThreadProcessId(found, Some(&mut id)); }
            println!("{} {}", program(id), class(found));
            assert!(program(id) == "explorer.exe" && part_of_windows(&program(id), &class(found)));
        }
    }
    // WebView2 moves keyboard focus between child windows. Check the actual
    // foreground application instead of treating every blur as an app switch.
    fn covering_app(window: &Window) -> Option<isize> {
        use windows::Win32::{Foundation::{HWND, RECT}, UI::WindowsAndMessaging::*};
        let ours = HWND(window.hwnd() as _);
        unsafe {
            let top = GetForegroundWindow();
            if top.is_invalid() || top == ours || GetAncestor(top, GA_ROOTOWNER) == ours ||
                !IsWindowVisible(ours).as_bool() || IsIconic(ours).as_bool() ||
                !IsWindowVisible(top).as_bool() || IsIconic(top).as_bool() { return None }
            let mut pid = 0;
            GetWindowThreadProcessId(top, Some(&mut pid));
            if pid == 0 || pid == std::process::id() { return None }
            if part_of_windows(&program(pid), &class(top)) { return None }
            let bounds = |hwnd| {
                let mut r = RECT::default();
                GetWindowRect(hwnd, &mut r).ok()?;
                Some([r.left, r.top, r.right, r.bottom])
            };
            overlaps(bounds(ours)?, bounds(top)?).then_some(top.0 as isize)
        }
    }

    #[derive(Default)]
    struct CoverWatch {
        enabled: bool,
        next: Option<Instant>,
        candidate: Option<isize>,
    }
    impl CoverWatch {
        fn reset(&mut self, enabled: bool) {
            *self = Self { enabled, ..Default::default() };
        }
        // Two consecutive samples of the same window avoid transient switches.
        fn check(&mut self, normal: bool, now: Instant, front: impl FnOnce() -> Option<isize>) -> bool {
            if !normal || !self.enabled {
                self.next = None;
                self.candidate = None;
                return false;
            }
            if self.next.is_some_and(|next| now < next) { return false }
            self.next = Some(now + COVER_INTERVAL);
            let top = front();
            let covered = top.is_some() && self.candidate == top;
            self.candidate = top;
            covered
        }
    }

    #[test]
    fn ignore_adjacent_and_other_monitor_windows() {
        let viewer = [-1200, 20, -10, 800];
        assert!(!overlaps(viewer, [0, 0, 1000, 800]));
        assert!(!overlaps(viewer, [-18, 50, 800, 500]));
        assert!(!overlaps(viewer, [-1000, 795, -200, 1000]));
        assert!(overlaps(viewer, [-400, 400, 50, 600]));
        assert!(overlaps(viewer, [-1280, 0, 0, 900]));
    }
    #[test]
    fn float_only_for_a_stable_cover_while_enabled() {
        let mut watch = CoverWatch::default();
        let mut time = Instant::now();
        assert!(!watch.check(true, time, || panic!("off must stay idle")));
        assert!(watch.next.is_none());
        watch.reset(true);
        assert!(!watch.check(true, time, || Some(1)));
        assert!(!watch.check(true, time, || panic!("too soon")));
        for front in [None, Some(1), Some(2)] {
            time += COVER_INTERVAL;
            assert!(!watch.check(true, time, || front));
        }
        time += COVER_INTERVAL;
        assert!(watch.check(true, time, || Some(2)));
        assert!(!watch.check(false, time, || panic!("already in PiP")));
        assert!(watch.next.is_none());
        assert!(!watch.check(true, time, || Some(2)));
        watch.reset(false);
        assert!(!watch.check(true, time + COVER_INTERVAL, || panic!("turned off")));
    }

    /// Picture in picture: a small window without a frame, above all others. It opens where it was left last time,
    /// or in the corner of the same screen when there is no such place or its screen is gone.
    fn visible_bounds(window: &Window, p: [i32; 4]) -> [i32; 4] {
        use windows::Win32::{Foundation::{HWND, RECT}, Graphics::Gdi::*};
        let [x,y,w,h] = p;
        let rect = RECT { left:x, top:y, right:x.saturating_add(w), bottom:y.saturating_add(h) };
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe {
            let m = MonitorFromRect(&rect, MONITOR_DEFAULTTONULL);
            let target = if m.is_invalid() { MonitorFromWindow(HWND(window.hwnd() as _),MONITOR_DEFAULTTONEAREST) } else { m };
            if !GetMonitorInfoW(target,&mut info).as_bool() { return p }
        }
        let r=info.rcWork;
        let w=w.clamp(1,(r.right-r.left).max(1));
        let h=h.clamp(1,(r.bottom-r.top).max(1));
        [x.clamp(r.left,r.right-w),y.clamp(r.top,r.bottom-h),w,h]
    }
    // Commit position and size together. Saved dimensions describe the picture,
    // while SetWindowPos includes the invisible resize borders and shadow.
    fn place_pip(window: &Window, [x,y,w,h]: [i32;4]) {
        use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};
        let flags = SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER;
        let (outer,inner) = (window.outer_size(),window.inner_size());
        let width = w.saturating_add(outer.width.saturating_sub(inner.width) as i32);
        let height = h.saturating_add(outer.height.saturating_sub(inner.height) as i32);
        if unsafe { SetWindowPos(HWND(window.hwnd() as _), None, x, y, width, height, flags) }.is_err() {
            window.set_outer_position(tao::dpi::PhysicalPosition::new(x,y));
        }
        // Moving to a screen with different DPI can change the border width.
        let size = tao::dpi::PhysicalSize::new(w as u32,h as u32);
        if window.inner_size() != size { window.set_inner_size(size); }
    }
    fn fit_pip(window: &Window, preferred: [i32;4]) {
        place_pip(window,visible_bounds(window,preferred));
    }
    fn animations_enabled() -> bool {
        use windows::Win32::UI::WindowsAndMessaging::*;
        let mut enabled = 0i32;
        let ok = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0,
            Some(std::ptr::addr_of_mut!(enabled).cast()), Default::default()) };
        ok.is_ok() && enabled != 0
    }

    const GLIDE: Duration = Duration::from_millis(220);
    struct PipEntry {
        from: [i32;4],
        to: [i32;4],
        start: Instant,
        next: Instant,
    }
    impl PipEntry {
        // Approach the saved corner from slightly inside the work area. The
        // full-size window stays behind the new application throughout setup.
        fn new(to: [i32;4], work: [i32;4], scale: f64, now: Instant) -> Self {
            let [l,t,r,b] = work;
            let [x,y,w,h] = to;
            let growth = 1.14_f64.min((r-l) as f64/w as f64).min((b-t) as f64/h as f64);
            let axis = |p: i32, size: i32, low: i32, high: i32| {
                let extent = ((size as f64 * growth).round() as i32).clamp(1,high-low);
                let inward = (low as f64+high as f64-2.*p as f64-size as f64)/(high-low) as f64;
                let pos = p + ((size-extent) as f64/2. + inward*40.*scale).round() as i32;
                (pos.clamp(low,high-extent),extent)
            };
            let (left,width) = axis(x,w,l,r);
            let (top,height) = axis(y,h,t,b);
            // Let WebView2 paint the compact layout before lifting it above
            // the other window. Never block the event loop or the video.
            let start = now + Duration::from_millis(32);
            Self { from:[left,top,width,height],to,start,next:start }
        }
        fn frame(&self, now: Instant) -> [i32;4] {
            let progress = now.saturating_duration_since(self.start).as_secs_f64()/GLIDE.as_secs_f64();
            let remaining = (1.-progress).max(0.).powi(3);
            std::array::from_fn(|i| self.to[i] + ((self.from[i]-self.to[i]) as f64*remaining).round() as i32)
        }
        fn advance(&mut self, window: &Window, now: Instant) -> bool {
            if now < self.next { return false }
            if self.next == self.start { window.set_always_on_top(true); }
            let bounds = self.frame(now);
            place_pip(window,bounds);
            self.next = now + Duration::from_millis(16);
            now >= self.start + GLIDE
        }
    }

    #[test]
    fn pip_glides_inside_monitor_and_lands_exactly_even_after_dropped_frames() {
        let now=Instant::now();
        for to in [[-416,799,400,225],[-1920,0,640,360],[-1300,300,500,400],[-1920,0,1920,1040]] {
            let entry=PipEntry::new(to,[-1920,0,0,1040],1.5,now);
            assert_eq!(entry.frame(now),entry.from);
            if to[2]<1920 { assert!(entry.from[2]>to[2]); }
            let mut last=entry.from;
            for ms in [0,16,33,80,108,144,211,220,500] {
                let next=entry.frame(entry.start+Duration::from_millis(ms));
                assert!(next[0]>=-1920 && next[1]>=0 && next[0]+next[2]<=0 && next[1]+next[3]<=1040);
                for i in 0..4 {assert!((next[i]-to[i]).abs()<=(last[i]-to[i]).abs());}
                last=next;
            }
            assert_eq!(last,to);
        }
    }

    #[test]
    fn native_pip_frames_do_not_activate_the_window() {
        use tao::platform::windows::EventLoopBuilderExtWindows;
        use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::GetForegroundWindow};
        // Test the real Win32 sizing path without displaying a camera or
        // changing focus. No WebView, account or settings folder is needed.
        let events = EventLoopBuilder::<String>::with_user_event().with_any_thread(true).build();
        let window = WindowBuilder::new().with_visible(false).build(&events).unwrap();
        let scale = window.scale_factor();
        let target = visible_bounds(&window, [60,80,(400.*scale) as i32,(225.*scale) as i32]);
        let (_,entry) = shrink(&window,Some(target),true);
        let id = HWND(window.hwnd() as _);
        if let Some(mut glide) = entry {
            assert_eq!(pip_place(&window),Some(glide.from));
            for ms in [0,16,50,100,180,220] {
                let t = glide.start + Duration::from_millis(ms);
                assert_eq!(glide.advance(&window,t),ms==220);
                assert_eq!(pip_place(&window),Some(glide.frame(t)));
                assert_ne!(unsafe {GetForegroundWindow()},id);
            }
        }
        assert_eq!(pip_place(&window),Some(target));
        assert_ne!(unsafe {GetForegroundWindow()},id);
    }

    fn shrink(window: &Window, last: Option<[i32; 4]>, animate: bool) -> (Place, Option<PipEntry>) {
        use windows::Win32::{Foundation::{HWND, POINT}, Graphics::Gdi::*};
        let maximized = window.is_maximized();
        if maximized {
            // Restoring via SW_RESTORE would steal focus from the new app.
            use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};
            unsafe { let _ = ShowWindow(HWND(window.hwnd() as _), SW_SHOWNOACTIVATE); }
        }
        let before = (window.outer_position().unwrap_or_default(), window.inner_size(), maximized);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let (screen, here) = unsafe {
            let there = last.map(|[x, y, w, h]| MonitorFromPoint(POINT { x: x.saturating_add(w / 2), y: y.saturating_add(h / 2) }, MONITOR_DEFAULTTONULL)).filter(|m| !m.is_invalid());
            (there.unwrap_or_else(|| MonitorFromWindow(HWND(window.hwnd() as _), MONITOR_DEFAULTTONEAREST)), there.is_some())
        };
        let found = unsafe { GetMonitorInfoW(screen, &mut info) }.as_bool();
        let scale = window.scale_factor();
        let gap = (16. * scale) as i32;
        let (mut w, mut h) = last.map_or(((400. * scale) as i32, (225. * scale) as i32), |p| (p[2], p[3]));
        if found { (w, h) = (w.min(info.rcWork.right - info.rcWork.left), h.min(info.rcWork.bottom - info.rcWork.top)) }
        window.set_decorations(false);
        window.set_min_inner_size(Some(LogicalSize::new(200., 112.)));
        let r=info.rcWork;
        let (x,y) = match (here,last) {
            (true,Some([x,y,..])) => (x,y),
            _ if found => (r.right-w-gap,r.bottom-h-gap),
            _ => (before.0.x,before.0.y),
        };
        let to=visible_bounds(window,[x,y,w,h]);
        let entry = (animate && found && r.right>r.left && r.bottom>r.top && animations_enabled())
            .then(|| PipEntry::new(to,[r.left,r.top,r.right,r.bottom],scale,Instant::now()));
        place_pip(window,entry.as_ref().map_or(to,|e|e.from));
        if entry.is_none() { window.set_always_on_top(true); }
        (before,entry)
    }
    /// The small window's place, as `shrink` takes it.
    fn pip_place(window: &Window) -> Option<[i32; 4]> {
        if minimized(window) { return None }
        let (at, size) = (window.outer_position().ok()?, window.inner_size());
        Some([at.x, at.y, size.width as i32, size.height as i32])
    }
    fn restore(window: &Window, (position, size, maximized): Place) {
        window.set_always_on_top(false);
        window.set_decorations(true);
        window.set_min_inner_size(Some(SMALLEST));
        window.set_inner_size(size);
        let outer = window.outer_size();
        let [x,y,w,h] = visible_bounds(window,[position.x,position.y,outer.width as i32,outer.height as i32]);
        window.set_outer_position(tao::dpi::PhysicalPosition::new(x,y));
        if w as u32 != outer.width || h as u32 != outer.height {
            window.set_inner_size(tao::dpi::PhysicalSize::new((w as u32).saturating_sub(outer.width.saturating_sub(size.width)),(h as u32).saturating_sub(outer.height.saturating_sub(size.height))));
        }
        if maximized { window.set_maximized(true) }
        window.set_focus();
    }
    fn minimized(window: &Window) -> bool {
        use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::IsIconic};
        unsafe { IsIconic(HWND(window.hwnd() as _)).as_bool() }
    }
    /// Let Windows move the small window, or resize it by one edge, until the mouse button is let go.
    fn grab(window: &Window, edge: &str) {
        use windows::Win32::{Foundation::*, UI::{Input::KeyboardAndMouse::ReleaseCapture, WindowsAndMessaging::*}};
        let part = match edge {
            "n" => HTTOP, "s" => HTBOTTOM, "e" => HTRIGHT, "w" => HTLEFT,
            "ne" => HTTOPRIGHT, "nw" => HTTOPLEFT, "se" => HTBOTTOMRIGHT, "sw" => HTBOTTOMLEFT, _ => HTCAPTION,
        };
        let mut at = POINT::default();
        unsafe {
            if GetCursorPos(&mut at).is_err() { return }
            let _ = ReleaseCapture();
            let at = (at.x as u16 as u32 | (at.y as u16 as u32) << 16) as isize;
            let _ = PostMessageW(Some(HWND(window.hwnd() as _)), WM_NCLBUTTONDOWN, WPARAM(part as usize), LPARAM(at));
        }
    }
    /// Open the page in Chrome, or in the usual browser when Chrome is not installed.
    fn open_chrome(address: &str) {
        use windows::{core::*, Win32::UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL}};
        let address = HSTRING::from(address);
        for (file, extra) in [(w!("chrome.exe"), PCWSTR(address.as_ptr())), (PCWSTR(address.as_ptr()), PCWSTR::null())] {
            let mut info = SHELLEXECUTEINFOW { cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_FLAG_NO_UI,
                lpFile: file, lpParameters: extra, nShow: SW_SHOWNORMAL.0, ..Default::default() };
            if unsafe { ShellExecuteExW(&mut info) }.is_ok() { return }
        }
    }
    /// The page exists only while the window is open, so in the background CamViewer uses little memory and no graphics.
    fn page(window: &Window, context: &mut WebContext, address: &str, send: EventLoopProxy<String>) -> wry::Result<WebView> {
        let home = address.split("/?").next().unwrap_or("").to_string();
        WebViewBuilder::new_with_web_context(context).with_url(address)
            .with_background_color((13, 16, 15, 255))
            .with_navigation_handler(move |u| u.starts_with(&home) || u.starts_with("blob:"))
            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
            .with_ipc_handler(move |m| { let _ = send.send_event(m.body().clone()); })
            .with_initialization_script("document.addEventListener('fullscreenchange',()=>window.ipc.postMessage(document.fullscreenElement?'fullscreen':'window'))")
            .build(window)
    }
    pub fn run() -> Result<(), Box<dyn std::error::Error>> {
        let quiet = std::env::args().any(|a| a == "--background");
        if already_open(quiet) { return Ok(()) }
        let (app, address) = App::start(&folder())?;
        app.desktop(startup);
        let events = EventLoopBuilder::<String>::with_user_event().build();
        let send = events.create_proxy();
        listen(send.clone());
        let alerts=std::sync::Mutex::new(send.clone());
        let _=camviewer::alerts::DESKTOP.set(Box::new(move |text| {let _=alerts.lock().unwrap().send_event(format!("alert:{text}"));}));
        let screen = events.primary_monitor().map(|m| m.size().to_logical::<f64>(m.scale_factor()));
        let (w, h) = screen.map_or((1280., 800.), |s| ((s.width * 0.9).min(1440.), (s.height * 0.85).min(900.)));
        let icon = tao::window::Icon::from_rgba(include_bytes!("../assets/icon64.rgba").to_vec(), 64, 64)?;
        let window = WindowBuilder::new().with_title("CamViewer").with_theme(Some(Theme::Dark)).with_window_icon(Some(icon))
            .with_inner_size(tao::dpi::LogicalSize::new(w, h)).with_min_inner_size(SMALLEST)
            .with_visible(false).build(&events)?;
        let mut context = WebContext::new(Some(PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("CamViewer").join("WebView")));
        let _ = camviewer::storage::OWNER.set(window.hwnd() as isize);
        let tray = tray::Tray::new(send.clone(), app.clone()).ok();
        let mut view = None;
        if !quiet || tray.is_none() {
            view = Some(page(&window, &mut context, &address, send.clone())?);
            window.set_visible(true);
        }
        let mut before = None;
        let mut opened = None;                              // the small window's place when it opened
        let mut screens: Option<Instant> = None;
        let mut dragged = false;
        let mut moved: Option<Instant> = None;              // it was moved or resized since, last at this time
        let mut cover = CoverWatch::default();
        let mut entry: Option<PipEntry> = None;
        events.run(move |event, _, flow| {
            let mut quit = false;
            // Keep the place once the window rests, and at once when it is about to go.
            let leaving = match &event {
                Event::UserEvent(m) => matches!(m.as_str(), "pip-off" | "show" | "quit"),
                Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => true,
                _ => false,
            };
            if leaving { entry = None; }
            if matches!(&event, Event::UserEvent(m) if m.starts_with("move-") || m=="screens") {
                if let Some(animation) = entry.take() {
                    place_pip(&window,animation.to);
                    window.set_always_on_top(true);
                }
            }
            if screens.is_some_and(|t| t.elapsed()>=REST) {
                screens = None;
                if before.is_some() && !minimized(&window) {
                    if let Some(p) = app.pip_place().or(opened).or_else(|| pip_place(&window)) {
                        fit_pip(&window,p);
                        if let Some(v)=&view { let _=v.evaluate_script("window.desktopPip?.(true); window.dispatchEvent(new Event('resize'))"); }
                    }
                }
            }
            if before.is_some() && moved.is_some_and(|t| leaving || t.elapsed() >= REST) {
                moved = None;
                if dragged && screens.is_none() {
                    if let Some(p) = pip_place(&window) { app.keep_pip_place(visible_bounds(&window,p)); opened = Some(p) }
                }
                dragged = false;
            }
            match event {
                Event::UserEvent(said) => match said.as_str() {
                    s if s.starts_with("alert:") => if let Some(t)=&tray {t.tell("CamViewer • Motion event",&s[6..])},
                    "screens" => { dragged=false; screens=Some(Instant::now()); },
                    "fullscreen" => window.set_fullscreen(Some(Fullscreen::Borderless(None))),
                    "window" => window.set_fullscreen(None),
                    "pip-watch" => cover.reset(app.pip_on_cover()),
                    "pip-pause" => cover.reset(false),
                    "pip-on" => if before.is_none() { before = Some(shrink(&window, app.pip_place(), false).0); (opened, moved) = (pip_place(&window), None) },
                    "auto-pip" if before.is_none() && minimized(&window) && app.pip_on_minimize() => {
                        if let Some(page) = &view {
                            // Restore first so shrink saves the actual window bounds.
                            use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};
                            unsafe { let _ = ShowWindow(HWND(window.hwnd() as _), SW_RESTORE); }
                            let _ = page.evaluate_script("window.desktopPip?.(true)");
                            before = Some(shrink(&window, app.pip_place(), false).0);
                            (opened, moved) = (pip_place(&window), None);
                        }
                    }
                    "pip-off" => if let Some(b) = before.take() { restore(&window, b) },
                    m if m.starts_with("move-") && before.is_some() => { dragged=true; grab(&window, &m[5..]); },
                    "chrome" => open_chrome(&address),
                    "show" => {
                        if view.is_none() { view = page(&window, &mut context, &address, send.clone()).ok() }
                        // Without its page the window would stay empty: say so instead.
                        if view.is_none() { if let Some(t) = &tray { t.tell("CamViewer could not open its window", "Quit CamViewer here and open it again.") } }
                        else {
                            window.set_visible(true);
                            window.set_minimized(false);
                            if let Some(b) = before.take() {
                                restore(&window, b);
                                if let Some(page) = &view { let _ = page.evaluate_script("window.desktopPip?.(false)"); }
                            }
                            window.set_focus();
                        }
                    }
                    "quit" => quit = true,
                    _ => {}
                },
                Event::WindowEvent { event: WindowEvent::Resized(_) | WindowEvent::Moved(_), .. } if before.is_some() => moved = Some(Instant::now()),
                Event::WindowEvent { event: WindowEvent::Resized(_), .. }
                    if view.is_some() && before.is_none() && minimized(&window) && app.pip_on_minimize() => {
                    // Defer until Windows has finished processing the minimize command.
                    let _ = send.send_event("auto-pip".into());
                }
                Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                    cover.reset(false);
                    window.set_visible(false);
                    match &tray {
                        Some(t) if app.keeps_running() => {
                            view = None;
                            window.set_fullscreen(None);
                            if let Some(b) = before.take() { restore(&window, b); window.set_visible(false) }
                            if app.window_closed() {
                                t.tell("CamViewer is still running", "Click this icon to open it. Right-click it to quit. You can change this in Settings, App.");
                            }
                        }
                        _ => quit = true,
                    }
                }
                _ => {}
            }
            if cover.check(view.is_some() && before.is_none() && !quit, Instant::now(), || covering_app(&window)) {
                cover.reset(app.pip_on_cover());
                if cover.enabled {
                    if let Some(page) = &view {
                        let _ = page.evaluate_script("window.desktopPip?.(true)");
                        let (place,animation) = shrink(&window, app.pip_place(), true);
                        before = Some(place);
                        entry = animation;
                        opened = entry.as_ref().map(|e|e.to).or_else(||pip_place(&window));
                        moved = None;
                    }
                }
            }
            if entry.as_mut().is_some_and(|e| e.advance(&window,Instant::now())) { entry=None; }
            let rest = screens.or(moved.filter(|_| before.is_some())).map(|t| t + REST);
            *flow = match rest.into_iter().chain(cover.next).chain(entry.as_ref().map(|e|e.next)).min() {
                Some(t) => ControlFlow::WaitUntil(t), None => ControlFlow::Wait,
            };
            if quit {
                window.set_visible(false);
                if let Some(t) = &tray { t.remove() }
                app.close();
                *flow = ControlFlow::Exit;
            }
        })
    }
}
