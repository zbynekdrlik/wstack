//! A file for each version of an application, so that one can go back to the version before.

use std::ffi::OsStr;
use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::de::DeserializeOwned;

use crate::{Keep, Pace, replace, why};

/// What [`Keep::of_version`] has found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Newest<T> {
    /// `None` when there is no file, or when none of them reads: then `unread` has them all.
    pub state: Option<T>,
    /// The file that it is from.
    pub from: Option<PathBuf>,
    /// Newer than that one, and this version cannot read them, the newest first. So the settings are
    /// older than the last ones, and the application should say so. They stay where they are.
    pub unread: Vec<Unread>,
}

/// A file that does not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unread {
    pub file: PathBuf,
    /// It has nothing of what is in the file.
    pub why: String,
}

impl Keep {
    /// As [`Keep::open`], for an application whose versions can be gone back from. Each version
    /// writes a file of its own beside `file`, such as `settings.1.2.3.json` for `settings.json`. It
    /// begins with the newest state that it can read, of whatever version, or of `file` itself, which
    /// is never written. Nothing that is there is changed or moved by this.
    ///
    /// The newest is the one that was written last. So a file that somebody puts there by hand needs
    /// to have a later time than the others, or they have to go.
    ///
    /// Who goes on with a default although there are files writes it at its next change, and it is
    /// then the newest one for the version before, too. Its own file that did not read is put aside
    /// before that, with `.unreadable` and a number behind its name.
    ///
    /// # Errors
    ///
    /// `version` is not three numbers with dots between, or the folder cannot be read.
    pub fn of_version<T: DeserializeOwned>(
        file: &Path,
        version: &str,
        pace: Pace,
    ) -> Result<(Self, Newest<T>)> {
        let no = |what: &str| Error::new(ErrorKind::InvalidInput, what.to_owned());
        let name = file.file_name().and_then(OsStr::to_str);
        let name = name.ok_or_else(|| no("the file has no name that is text"))?;
        numbers(version).ok_or_else(|| no(&format!("'{version}' is no version")))?;
        let own = of(name, version);
        let files = files(file, name, &own)?;

        let mut newest = Newest {
            state: None,
            from: None,
            unread: Vec::new(),
        };
        let mut written = None;
        for one in &files {
            match read(&one.file) {
                Ok((content, state)) => {
                    written = Some(content);
                    newest.state = Some(state);
                    newest.from = Some(one.file.clone());
                    break;
                }
                Err(why) => newest.unread.push(Unread {
                    file: one.file.clone(),
                    why,
                }),
            }
        }
        let keep = Self {
            file: replace::behind_links(&file.with_file_name(&own)),
            pace,
            written,
            changed: None,
            is_damaged: newest.unread.iter().any(|one| one.file.ends_with(&own)),
            others: files.iter().find(|one| !one.is_own).map(|one| one.written),
        };
        Ok((keep, newest))
    }
}

struct One {
    file: PathBuf,
    written: SystemTime,
    is_own: bool,
    version: Option<[u64; 3]>,
}

/// The newest first.
fn files(file: &Path, name: &str, own: &str) -> Result<Vec<One>> {
    let folder = replace::folder_of(file);
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(crate::named(folder, &error)),
    };
    let mut all = Vec::new();
    for entry in entries {
        let entry = entry?.file_name();
        let Some(entry) = entry.to_str() else {
            continue;
        };
        let version = version_in(name, entry);
        if entry != name && version.is_none() {
            continue;
        }
        let file = file.with_file_name(entry);
        // A link that leads nowhere is none.
        let Ok(written) = std::fs::metadata(&file).and_then(|about| about.modified()) else {
            continue;
        };
        all.push(One {
            is_own: entry == own,
            file,
            written,
            version,
        });
    }
    // The time decides, and only when it is the same the rest does.
    all.sort_by_key(|one| std::cmp::Reverse((one.written, one.is_own, one.version)));
    Ok(all)
}

fn read<T: DeserializeOwned>(file: &Path) -> std::result::Result<(Vec<u8>, T), String> {
    let content = std::fs::read(file).map_err(|error| error.to_string())?;
    let state = serde_json::from_slice(&content).map_err(|error| why(&error))?;
    Ok((content, state))
}

/// `settings.json` of 1.2.3 is `settings.1.2.3.json`.
fn of(name: &str, version: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, end)) => format!("{stem}.{version}.{end}"),
        None => format!("{name}.{version}"),
    }
}

/// The version whose file `entry` is. A copy that somebody has named otherwise is none.
fn version_in(name: &str, entry: &str) -> Option<[u64; 3]> {
    let (stem, end) = match name.rsplit_once('.') {
        Some((stem, end)) => (stem, format!(".{end}")),
        None => (name, String::new()),
    };
    let rest = entry.strip_prefix(stem)?.strip_prefix('.')?;
    numbers(rest.strip_suffix(&*end)?)
}

