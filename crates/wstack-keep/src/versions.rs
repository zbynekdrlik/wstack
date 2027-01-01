//! A file for each version of an application, so that one can go back to the version before.

use std::ffi::OsStr;
use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::de::DeserializeOwned;

use crate::{Keep, Pace, replace, why};

/// What [`Keep::of_version`] or [`Keep::of_version_that`] has found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Newest<T> {
    /// `None` when there is no file, or when none of them reads and fits: then `unread` has them all.
    pub state: Option<T>,
    /// The file that it is from.
    pub from: Option<PathBuf>,
    /// Newer than that one, and this version cannot read them or refuses them, the newest first. So the settings are
    /// older than the last ones, and the application should say so. They stay where they are.
    pub unread: Vec<Unread>,
    /// The file that this version wrote itself, when another one has written since. What only this
    /// version knows is there and not in the state.
    pub own: Option<PathBuf>,
}

/// A file that has something else than this version's state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unread {
    pub file: PathBuf,
    /// It has nothing of what is in the file, or it is what the application's own check has said.
    pub why: String,
}

impl Keep {
    /// As [`Keep::open`], for an application whose versions can be gone back from. Each version
    /// writes a file of its own beside `file`, such as `settings.1.2.3.json` for `settings.json`. It
    /// begins with the newest state that it can read, of whatever version, or of `file` itself, which
    /// is never written. Nothing that is there is changed or moved by this.
    ///
    /// The newest is the one that was written last. So a file that somebody puts there by hand needs
    /// to have a later time than the others, or they have to go; and who copies the folder has to
    /// copy the times, too. Where `file` is a link, the others lie where it leads; as
    /// long as nothing is there, that is told as a file that does not read, since a disk may be missing.
    ///
    /// Who goes on with a default although there are files writes it at its next change, and it is
    /// then the newest one for the version before, too. When the state is not from this version's own
    /// file, the first write keeps what is there, with `.old` and a number behind its name. Nine are
    /// kept, and then the last gives way.
    ///
    /// # Errors
    ///
    /// `version` is not three numbers with dots between. Or the folder or a file may be there and
    /// cannot be read: the disk, or whose it is. Do not go on as if there were none, it would be the
    /// newest from then on.
    pub fn of_version<T: DeserializeOwned>(
        file: &Path,
        version: &str,
        pace: Pace,
    ) -> Result<(Self, Newest<T>)> {
        Self::of_version_that(file, version, pace, |_| Ok(()))
    }

    /// As [`Keep::of_version`], and a state has to fit, too: another version may have written one
    /// that reads and is beyond what this one allows. `fits` says why it does not. Such a file is
    /// passed by like one that does not read, with these words, and the next one is looked at.
    ///
    /// It should refuse only what this version can never use. The next file can be of long ago, so
    /// what does not fit any more for another reason, such as a part that is gone from a set-up, is
    /// better left out by the application afterwards. [`Keep::write`] does not ask it: a state that
    /// is beyond the limits is written, and passed by at the next start.
    ///
    /// # Errors
    ///
    /// As [`Keep::of_version`]. A state that does not fit is none.
    pub fn of_version_that<T: DeserializeOwned>(
        file: &Path,
        version: &str,
        pace: Pace,
        fits: impl Fn(&T) -> std::result::Result<(), String>,
    ) -> Result<(Self, Newest<T>)> {
        let given = file;
        let file = &replace::behind_links(given);
        // To a disk that is not there just now, when its folder is missing.
        let is_linked = file != given;
        let no = |what: &str| Error::new(ErrorKind::InvalidInput, what.to_owned());
        let name = file.file_name().and_then(OsStr::to_str);
        let name = name.ok_or_else(|| no("the file has no name that is text"))?;
        numbers(version).ok_or_else(|| no(&format!("'{version}' is no version")))?;
        let own = of(name, version);
        let files = files(file, name, &own, is_linked)?;
        let own = file.with_file_name(own);

        let mut newest = Newest {
            state: None,
            from: None,
            unread: Vec::new(),
            own: None,
        };
        let mut written = None;
        for one in &files {
            let file = one.file.clone();
            let content = match replace::read(&file) {
                Ok(content) => content,
                // Of a disk that is not there just now.
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    let why = NOWHERE.into();
                    newest.unread.push(Unread { file, why });
                    continue;
                }
                Err(error) => return Err(crate::named(&file, &error)),
            };
            let state = serde_json::from_slice(&content).map_err(|error| why(&error));
            match state.and_then(|state| fits(&state).map(|()| state)) {
                Ok(state) => {
                    written = Some(content);
                    newest.state = Some(state);
                    newest.from = Some(file);
                    break;
                }
                Err(why) => newest.unread.push(Unread { file, why }),
            }
        }
        // The place where a disk comes is there without it, and empty.
        if files.is_empty() && is_linked {
            newest.unread.push(Unread {
                file: given.into(),
                why: NOWHERE.into(),
            });
        }
        let is_passed = files.iter().any(|one| one.is_own) && newest.from.as_ref() != Some(&own);
        if is_passed && newest.unread.iter().all(|one| one.file != own) {
            newest.own = Some(own.clone());
        }
        let keep = Self {
            file: replace::behind_links(&own),
            pace,
            written,
            changed: None,
            is_passed: is_passed && own.exists(),
            others: files.iter().find(|one| !one.is_own).map(|one| one.written),
        };
        Ok((keep, newest))
    }
}

