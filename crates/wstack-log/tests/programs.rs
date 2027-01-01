//! A log is begun once in a program, so each test begins a program of its own: this one again.

use std::path::Path;
use std::process::{Command, ExitStatus, Stdio, abort, exit};

const CHILD: &str = "WSTACK_LOG_TEST";

/// Runs the test of this name again as a program, which does `this` and ends.
fn program(name: &str, console: Stdio, this: impl FnOnce(&Path)) -> (ExitStatus, String, String) {
    if let Some(folder) = std::env::var_os(CHILD) {
        this(Path::new(&folder));
        exit(0);
    }
    let folder = tempfile::tempdir().unwrap();
    let logs = folder.path().join("made/logs");
    let program = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env(CHILD, &logs)
        .env_remove("RUST_LOG")
        .stdout(Stdio::null())
        .stderr(console)
        .spawn()
        .unwrap();
    let ended = program.wait_with_output().unwrap();
    let mut files = std::fs::read_dir(&logs).into_iter().flatten();
    let text = files.next().map(|file| {
        let file = file.unwrap();
        let name = file.file_name().into_string().unwrap();
        assert!(
            name.starts_with("engine.20") && name.ends_with(".log"),
            "{name}"
        );
        std::fs::read_to_string(file.path()).unwrap()
    });
    assert!(files.next().is_none());
    let console = String::from_utf8(ended.stderr).unwrap();
    (ended.status, text.unwrap_or_default(), console)
}

#[test]
fn all_is_in_the_file_when_a_panic_ends_the_program() {
    let name = "all_is_in_the_file_when_a_panic_ends_the_program";
    let (status, text, console) = program(name, Stdio::piped(), |folder| {
        let log = wstack_log::start("engine", "1.2.3", Some(folder), "info,quiet=warn").unwrap();
        for number in 0..5_000 {
            tracing::info!(number, "a line");
        }
        tracing::debug!("not wanted");
        tracing::info!(target: "quiet", "not wanted");
        let sound = std::thread::Builder::new().name("sound".into());
        let ended = sound.spawn(|| panic!("the sound stopped")).unwrap().join();
        assert!(ended.is_err());
        // As in a program that is built with `panic = "abort"`.
        std::mem::forget(log);
        abort();
    });
    assert!(!status.success());
    for told in [
        "engine starts",
        "1.2.3",
        "number=4999",
        "the sound stopped",
        "sound",
    ] {
        assert!(text.contains(told), "{told} is not in the log");
    }
    assert_eq!(
        text.lines().filter(|line| line.contains("a line")).count(),
        5_000
    );
    assert!(!text.contains("not wanted") && !text.contains('\u{1b}'));
    assert!(console.contains("the sound stopped"), "{console}");
}

/// Errors from everywhere before the fault, more than the disk takes.
#[test]
fn a_panic_in_a_storm_of_lines_is_in_the_file() {
    let name = "a_panic_in_a_storm_of_lines_is_in_the_file";
    let (_, text, _) = program(name, Stdio::null(), |folder| {
        let log = wstack_log::start("engine", "1", Some(folder), "info").unwrap();
        for _ in 0..8 {
            std::thread::spawn(|| {
                loop {
                    tracing::error!("an error");
                }
            });
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
        drop(std::thread::spawn(|| panic!("the sound stopped")).join());
        std::mem::forget(log);
        abort();
    });
    assert!(text.contains("the sound stopped"));
    assert!(text.contains("lines are missing here"), "it was no storm");
}

#[test]
fn a_filter_does_not_hide_a_panic() {
    let name = "a_filter_does_not_hide_a_panic";
    let (_, text, _) = program(name, Stdio::null(), |folder| {
        let _log = wstack_log::start("engine", "1", Some(folder), "other=debug").unwrap();
        drop(std::thread::spawn(|| panic!("the sound stopped")).join());
    });
    assert_eq!(text.lines().count(), 2, "{text}");
    assert!(text.contains("ERROR engine: ") && text.contains("the sound stopped"));
}

fn ends(name: &str, how: impl FnOnce(wstack_log::Log)) {
    let (status, text, console) = program(name, Stdio::piped(), |folder| {
        let log = wstack_log::start("engine", "1", Some(folder), "info").unwrap();
        for number in 0..5_000 {
            tracing::info!(number, "a line");
        }
        how(log);
    });
    assert!(status.success());
    assert!(text.contains("number=4999"));
    assert_eq!(console, "");
}

#[test]
fn all_is_in_the_file_at_an_ordinary_end() {
    ends("all_is_in_the_file_at_an_ordinary_end", drop);
}

#[test]
fn all_is_in_the_file_of_a_program_that_drops_nothing() {
    let name = "all_is_in_the_file_of_a_program_that_drops_nothing";
    ends(name, |log| {
        log.flush();
        exit(0);
    });
}

#[test]
fn without_a_folder_it_is_on_the_console() {
    let name = "without_a_folder_it_is_on_the_console";
    let (status, text, console) = program(name, Stdio::piped(), |_| {
        let _log = wstack_log::start("engine", "1", None, "info").unwrap();
        tracing::info!("the device is there");
        drop(std::thread::spawn(|| panic!("the sound stopped")).join());
    });
    assert!(status.success());
    assert_eq!(text, "");
    for told in ["engine starts", "the device is there", "the sound stopped"] {
        assert!(console.contains(told), "{told} is not in {console}");
    }
    assert!(!console.contains('\u{1b}'), "colours without a terminal");
}

/// As when the journal is started again.
#[cfg(unix)]
#[test]
fn nobody_has_to_take_the_log() {
    let name = "nobody_has_to_take_the_log";
    let (read, write) = std::io::pipe().unwrap();
    drop(read);
    let (status, ..) = program(name, write.into(), |_| {
        let _log = wstack_log::start("engine", "1", None, "info").unwrap();
        for _ in 0..3 {
            tracing::info!("the device is there");
        }
    });
    assert!(status.success());
}
