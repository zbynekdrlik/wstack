//! A small application that the tests install: a server, an icon and a program that stays, in one
//! file, which goes by its name. What is beside it says how it behaves.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{env, fs, process, thread};

fn main() {
    let own = env::current_exe().expect("a program has a path");
    let folder = own.parent().expect("a file is in a folder").to_owned();
    let args: Vec<_> = env::args().collect();
    let root = args.iter().position(|arg| arg == "--root");
    let root = PathBuf::from(root.map_or("", |at| &args[at + 1]));
    let name = own.file_stem().unwrap_or_default().to_string_lossy();
    match &*name {
        "sample" => serve(&folder, &root),
        "sample-icon" => icon(&folder, args.iter().any(|arg| arg == "--end")),
        _ => loop {
            thread::sleep(Duration::from_secs(60));
        },
    }
}

fn serve(folder: &Path, root: &Path) {
    if folder.join("broken").exists() {
        process::exit(3);
    }
    let settings = fs::read_to_string(root.join("config.toml")).expect("there are settings");
    let port = settings
        .lines()
        .find_map(|line| line.strip_prefix("port = "));
    let port: u16 = port.and_then(|it| it.parse().ok()).expect("a port");
    let version = fs::read_to_string(folder.join("version.txt")).expect("a version");
    // It may write there.
    fs::write(root.join("logs/sample.log"), &version).expect("the log is written");
    let socket = TcpListener::bind(("127.0.0.1", port)).expect("the port is free");
    for asked in socket.incoming() {
        let Ok(mut asked) = asked else { continue };
        let mut head = [0; 2048];
        let read = asked.read(&mut head).unwrap_or(0);
        let text = format!(r#"{{"version":"{version}","state":"on"}}"#);
        let _ = write!(
            asked,
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
            text.len()
        );
        drop(asked);
        if head[..read].starts_with(b"POST /api/stop") {
            fs::write(root.join("logs/stopped.log"), &version).expect("the log is written");
            process::exit(0);
        }
    }
}

/// Ends when it is started a second time with `--end`.
fn icon(folder: &Path, is_end: bool) {
    let logs = folder.join("../../logs");
    let word = logs.join("end");
    if is_end {
        fs::write(word, "").expect("the word is written");
        return;
    }
    let _ = fs::remove_file(&word);
    while !word.exists() {
        thread::sleep(Duration::from_millis(100));
    }
    fs::write(logs.join("icon.log"), "ended by itself").expect("the log is written");
}
