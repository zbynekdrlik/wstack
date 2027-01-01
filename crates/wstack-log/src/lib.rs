//! The log of a program: a file for each day in a folder, or the console. An installed program on
//! Windows has no console, and under systemd the console is the journal.
//!
//! ```no_run
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let folder = std::path::Path::new(r"C:\ProgramData\Example\logs");
//! // What still waits is written when this is dropped, so it stays until the end of `main`.
//! let _log = wstack_log::start("example", env!("CARGO_PKG_VERSION"), Some(folder), "info")?;
//! tracing::info!("the page is there");
//! # Ok(())
//! # }
//! ```

mod days;
mod queue;

use std::io::{IsTerminal, Result};
use std::path::Path;
use std::time::Duration;

use tracing_subscriber::EnvFilter;

use days::Days;
use queue::Queue;

/// A disk that takes longer is not waited for.
const WAIT: Duration = Duration::from_secs(2);

/// The log that was begun. Dropping it waits until all is on the disk, 2 s at the longest.
#[derive(Debug)]
#[must_use = "what still waits is written when it is dropped"]
pub struct Log(Option<Queue>);

impl Log {
    /// Waits until all that was said is on the disk, 2 s at the longest: for a program that ends
    /// with [`std::process::exit`], which drops nothing.
    pub fn flush(&self) {
        if let Some(queue) = &self.0 {
            queue.flush(WAIT);
        }
    }
}

impl Drop for Log {
    fn drop(&mut self) {
        self.flush();
    }
}

/// Begins the log of the program `name`, once in a program, and says its version.
///
/// - With a folder, which is made when it is not there, it goes to `<name>.<date>.log`, and 30 days
///   are kept. The date is that of UTC. No thread waits for the disk; when it does not follow, lines
///   are left out and the next one says how many.
/// - Without one it goes to the standard error, and nobody needs to take it there.
///
/// How much is told is said by `RUST_LOG`, and without it by `filter`, for example
/// `info,example=debug`.
///
/// A panic is told too, whatever the filter says, and is on the disk before the program ends, also
/// with `panic = "abort"`. Only a disk that stands still for 2 s is not waited for.
///
/// # Errors
///
/// No file can be written in the folder, or `filter` is none. Nothing was begun then.
///
/// # Panics
///
/// When the program has a log already.
pub fn start(name: &str, version: &str, folder: Option<&Path>, filter: &str) -> Result<Log> {
    let filter = match EnvFilter::try_from_default_env() {
        Ok(filter) => filter,
        Err(_) => EnvFilter::try_new(filter).map_err(std::io::Error::other)?,
    };
    // It would panic when nobody takes the log any more.
    let log = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .log_internal_errors(false);
    let queue = match folder {
        Some(folder) => {
            let queue = Queue::new(Days::new(folder, name)?)?;
            log.with_ansi(false).with_writer(queue.clone()).init();
            Some(queue)
        }
        None => {
            let colours = std::io::stderr().is_terminal();
            log.with_ansi(colours).with_writer(std::io::stderr).init();
            None
        }
    };
    tell_panics(name, queue.clone());
    tracing::info!(version, "{name} starts");
    Ok(Log(queue))
}

/// Past the filter, which may let nothing of this part through, and past a queue that is full.
fn tell_panics(name: &str, queue: Option<Queue>) {
    let before = std::panic::take_hook();
    let name = name.to_owned();
    std::panic::set_hook(Box::new(move |panic| {
        if let Some(queue) = &queue {
            let thread = std::thread::current();
            let thread = thread.name().unwrap_or("without a name");
            let line = format!("{} ERROR {name}: thread {thread}: {panic}\n", days::now());
            // The program can end as soon as this returns.
            queue.say_and_wait(line.into(), WAIT);
        }
        // Without a folder it is the text of Rust that is on the console.
        before(panic);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_cannot_begin_is_told_with_the_folder() {
        let folder = tempfile::tempdir().unwrap();
        let taken = folder.path().join("taken");
        std::fs::write(&taken, "").unwrap();
        let why = start("engine", "1", Some(&taken), "info").unwrap_err();
        assert!(why.to_string().contains("taken"), "{why}");
        start("engine", "1", None, "no=such=filter").unwrap_err();
    }
}
