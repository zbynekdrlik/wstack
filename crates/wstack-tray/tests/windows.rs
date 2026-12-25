//! The icon as somebody has it: the example runs in the session of the tests.
#![cfg(windows)]

use std::process::{Child, Command};
use std::time::{Duration, Instant};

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
    let start = Instant::now();
    assert_eq!(end(), Some(0));
    assert!(first.0.wait().unwrap().success());
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "it was told at once"
    );
    assert_eq!(end(), Some(4));
}
