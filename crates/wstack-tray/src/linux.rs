//! Linux: GTK's loop, and a bar that shows icons.

use crate::bar::{Bar, TURN};
use crate::{Ended, Tray, Turn};
use gtk::glib::{self, ControlFlow};
use std::cell::Cell;
use std::ffi::OsStr;
use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::rc::Rc;

pub fn run<A: Clone + PartialEq + 'static>(tray: Tray<A>, turn: Turn<A>) -> io::Result<Ended> {
    // The session has this folder; without a session there is no icon either.
    let folder = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let folder = folder.ok_or_else(|| io::Error::other("XDG_RUNTIME_DIR is not set"))?;
    let mut lock = File::options();
    let lock = lock.create(true).truncate(false).write(true);
    let lock = lock.open(folder.join(format!("{}.lock", tray.name)))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            tracing::info!("this session has the icon already");
            return Ok(Ended::ThereIsOne);
        }
        Err(TryLockError::Error(error)) => return Err(error),
    }
    glib::set_prgname(Some(&tray.name));
    glib::set_application_name(tray.title.as_ref().unwrap_or(&tray.name));
    gtk::init().map_err(io::Error::other)?;
    // The usual one is shared by all icons of the library, and each would write over the others.
    let folder = folder.join(format!("{}-pictures", tray.name));
    // One that was killed leaves its own there.
    if folder.exists() {
        std::fs::remove_dir_all(&folder)?;
    }
    let mut bar = Bar::new(tray, turn, Some(&folder))?;
    let ended = Rc::new(Cell::new(Ok(Ended::ByHand)));
    let ends = Rc::clone(&ended);
    glib::timeout_add_local(TURN, move || {
        match bar.turn() {
            Ok(true) => return ControlFlow::Continue,
            Ok(false) => {}
            Err(error) => ends.set(Err(error)),
        }
        gtk::main_quit();
        ControlFlow::Break
    });
    gtk::main();
    ended.replace(Ok(Ended::ByHand))
}

/// Puts `text` where the next paste takes it from. Only while [`Tray::run`](crate::Tray::run) is
/// running, on the thread of the icon.
pub fn copy(text: &str) {
    gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD).set_text(text);
    tracing::info!(letters = text.chars().count(), "copied");
}

/// Opens the page at `url` in a browser: in a new window of Firefox when there is one, otherwise in
/// the usual browser. It stays open when the icon ends.
pub fn open(url: &str) {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let (program, before) = browser(&path, Path::is_file);
    let mut command = if is_a_service() {
        // What a service starts ends with it.
        let mut command = Command::new("systemd-run");
        command.args(["--user", "--scope", "--collect", "--quiet", "--"]);
        command.arg(&program);
        command
    } else {
        Command::new(&program)
    };
    // When it starts anew it ends with the browser, perhaps hours later.
    tracing::info!(url, program = %program.display(), "opening");
    match command.args(before).arg(url).spawn() {
        Ok(mut child) => {
            let url = url.to_owned();
            // A browser that is there already is only told the address, and this one ends at once.
            std::thread::spawn(move || {
                let ended = child.wait();
                if ended.as_ref().is_ok_and(ExitStatus::success) {
                    tracing::info!(url, "opened");
                } else {
                    tracing::error!(url, program = %program.display(), ?ended, "nothing opened");
                }
            });
        }
        Err(error) => tracing::error!(url, program = %program.display(), %error, "nothing opened"),
    }
}

/// The program that opens an address, and what is written before the address. A session may not
/// have the folder of the snaps on its `path`.
fn browser(path: &OsStr, is_there: impl Fn(&Path) -> bool) -> (PathBuf, &'static [&'static str]) {
    let folders = std::env::split_paths(path).chain(["/snap/bin".into()]);
    let mut firefox = folders.map(|folder| folder.join("firefox"));
    match firefox.find(|program| is_there(program)) {
        Some(firefox) => (firefox, &["--new-window"]),
        None => ("xdg-open".into(), &[]),
    }
}

/// Whether systemd started this very process.
fn is_a_service() -> bool {
    std::env::var("SYSTEMD_EXEC_PID").is_ok_and(|id| id == std::process::id().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn firefox_is_found_also_when_its_folder_is_not_on_the_path() {
        let browser = |there: &'static str| {
            let is_there = move |program: &Path| program == Path::new(there);
            browser("/usr/bin:/bin".as_ref(), is_there)
        };
        let new_window: &[&str] = &["--new-window"];
        for firefox in ["/bin/firefox", "/snap/bin/firefox"] {
            assert_eq!(browser(firefox), (firefox.into(), new_window));
        }
        assert_eq!(browser("/usr/bin/xdg-open"), ("xdg-open".into(), &[][..]));
    }
}
