//! The icon as somebody has it: the example runs in the session of the tests.
#![cfg(windows)]

use std::io::Write;
use std::process::{Child, Command};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
use windows::Win32::UI::HiDpi::{
    AreDpiAwarenessContextsEqual, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    GetThreadDpiAwarenessContext, GetWindowDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetWindowRect, GetWindowThreadProcessId, PostMessageW, RegisterWindowMessageW,
    WM_CANCELMODE, WM_CLOSE, WM_RBUTTONDOWN, WM_RBUTTONUP,
};
use windows::core::{PCWSTR, w};
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;
use wstack_tray::{Ended, Next, Picture, Shown, Tray, copy};

fn example() -> Command {
    Command::new(env!("CARGO_BIN_EXE_wstack-tray-example"))
}

/// Ends with the test.
struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// What the library is told of the mouse with.
const OF_THE_MOUSE: u32 = 6002;

const ICON: PCWSTR = w!("tray_icon_app");
/// Every menu of Windows.
const MENU: PCWSTR = w!("#32768");

/// The window of this kind that the process has, if it has one.
#[allow(unsafe_code)] // Windows' own functions
fn find(process: u32, kind: PCWSTR) -> Option<HWND> {
    let mut last = None;
    // SAFETY: plain calls; the names are there for good, and `owner` lives over the call.
    while let Ok(next) = unsafe { FindWindowExW(None, last, kind, PCWSTR::null()) } {
        let mut owner = 0;
        unsafe { GetWindowThreadProcessId(next, Some(&mut owner)) };
        if owner == process {
            return Some(next);
        }
        last = Some(next);
    }
    None
}