const NOWHERE: &str = "it is a link that leads nowhere";

struct One {
    file: PathBuf,
    written: SystemTime,
    is_own: bool,
    version: Option<[u64; 3]>,
}

/// The newest first.
fn files(file: &Path, name: &str, own: &str, is_linked: bool) -> Result<Vec<One>> {
    let folder = replace::folder_of(file);
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound && !is_linked => return Ok(Vec::new()),
        Err(error) => return Err(crate::named(folder, &error)),
    };
    let mut all = Vec::new();
    for entry in entries {
        let entry = entry?.file_name();
        let Some(entry) = entry.to_str() else {
            continue;
        };
        let is = |name| alike(entry, cfg!(windows)) == alike(name, cfg!(windows));
        let version = version_in(&alike(name, cfg!(windows)), &alike(entry, cfg!(windows)));
        if !is(name) && version.is_none() {
            continue;
        }
        let is_own = is(own);
        // By the name that the rest here has for it.
        let file = file.with_file_name(if is_own { own } else { entry });
        let about = match std::fs::metadata(&file) {
            Err(error) if error.kind() == ErrorKind::NotFound => std::fs::symlink_metadata(&file),
            about => about,
        };
        let about = about.map_err(|error| crate::named(&file, &error))?;
        if about.is_dir() {
            continue;
        }
        all.push(One {
            is_own,
            file,
            written: about.modified()?,
            version,
        });
    }
    // The time decides, and only when it is the same the rest does.
    all.sort_by_key(|one| std::cmp::Reverse((one.written, one.is_own, one.version)));
    Ok(all)
}

