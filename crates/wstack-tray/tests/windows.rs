//! The icon as somebody has it: the example runs in the session of the tests.
#![cfg(windows)]

use std::io::Write;
use std::process::{Child, Command};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, FindWindowW, GetWindowThreadProcessId, PostMessageW, RegisterWindowMessageW,
    WM_CLOSE, WM_RBUTTONDOWN, WM_RBUTTONUP,
};
use windows::core::{PCWSTR, w};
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

/// Sends the message to the icon of this process.
#[allow(unsafe_code)] // Windows' own functions
fn tell(process: u32, message: u32, what: u32) {
    let start = Instant::now();
    // SAFETY: plain calls; the names are there for good, and `owner` lives over the call.
    unsafe {
        let mut icon = None;
        while icon.is_none() {
            assert!(start.elapsed() < Duration::from_secs(10), "no icon");
            let mut last = None;
            while let Ok(next) = FindWindowExW(None, last, w!("tray_icon_app"), PCWSTR::null()) {
                let mut owner = 0;
                GetWindowThreadProcessId(next, Some(&mut owner));
                if owner == process {
                    icon = Some(next);
                }
                last = Some(next);
            }
        }
        PostMessageW(icon, message, WPARAM(0), LPARAM(what as isize)).unwrap();
    }
}

/// As a click with the right button does. While the menu is open the icon hears nothing else.
#[allow(unsafe_code)] // Windows' own functions
fn open_menu(process: u32) {
    let start = Instant::now();
    tell(process, OF_THE_MOUSE, WM_RBUTTONDOWN);
    tell(process, OF_THE_MOUSE, WM_RBUTTONUP);
    // SAFETY: a plain call; the names are there for good.
    while unsafe { FindWindowW(w!("#32768"), PCWSTR::null()) }.is_err() {
        assert!(start.elapsed() < Duration::from_secs(10), "no menu");
        std::thread::sleep(Duration::from_millis(50));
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
    // It is there a moment after its program has started.
    let start = Instant::now();
    loop {
        let mut second = Process(example().arg(nobody).spawn().unwrap());
        std::thread::sleep(Duration::from_secs(1));
        if let Some(status) = second.0.try_wait().unwrap() {
            assert_eq!(status.code(), Some(3));
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "both are there");
    }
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