/// The same, once it has one.
fn window(process: u32, kind: PCWSTR) -> HWND {
    let start = Instant::now();
    loop {
        if let Some(window) = find(process, kind) {
            return window;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "no window");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Sends the message to the icon of this process.
#[allow(unsafe_code)] // Windows' own functions
fn tell(process: u32, message: u32, what: u32) {
    let icon = window(process, ICON);
    // SAFETY: a plain call.
    unsafe { PostMessageW(Some(icon), message, WPARAM(0), LPARAM(what as isize)) }.unwrap();
}

/// As a click with the right button does. While the menu is open the icon hears nothing else.
fn open_menu(process: u32) -> HWND {
    let start = Instant::now();
    loop {
        // One that comes before the bar has the icon is lost.
        let clicked = Instant::now();
        tell(process, OF_THE_MOUSE, WM_RBUTTONDOWN);
        tell(process, OF_THE_MOUSE, WM_RBUTTONUP);
        while clicked.elapsed() < Duration::from_secs(2) {
            if let Some(menu) = find(process, MENU) {
                return menu;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(start.elapsed() < Duration::from_secs(10), "no menu");
    }
}

/// Whether Windows leaves it as it is on a display of any scale, and does not stretch it.
#[allow(unsafe_code)] // Windows' own functions
fn is_sharp(window: HWND) -> bool {
    let best = DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2;
    // SAFETY: plain calls.
    unsafe { AreDpiAwarenessContextsEqual(GetWindowDpiAwarenessContext(window), best) }.as_bool()
}

#[test]
fn the_icon_and_its_menu_are_sharp_on_a_scaled_display() {
    let icon = Process(example().arg("http://127.0.0.1:9/").spawn().unwrap());
    let menu = open_menu(icon.0.id());
    assert!(is_sharp(window(icon.0.id(), ICON)), "the icon's window");
    assert!(is_sharp(menu), "the menu");
}

/// Its own windows may be laid out for a display that is not scaled.
#[test]
#[allow(unsafe_code)] // Windows' own functions
fn the_applications_own_windows_are_scaled_as_before() {
    // SAFETY: a plain call.
    let own = || unsafe { GetThreadDpiAwarenessContext() };
    // SAFETY: a plain call.
    let is_best = |of| unsafe {
        AreDpiAwarenessContextsEqual(of, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).as_bool()
    };
    assert!(!is_best(own()), "the test would show nothing");
    let shown = Shown::<u8> {
        picture: Picture::draw(16, |_, _| Some([0, 160, 80])),
        over: "scaled".into(),
        menu: Vec::new(),
    };
    let ended = Tray::new("wstack-tray-scaled", shown).drive(move |_| {
        assert!(!is_best(own()), "while the icon is there");
        assert!(is_sharp(window(std::process::id(), ICON)));
        Next::End
    });
    assert_eq!(ended.unwrap(), Ended::ByHand);
    assert!(!is_best(own()), "after it");
}

/// The user's choice of light or dark programs; the one of before comes back in the end.
struct Programs(RegKey, Option<u32>);

impl Programs {
    const LIGHT: &str = "AppsUseLightTheme";

    fn new() -> Self {
        let themes = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let (themes, _) = user.create_subkey(themes).unwrap();
        let before = themes.get_value(Self::LIGHT).ok();
        Self(themes, before)
    }

    fn are_light(&self, light: bool) {
        self.0.set_value(Self::LIGHT, &u32::from(light)).unwrap();
    }
}

impl Drop for Programs {
    fn drop(&mut self) {
        let _ = match self.1 {
            Some(before) => self.0.set_value(Self::LIGHT, &before),
            None => self.0.delete_value(Self::LIGHT),
        };
    }
}

/// How light the menu is on the screen, from 0 to 255: the middle one of some points, so that the
/// letters do not count. Windows takes a picture's time for each.
#[allow(unsafe_code)] // Windows' own functions
fn light(menu: HWND) -> u32 {
    let mut at = RECT::default();
    let mut points = Vec::new();
    // SAFETY: `at` lives over the call, and what was taken is given back.
    unsafe {
        GetWindowRect(menu, &mut at).unwrap();
        let screen = GetDC(None);
        for part in 1..32 {
            // Down once, and across several times.
            let y = at.top + (at.bottom - at.top) * part / 32;
            let x = at.left + (at.right - at.left) * (part * 7 % 32).max(2) / 32;
            points.push(GetPixel(screen, x, y).0 & 0xff);
        }
        ReleaseDC(None, screen);
    }
    points.sort_unstable();
    points[points.len() / 2]
}

/// Also when it is chosen while the icon is there.
#[test]
fn the_menu_is_dark_where_the_user_has_dark_programs() {
    let programs = Programs::new();
    programs.are_light(false);
    let icon = Process(example().arg("http://127.0.0.1:9/").spawn().unwrap());
    for (is_light, name) in [(false, "dark"), (true, "light"), (false, "dark again")] {
        programs.are_light(is_light);
        let menu = open_menu(icon.0.id());
        // It comes up slowly.
        std::thread::sleep(Duration::from_secs(1));
        let seen = light(menu);
        println!("{name}: {seen}");
        assert_eq!(seen > 128, is_light, "{name}: {seen}");
        tell(icon.0.id(), WM_CANCELMODE, 0);
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// It has a panel of its own: it is told of the click, and has seen a message before.
#[test]
fn without_a_menu_a_click_is_the_applications() {
    let mut panel = Process(example().arg("--panel").spawn().unwrap());
    let process = panel.0.id();
    let start = Instant::now();
    // The bar takes the icon a moment later, and a click has no place before.
    tell(process, 32_775, 0);
    std::thread::sleep(Duration::from_secs(2));
    tell(process, OF_THE_MOUSE, WM_RBUTTONDOWN);
    tell(process, OF_THE_MOUSE, WM_RBUTTONUP);
    loop {
        if let Some(status) = panel.0.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "no click");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_session_has_one_and_the_next_version_can_end_it() {
    let end = || example().arg("--end").status().unwrap().code();
    assert_eq!(end(), Some(4), "there is none yet");
    let nobody = "http://127.0.0.1:9/";
    let mut first = Process(example().arg(nobody).spawn().unwrap());
    // Only once it has its icon is it the first: two that start together may come in any order.
    tell(first.0.id(), 0, 0);
    let second = example().arg(nobody).status().unwrap();
    assert_eq!(second.code(), Some(3));
    assert_eq!(first.0.try_wait().unwrap(), None);
    open_menu(first.0.id());
    let start = Instant::now();
    assert_eq!(end(), Some(0));
    assert_eq!(first.0.wait().unwrap().code(), Some(6), "not by hand");
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "it was told at once"
    );
    assert_eq!(end(), Some(4));
}

/// As `taskkill` without `/F` does, and an installer that closes programs.
#[test]
fn a_polite_close_ends_it_well() {
    let mut panel = Process(example().arg("--panel").spawn().unwrap());
    tell(panel.0.id(), WM_CLOSE, 0);
    assert_eq!(panel.0.wait().unwrap().code(), Some(6));
}

/// What the log is told of an icon that comes, of a new bar, and of what was copied.
#[test]
fn the_log_says_that_the_icon_is_there_and_not_what_was_copied() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let ended = tracing::subscriber::with_default(subscriber, || {
        let shown = Shown::<u8> {
            picture: Picture::draw(16, |_, _| Some([0, 160, 80])),
            over: "a log".into(),
            menu: Vec::new(),
        };
        let mut turns = 0;
        Tray::new("wstack-tray-log", shown).drive(move |_| {
            turns += 1;
            if turns == 5 {
                // SAFETY: a plain call; the name is there for good.
                #[allow(unsafe_code)] // Windows' own function
                let new_bar = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
                tell(std::process::id(), new_bar, 0);
                copy("secret");
            }
            if turns == 20 { Next::End } else { Next::Stay }
        })
    });
    assert_eq!(ended.unwrap(), Ended::ByHand);
    let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    assert_eq!(log.matches("the icon is there").count(), 1, "{log}");
    assert_eq!(log.matches("the bar is new").count(), 1, "{log}");
    assert!(
        log.contains("letters=6") && !log.contains("secret"),
        "{log}"
    );
}

/// What was logged.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, text: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(text)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
