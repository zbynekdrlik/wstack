//! The icon as somebody has it: the example runs in the session of the tests.
#![cfg(windows)]

use std::process::{Child, Command};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, PostMessageW, WM_RBUTTONDOWN, WM_RBUTTONUP,
};
use windows::core::{PCWSTR, w};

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

/// As a click with the right button does. While the menu is open the icon hears nothing else.
#[allow(unsafe_code)] // Windows' own functions
fn open_menu() {
    /// What the library is told of the mouse with.
    const OF_THE_MOUSE: u32 = 6002;
    let start = Instant::now();
    // SAFETY: plain calls; the names are there for good.
    unsafe {
        let icon = FindWindowW(w!("tray_icon_app"), PCWSTR::null()).unwrap();
        for button in [WM_RBUTTONDOWN, WM_RBUTTONUP] {
            let button = LPARAM(button as isize);
            PostMessageW(Some(icon), OF_THE_MOUSE, WPARAM(0), button).unwrap();
        }
        while FindWindowW(w!("#32768"), PCWSTR::null()).is_err() {
            assert!(start.elapsed() < Duration::from_secs(10), "no menu");
            std::thread::sleep(Duration::from_millis(50));
        }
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
    open_menu();
    let start = Instant::now();
    assert_eq!(end(), Some(0));
    assert!(first.0.wait().unwrap().success());
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "it was told at once"
    );
    assert_eq!(end(), Some(4));
}
