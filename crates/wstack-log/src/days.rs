//! A file for each day.

use std::fs::File;
use std::io::{Error, Result, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::time::{self, FormatTime};

/// So many are kept.
pub const KEPT: usize = 30;
/// Of a day.
const SECONDS: u64 = 86_400;

/// As the lines of the log have it: in UTC, and the day is in front.
pub fn now() -> String {
    let mut text = String::new();
    // A clock that cannot be told is a line without a time.
    let _ = time::SystemTime.format_time(&mut Writer::new(&mut text));
    text
}

pub struct Days {
    folder: PathBuf,
    name: String,
    /// The day, and its file.
    open: Option<(u64, File)>,
    /// The name of that file.
    last: String,
}

impl Days {
    /// The folder is made when it is not there.
    pub fn new(folder: &Path, name: &str) -> Result<Self> {
        let mut days = Self {
            folder: folder.into(),
            name: name.into(),
            open: None,
            last: String::new(),
        };
        let begun = std::fs::create_dir_all(folder).and_then(|()| days.file(today()).map(drop));
        begun.map_err(|error| {
            Error::new(
                error.kind(),
                format!("no log in {}: {error}", folder.display()),
            )
        })?;
        Ok(days)
    }

    fn file(&mut self, day: u64) -> Result<&mut File> {
        // What cannot be opened at midnight is tried again with the next line.
        let is_open = self.open.take().filter(|(is, _)| *is == day);
        let (_, file) = match is_open {
            Some(open) => self.open.insert(open),
            None => {
                let now = now();
                let date = now
                    .get(..10)
                    .ok_or_else(|| Error::other("the clock has no day"))?;
                let date = format!("{}.{date}.log", self.name);
                let path = self.folder.join(&date);
                let file = File::options().create(true).append(true).open(path)?;
                self.delete_old(&date);
                self.last = date;
                self.open.insert((day, file))
            }
        };
        Ok(file)
    }

    /// Only files of this program: another one's name can begin with the same word. And never the
    /// one that is open or was so just before: a clock without a battery starts long ago, until the
    /// time is set.
    fn delete_old(&self, open: &str) {
        let Ok(files) = std::fs::read_dir(&self.folder) else {
            return;
        };
        let names = files
            .flatten()
            .filter_map(|file| file.file_name().into_string().ok());
        let mut mine: Vec<_> = names.filter(|file| is_day_of(&self.name, file)).collect();
        let many = mine.len().saturating_sub(KEPT);
        mine.retain(|file| file != open && *file != self.last);
        mine.sort_unstable();
        mine.truncate(many);
        for old in mine {
            // What somebody holds goes another day.
            let _ = std::fs::remove_file(self.folder.join(old));
        }
    }
}

impl Write for Days {
    fn write(&mut self, text: &[u8]) -> Result<usize> {
        self.file(today())?.write(text)
    }

    fn flush(&mut self) -> Result<()> {
        Ok(())
    }
}

fn today() -> u64 {
    day_of(SystemTime::now())
}

fn day_of(time: SystemTime) -> u64 {
    let since = time.duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_secs() / SECONDS)
}

/// `<name>.2027-01-31.log`
fn is_day_of(name: &str, file: &str) -> bool {
    let rest = file
        .strip_prefix(name)
        .and_then(|rest| rest.strip_prefix('.'));
    let Some(date) = rest.and_then(|rest| rest.strip_suffix(".log")) else {
        return false;
    };
    let is_right = |(place, letter): (usize, u8)| match place {
        4 | 7 => letter == b'-',
        _ => letter.is_ascii_digit(),
    };
    date.len() == 10 && date.bytes().enumerate().all(is_right)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_has_its_own_file_and_only_its_own_old_ones_go() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path().join("made/logs");
        std::fs::create_dir_all(&folder).unwrap();
        let old = |name: &str, day: usize| {
            let (month, day) = (day / 28 + 1, day % 28 + 1);
            folder.join(format!("{name}.2020-{month:02}-{day:02}.log"))
        };
        for day in 0..KEPT + 5 {
            std::fs::write(old("engine", day), "old").unwrap();
            std::fs::write(old("engine-tray", day), "old").unwrap();
        }
        let others = [
            "engine.log",
            "engine.2020-01-01.txt",
            "engine.2020x01-01.log",
        ];
        for other in others {
            std::fs::write(folder.join(other), "").unwrap();
        }
        let mut log = Days::new(&folder, "engine").unwrap();
        log.write_all(b"now\n").unwrap();
        // It is not opened for each line.
        log.last = "as it was".into();
        log.write_all(b"and ").unwrap();
        assert_eq!(log.last, "as it was");
        // The next day: its name is made of the clock, so it is the same file here.
        log.open.as_mut().unwrap().0 -= 1;
        log.write_all(b"later\n").unwrap();
        let today = folder.join(format!("engine.{}.log", &now()[..10]));
        assert_eq!(std::fs::read_to_string(today).unwrap(), "now\nand later\n");
        assert!(!old("engine", 5).exists() && old("engine", 6).exists());
        assert!(old("engine-tray", 0).exists());
        let all = std::fs::read_dir(&folder).unwrap().count();
        assert_eq!(all, KEPT + KEPT + 5 + others.len());
    }

    #[test]
    fn a_day_begins_at_midnight() {
        let at = |seconds| day_of(UNIX_EPOCH + std::time::Duration::from_secs(seconds));
        assert_eq!(
            [at(0), at(86_399), at(86_400), at(20_819 * 86_400)],
            [0, 0, 1, 20_819]
        );
        assert!(today() > 20_000);
    }

    #[test]
    fn a_clock_that_is_behind_keeps_its_file() {
        let folder = tempfile::tempdir().unwrap();
        for day in 10..KEPT {
            let later = format!("engine.2999-01-{day}.log");
            std::fs::write(folder.path().join(later), "").unwrap();
        }
        for day in 1..=KEPT - 10 {
            let later = format!("engine.2999-02-{day:02}.log");
            std::fs::write(folder.path().join(later), "").unwrap();
        }
        let mut log = Days::new(folder.path(), "engine").unwrap();
        let today = format!("engine.{}.log", &now()[..10]);
        assert!(folder.path().join(&today).exists());
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), KEPT);
        // Then the time is set: what it began with was of 1970.
        let first = "engine.1970-01-01.log";
        std::fs::rename(folder.path().join(&today), folder.path().join(first)).unwrap();
        (log.open, log.last) = (None, first.into());
        log.write_all(b"now\n").unwrap();
        for file in [first, today.as_str()] {
            assert!(folder.path().join(file).exists(), "{file}");
        }
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), KEPT);
    }

    #[test]
    fn a_folder_that_went_is_tried_again() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("logs");
        let mut log = Days::new(&folder, "engine").unwrap();
        log.open = None;
        std::fs::remove_dir_all(&folder).unwrap();
        log.write_all(b"lost\n").unwrap_err();
        std::fs::create_dir(&folder).unwrap();
        log.write_all(b"there\n").unwrap();
    }
}