fn numbers(version: &str) -> Option<[u64; 3]> {
    let number = |part: &str| {
        let is_number = part.bytes().all(|byte| byte.is_ascii_digit());
        part.parse().ok().filter(|_| is_number)
    };
    let all: Option<Vec<u64>> = version.split('.').map(number).collect();
    all?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::time::{Duration, Instant};

    use serde::{Deserialize, Serialize};
    use tempfile::TempDir;

    use super::*;

    const PACE: Pace = Pace {
        rest: Duration::ZERO,
        most: Duration::ZERO,
    };

    /// Of 1.0.0, which knows no other field.
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Old {
        fader: u32,
    }

    /// Of 1.1.0, which can read the one before.
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct New {
        fader: u32,
        #[serde(default)]
        pan: u32,
    }

    fn open<T: DeserializeOwned>(folder: &TempDir, version: &str) -> (Keep, Newest<T>) {
        Keep::of_version(&folder.path().join("set.json"), version, PACE).unwrap()
    }

    fn write<T: Serialize + DeserializeOwned>(keep: &mut Keep, state: T) {
        keep.write(&state, Instant::now()).unwrap();
    }

    fn names(folder: &TempDir) -> Vec<String> {
        let entries = fs::read_dir(folder.path()).unwrap();
        let mut names: Vec<_> = entries
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn time(folder: &TempDir, name: &str, time: SystemTime) {
        let file = File::options().write(true).open(folder.path().join(name));
        file.unwrap().set_modified(time).unwrap();
    }

    /// The state, the name of its file, and the names of those that do not read.
    fn found<T>(newest: Newest<T>) -> (Option<T>, String, Vec<String>) {
        let name = |file: &Path| file.file_name().unwrap().to_str().unwrap().to_owned();
        let from = newest.from.as_deref().map(name).unwrap_or_default();
        let unread = newest.unread.iter().map(|one| name(&one.file)).collect();
        (newest.state, from, unread)
    }

    #[test]
    fn there_and_back_and_there_again() {
        let folder = tempfile::tempdir().unwrap();
        let (mut keep, newest) = open::<Old>(&folder, "1.0.0");
        assert_eq!(found(newest), (None, String::new(), vec![]));
        write(&mut keep, Old { fader: 1 });

        // The next one goes on with it, and writes one of its own.
        let (mut keep, newest) = open::<New>(&folder, "1.1.0");
        let state = Some(New { fader: 1, pan: 0 });
        assert_eq!(found(newest), (state, "set.1.0.0.json".into(), vec![]));
        write(&mut keep, New { fader: 2, pan: 3 });
        assert_eq!(names(&folder), ["set.1.0.0.json", "set.1.1.0.json"]);

        // The way back: the last one that it can read, as often as it starts.
        for _ in 0..2 {
            let (_, newest) = open::<Old>(&folder, "1.0.0");
            let why = &newest.unread[0].why;
            assert!(why.starts_with("something in it is not"), "{why}");
            let unread = vec!["set.1.1.0.json".into()];
            let state = Some(Old { fader: 1 });
            assert_eq!(found(newest), (state, "set.1.0.0.json".into(), unread));
        }
        let (mut keep, _) = open::<Old>(&folder, "1.0.0");
        write(&mut keep, Old { fader: 4 });
        // What was newer is not any more.
        let (_, newest) = open::<Old>(&folder, "1.0.0");
        let state = Some(Old { fader: 4 });
        assert_eq!(found(newest), (state, "set.1.0.0.json".into(), vec![]));

        // There again: what was set last counts, and not what this version wrote itself.
        let (_, newest) = open::<New>(&folder, "1.1.0");
        let state = Some(New { fader: 4, pan: 0 });
        assert_eq!(found(newest), (state, "set.1.0.0.json".into(), vec![]));
        assert_eq!(names(&folder), ["set.1.0.0.json", "set.1.1.0.json"]);
    }

    #[test]
    fn what_the_next_version_can_not_read_is_there_for_the_one_before() {
        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct Other {
            volume: u32,
        }
        let folder = tempfile::tempdir().unwrap();
        write(&mut open::<Old>(&folder, "1.0.0").0, Old { fader: 1 });
        let (_, newest) = open::<Other>(&folder, "2.0.0");
        let unread = vec!["set.1.0.0.json".into()];
        assert_eq!(found(newest), (None, String::new(), unread));
        let (_, newest) = open::<Old>(&folder, "1.0.0");
        assert_eq!(newest.state, Some(Old { fader: 1 }));
    }

    #[test]
    fn a_file_that_a_person_has_put_there_is_taken_and_never_written() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("set.json");
        fs::write(&file, r#"{"fader":7}"#).unwrap();
        // None of a version: a copy, one that was put aside, and one of something else.
        for name in [
            "set.old.json",
            "set.1.0.0.json.unreadable1",
            "set.1.0.0.json.new",
            "set.1.0.json",
            "set.+1.0.0.json",
            "reset.1.0.0.json",
            "set1.0.0.json",
        ] {
            fs::write(folder.path().join(name), r#"{"fader":9}"#).unwrap();
        }
        let (mut keep, newest) = open::<Old>(&folder, "1.0.0");
        let state = Some(Old { fader: 7 });
        assert_eq!(found(newest), (state, "set.json".into(), vec![]));
        // The same is not written again.
        keep.write(&Old { fader: 8 }, Instant::now()).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), r#"{"fader":7}"#);
        let (_, newest) = open::<Old>(&folder, "1.0.0");
        assert_eq!(newest.state, Some(Old { fader: 8 }));
    }

    #[test]
    fn a_clock_that_was_set_back_brings_no_old_state_back() {
        let folder = tempfile::tempdir().unwrap();
        write(&mut open::<Old>(&folder, "1.0.0").0, Old { fader: 1 });
        let later = SystemTime::now() + Duration::from_secs(9_000);
        time(&folder, "set.1.0.0.json", later);
        let (mut keep, _) = open::<New>(&folder, "1.1.0");
        for fader in [2, 3] {
            write(&mut keep, New { fader, pan: 0 });
            let (_, newest) = open::<New>(&folder, "1.1.0");
            let state = Some(New { fader, pan: 0 });
            assert_eq!(found(newest), (state, "set.1.1.0.json".into(), vec![]));
        }
    }

    #[test]
    fn of_the_same_time_the_own_one_counts_and_then_the_higher_version() {
        let folder = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        for (name, fader) in [
            ("set.json", 0),
            ("set.1.9.0.json", 1),
            ("set.1.10.0.json", 2),
            ("set.1.2.0.json", 3),
        ] {
            let text = format!(r#"{{"fader":{fader}}}"#);
            fs::write(folder.path().join(name), text).unwrap();
            time(&folder, name, now);
        }
        let taken = |version| open::<Old>(&folder, version).1.state.unwrap().fader;
        assert_eq!((taken("1.2.0"), taken("1.3.0")), (3, 2));
    }

    #[test]
    fn the_own_one_that_does_not_read_is_put_aside_at_the_first_write() {
        let folder = tempfile::tempdir().unwrap();
        write(&mut open::<Old>(&folder, "1.0.0").0, Old { fader: 1 });
        let own = folder.path().join("set.1.0.0.json");
        fs::write(&own, "by hand").unwrap();
        for _ in 0..2 {
            let (_, newest) = open::<Old>(&folder, "1.0.0");
            assert_eq!(newest.unread[0].why, "it is no JSON, line 1 column 1");
            assert_eq!((newest.state, newest.from), (None, None));
        }
        assert_eq!(names(&folder), ["set.1.0.0.json"]);
        let (mut keep, _) = open::<Old>(&folder, "1.0.0");
        for fader in [2, 3] {
            write(&mut keep, Old { fader });
        }
        let aside = folder.path().join("set.1.0.0.json.unreadable1");
        assert_eq!(fs::read_to_string(aside).unwrap(), "by hand");
        let all = ["set.1.0.0.json", "set.1.0.0.json.unreadable1"];
        assert_eq!(names(&folder), all);
        assert_eq!(
            open::<Old>(&folder, "1.0.0").1.state,
            Some(Old { fader: 3 })
        );
    }

    #[test]
    fn what_cannot_be_read_at_all_is_passed_by() {
        let folder = tempfile::tempdir().unwrap();
        write(&mut open::<Old>(&folder, "1.0.0").0, Old { fader: 1 });
        fs::create_dir(folder.path().join("set.1.1.0.json")).unwrap();
        let later = SystemTime::now() + Duration::from_secs(9);
        #[cfg(unix)]
        File::open(folder.path().join("set.1.1.0.json"))
            .unwrap()
            .set_modified(later)
            .unwrap();
        let _ = later;
        let (_, newest) = open::<Old>(&folder, "1.0.0");
        assert_eq!(newest.state, Some(Old { fader: 1 }));
        #[cfg(unix)]
        assert_eq!(newest.unread.len(), 1);
    }

    #[test]
    fn a_name_without_an_end_and_what_is_no_version() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("none/state");
        let open = |version| Keep::of_version::<Old>(&file, version, PACE);
        let (mut keep, newest) = open("1.0.0").unwrap();
        assert_eq!(found(newest), (None, String::new(), vec![]));
        fs::create_dir(folder.path().join("none")).unwrap();
        write(&mut keep, Old { fader: 1 });
        assert!(folder.path().join("none/state.1.0.0").exists());
        assert_eq!(open("2.0.0").unwrap().1.state, Some(Old { fader: 1 }));
        for version in [
            "", "1.0", "1.0.0.0", "1.0.x", "1.0.0-rc", "../1.0.0", "1..0",
        ] {
            let why = open(version).unwrap_err();
            assert_eq!(why.to_string(), format!("'{version}' is no version"));
        }
        let none = Keep::of_version::<Old>(Path::new("/"), "1.0.0", PACE);
        assert_eq!(none.unwrap_err().kind(), ErrorKind::InvalidInput);
        fs::write(folder.path().join("file"), "").unwrap();
        let in_a_file = folder.path().join("file/state");
        let why = Keep::of_version::<Old>(&in_a_file, "1.0.0", PACE).unwrap_err();
        assert!(why.to_string().contains("file: "), "{why}");
    }
}