/// On Windows `Settings.json` is the same file as `settings.json`.
fn alike(name: &str, is_windows: bool) -> String {
    if is_windows {
        name.to_ascii_lowercase()
    } else {
        name.to_owned()
    }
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
        let aside = folder.path().join("set.1.0.0.json.old1");
        assert_eq!(fs::read_to_string(aside).unwrap(), "by hand");
        let all = ["set.1.0.0.json", "set.1.0.0.json.old1"];
        assert_eq!(names(&folder), all);
        assert_eq!(
            open::<Old>(&folder, "1.0.0").1.state,
            Some(Old { fader: 3 })
        );
    }

    #[test]
    fn one_that_reads_and_does_not_fit_is_passed_by() {
        let folder = tempfile::tempdir().unwrap();
        let open_to = |version, most| {
            let file = folder.path().join("set.json");
            Keep::of_version_that(&file, version, PACE, |state: &Old| {
                let fits = state.fader <= most;
                fits.then_some(())
                    .ok_or(format!("a fader at {}", state.fader))
            })
            .unwrap()
        };
        write(&mut open_to("1.0.0", 6).0, Old { fader: 5 });
        write(&mut open_to("1.1.0", 10).0, Old { fader: 8 });
        // The way back, at each start.
        for _ in 0..2 {
            let (_, newest) = open_to("1.0.0", 6);
            assert_eq!(newest.unread[0].why, "a fader at 8");
            let unread = vec!["set.1.1.0.json".into()];
            let state = Some(Old { fader: 5 });
            assert_eq!(found(newest), (state, "set.1.0.0.json".into(), unread));
        }
        // What is the same as in the file that was taken is not written again, and another state is
        // the newest from then on.
        let (mut keep, _) = open_to("1.0.0", 6);
        write(&mut keep, Old { fader: 5 });
        assert_eq!(open_to("1.0.0", 6).1.unread.len(), 1);
        write(&mut keep, Old { fader: 4 });
        let (_, newest) = open_to("1.0.0", 6);
        let state = Some(Old { fader: 4 });
        assert_eq!(found(newest), (state, "set.1.0.0.json".into(), vec![]));

        // The own one, of a time when more was allowed, is kept before it is written over.
        let (mut keep, newest) = open_to("1.1.0", 3);
        assert_eq!((&newest.state, &newest.own), (&None, &None));
        assert_eq!(newest.unread.len(), 2);
        write(&mut keep, Old { fader: 3 });
        let old = fs::read_to_string(folder.path().join("set.1.1.0.json.old1")).unwrap();
        assert!(old.contains('8'), "{old}");
    }

    #[test]
    fn a_folder_of_that_name_is_no_state() {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir(folder.path().join("set.1.1.0.json")).unwrap();
        let (_, newest) = open::<Old>(&folder, "1.0.0");
        assert_eq!(found(newest), (None, String::new(), vec![]));
    }

    /// Needs a user who is not root, as CI has.
    #[cfg(unix)]
    #[test]
    fn what_may_be_there_and_cannot_be_read_is_an_error() {
        use std::fs::Permissions;
        use std::os::unix::fs::{PermissionsExt, symlink};
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        write(&mut open::<Old>(&folder, "1.0.0").0, Old { fader: 1 });
        write(&mut open::<Old>(&folder, "1.1.0").0, Old { fader: 2 });
        let fails = |what: &str| {
            let why = Keep::of_version::<Old>(&at("set.json"), "1.0.0", PACE).unwrap_err();
            assert_eq!(why.kind(), ErrorKind::PermissionDenied);
            assert!(why.to_string().contains(what), "{why}");
        };
        let set = |name: &str, mode| fs::set_permissions(at(name), Permissions::from_mode(mode));
        set("set.1.1.0.json", 0).unwrap();
        fails("set.1.1.0.json: ");
        set("set.1.1.0.json", 0o600).unwrap();
        // And one behind a folder that nobody can enter.
        fs::create_dir(at("closed")).unwrap();
        fs::write(at("closed/x"), "").unwrap();
        symlink("closed/x", at("set.1.2.0.json")).unwrap();
        // How new that one is cannot be known, so also when another is newer than the link.
        write(&mut open::<Old>(&folder, "1.1.0").0, Old { fader: 3 });
        set("closed", 0).unwrap();
        fails("set.1.2.0.json: ");
        set("closed", 0o700).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn links() {
        use std::os::unix::fs::symlink;
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        // A disk that is not there is not taken for a first start.
        symlink("disk/real.json", at("set.json")).unwrap();
        let why = Keep::of_version::<Old>(&at("set.json"), "1.0.0", PACE).unwrap_err();
        assert_eq!(why.kind(), ErrorKind::NotFound);
        // When it is, all of them lie there.
        fs::create_dir(at("disk")).unwrap();
        let (_, newest) = open::<Old>(&folder, "1.0.0");
        let unread = vec!["set.json".into()];
        assert_eq!(found(newest), (None, String::new(), unread));
        write(&mut open::<Old>(&folder, "1.0.0").0, Old { fader: 1 });
        assert!(at("disk/real.1.0.0.json").exists());
        assert_eq!(
            open::<Old>(&folder, "1.1.0").1.state,
            Some(Old { fader: 1 })
        );
        // And one of a version that leads nowhere is told.
        fs::remove_file(at("disk/real.1.0.0.json")).unwrap();
        symlink("none", at("disk/real.1.0.0.json")).unwrap();
        for version in ["1.0.0", "1.1.0"] {
            let (mut keep, newest) = open::<Old>(&folder, version);
            assert_eq!(newest.state, None);
            assert_eq!(newest.unread[0].why, "it is a link that leads nowhere");
            assert!(newest.unread[0].file.ends_with("real.1.0.0.json"));
            write(&mut keep, Old { fader: 2 });
            fs::remove_file(at("disk/none")).unwrap_or_default();
            fs::remove_file(at("disk/real.1.1.0.json")).unwrap_or_default();
        }
    }

    #[test]
    fn what_only_this_version_knows_is_kept_when_another_has_written_since() {
        let folder = tempfile::tempdir().unwrap();
        write(
            &mut open::<New>(&folder, "1.1.0").0,
            New { fader: 1, pan: 3 },
        );
        write(&mut open::<Old>(&folder, "1.0.0").0, Old { fader: 2 });
        let own = folder.path().join("set.1.1.0.json");
        let (mut keep, newest) = open::<New>(&folder, "1.1.0");
        assert_eq!(newest.own, Some(own.clone()));
        let text = fs::read(&own).unwrap();
        write(&mut keep, New { fader: 5, pan: 0 });
        write(&mut keep, New { fader: 6, pan: 0 });
        let kept = folder.path().join("set.1.1.0.json.old1");
        assert_eq!(fs::read(kept).unwrap(), text);
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 3);
        let (_, newest) = open::<New>(&folder, "1.1.0");
        assert_eq!((newest.own, newest.from), (None, Some(own)));
    }

    #[test]
    fn a_write_that_fails_leaves_the_damaged_one_to_be_told_again() {
        let folder = tempfile::tempdir().unwrap();
        let own = folder.path().join("set.1.0.0.json");
        fs::write(&own, "by hand").unwrap();
        let (mut keep, _) = open::<Old>(&folder, "1.0.0");
        // In the way of the file that is written first.
        fs::create_dir(folder.path().join("set.1.0.0.json.new")).unwrap();
        let state = Old { fader: 1 };
        for _ in 0..3 {
            keep.write(&state, Instant::now()).unwrap_err();
            let newest;
            (keep, newest) = open::<Old>(&folder, "1.0.0");
            assert_eq!((newest.unread.len(), newest.own), (1, None));
        }
        assert!(folder.path().join("set.1.0.0.json.old1").exists());
        assert!(!folder.path().join("set.1.0.0.json.old2").exists());
        // Another one is kept beside it.
        fs::write(&own, "by another hand").unwrap();
        keep.write(&state, Instant::now()).unwrap_err();
        assert!(folder.path().join("set.1.0.0.json.old2").exists());
    }

    #[test]
    fn who_deletes_the_damaged_one_meanwhile_stops_no_write() {
        let folder = tempfile::tempdir().unwrap();
        let own = folder.path().join("set.1.0.0.json");
        fs::write(&own, "by hand").unwrap();
        let (mut keep, _) = open::<Old>(&folder, "1.0.0");
        fs::remove_file(&own).unwrap();
        write(&mut keep, Old { fader: 1 });
        let (_, newest) = open::<Old>(&folder, "1.0.0");
        assert_eq!(newest.state, Some(Old { fader: 1 }));
        assert_eq!(names(&folder), ["set.1.0.0.json"]);
    }

    #[cfg(unix)]
    #[test]
    fn what_cannot_be_kept_is_not_written_over() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let own = folder.path().join("set.1.0.0.json");
        fs::write(&own, "by hand").unwrap();
        let (mut keep, _) = open::<Old>(&folder, "1.0.0");
        fs::set_permissions(&own, fs::Permissions::from_mode(0o000)).unwrap();
        let why = keep.write(&Old { fader: 1 }, Instant::now()).unwrap_err();
        assert_eq!(why.kind(), ErrorKind::PermissionDenied);
    }

    #[test]
    fn on_windows_capitals_make_no_other_name() {
        assert_eq!(alike("Set.JSON", true), "set.json");
        assert_eq!(alike("Set.JSON", false), "Set.JSON");
        #[cfg(windows)]
        {
            let folder = tempfile::tempdir().unwrap();
            fs::write(folder.path().join("SET.json"), r#"{"fader":1}"#).unwrap();
            let state = open::<Old>(&folder, "1.0.0").1.state;
            assert_eq!(state, Some(Old { fader: 1 }));
        }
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
