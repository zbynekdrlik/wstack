//! A file that is replaced in one step.

#[cfg(unix)]
use std::fs::File;
use std::fs::OpenOptions;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::{Error, ErrorKind, Result, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Who can read a file, beside its user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum For {
    /// Whoever could read the one before; a new one as the system has it for new files.
    Everybody,
    /// Nobody, not even while it is being written: it has a secret. On Windows the folder says who
    /// can.
    Owner,
}

/// How often it is tried to take the place of a file that another program holds, and the pause
/// between: half a second in all.
const TRIES: u32 = 25;
const PAUSE: Duration = Duration::from_millis(20);

/// Writes a file whole or not at all: whoever reads it sees the old one or the new one, never a half
/// of it, also after a crash or a loss of power in the middle. When this returns, it is the new one;
/// on Windows a loss of power within the next seconds can still bring the old one back.
///
/// Only one at a time may do it for a file. It writes `<file>.new` beside it, and what is there of
/// that name is thrown away. Where the file is a link, what it leads to is replaced. The link itself
/// is when it is for [`For::Owner`], or when neither root nor the user of this program made it: root
/// would else write where somebody else leads it.
///
/// # Errors
///
/// The old one is there as it was, and nothing else. Only when the folder cannot be written down on
/// Linux it is the new one already, and a loss of power could bring the old one back.
pub fn replace(file: &Path, content: &[u8], to: For) -> Result<()> {
    replace_after(file, content, to, None)
}

/// As [`replace`], and the file was written later than `after`, whatever the clock says.
pub(crate) fn replace_after(
    file: &Path,
    content: &[u8],
    to: For,
    after: Option<SystemTime>,
) -> Result<()> {
    let file = &match to {
        For::Everybody => behind_links(file),
        // A secret goes nowhere else.
        For::Owner => file.into(),
    };
    let new = &crate::beside(file, ".new");
    let replaced = write(new, file, content, to, after).and_then(|()| take_the_place(new, file));
    if replaced.is_err() {
        // It may not be there, and the reason to tell is the first one.
        let _ = std::fs::remove_file(new);
    }
    replaced
}

/// Somebody may have put the file on another disk.
pub(crate) fn behind_links(file: &Path) -> PathBuf {
    behind_links_for(file, own_user())
}

/// Goes by the links of this user and of root.
fn behind_links_for(file: &Path, user: u32) -> PathBuf {
    let mut file = file.to_path_buf();
    // Links can go in a circle.
    for _ in 0..16 {
        let may_lead = whose(&file).is_some_and(|whose| whose == user || whose == 0);
        let Some(to) = std::fs::read_link(&file).ok().filter(|_| may_lead) else {
            break;
        };
        file = file.parent().unwrap_or(Path::new("")).join(to);
    }
    file
}

/// On Windows only an administrator makes links, so all are as if of root.
fn own_user() -> u32 {
    #[cfg(unix)]
    return rustix::process::geteuid().as_raw();
    #[cfg(not(unix))]
    0
}

fn whose(link: &Path) -> Option<u32> {
    let link = std::fs::symlink_metadata(link).ok()?;
    #[cfg(unix)]
    return Some(std::os::unix::fs::MetadataExt::uid(&link));
    #[cfg(not(unix))]
    Some(link).map(|_| 0)
}

fn write(new: &Path, old: &Path, content: &[u8], to: For, after: Option<SystemTime>) -> Result<()> {
    // The rights are given only to a file that is made here, so one that was left behind goes.
    if let Err(error) = std::fs::remove_file(new)
        && error.kind() != ErrorKind::NotFound
    {
        return Err(error);
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if to == For::Owner {
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    }
    let mut open = options.open(new)?;
    // Before there is something in it to be read.
    #[cfg(unix)]
    give(&open, old, to)?;
    #[cfg(not(unix))]
    let _ = (old, to);
    open.write_all(content)?;
    if let Some(after) = after
        && let Some(time) = later(open.metadata()?.modified()?, after)
    {
        open.set_modified(time)?;
    }
    open.sync_all()
}

/// The time to give a file that was written at `written`, when it has to be later than `after`. Some
/// disks count only every other second.
fn later(written: SystemTime, after: SystemTime) -> Option<SystemTime> {
    (written <= after).then(|| after + Duration::from_secs(2))
}

/// Root may write for somebody else, as with a command line of a server: then the file belongs to
/// whom the one before belongs to, or its folder. It goes by what is open and not by a name, behind
/// which somebody could put another file meanwhile.
#[cfg(unix)]
fn give(open: &File, old: &Path, to: For) -> Result<()> {
    use std::os::unix::fs::{MetadataExt, fchown};
    let before = std::fs::metadata(old).ok().filter(|_| to == For::Everybody);
    let whose = match &before {
        Some(before) => before.clone(),
        None => std::fs::metadata(folder_of(old))?,
    };
    // Only root can do it, and for everybody else the file is their own.
    let _ = fchown(open, Some(whose.uid()), Some(whose.gid()));
    before.map_or(Ok(()), |before| open.set_permissions(before.permissions()))
}

pub(crate) fn folder_of(file: &Path) -> &Path {
    let folder = file
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty());
    folder.unwrap_or(Path::new("."))
}

/// Puts a file in the place of another one, and that is so after a loss of power, too.
pub(crate) fn take_the_place(new: &Path, file: &Path) -> Result<()> {
    patiently(|| std::fs::rename(new, file), HELD, std::thread::sleep)?;
    lasts(file)
}

/// The name is in the folder, which is kept by itself.
fn lasts(file: &Path) -> Result<()> {
    #[cfg(unix)]
    return written_down(File::open(folder_of(file)).and_then(|folder| folder.sync_all()));
    #[cfg(not(unix))]
    {
        let _ = file;
        Ok(())
    }
}

/// Makes a file that is not there, whole or not at all, and its folder with it. Of several programs
/// that do it at once one has made it, and the others hear [`ErrorKind::AlreadyExists`]: then it is
/// there, and whole. When this returns either of the two, a loss of power does not take it any more;
/// on Windows one within the next seconds can. A link counts as a file, wherever it leads.
///
/// On a disk that has no links, such as a memory stick, of those at the very same moment the last one
/// counts: whoever needs to know what is in the file reads it.
///
/// # Errors
///
/// There is a file, and it stays as it is, or it cannot be written. Only when the folder cannot be
/// written down on Linux the new one is there already, and a loss of power could take it.
pub fn create(file: &Path, content: &[u8], to: For) -> Result<()> {
    create_by(
        file,
        content,
        to,
        |new, file| std::fs::hard_link(new, file),
        lasts,
    )
}

fn create_by(
    file: &Path,
    content: &[u8],
    to: For,
    link: impl Fn(&Path, &Path) -> Result<()>,
    mut lasts: impl FnMut(&Path) -> Result<()>,
) -> Result<()> {
    if let Some(folder) = file.parent() {
        let is_new = |folder: &&Path| !folder.as_os_str().is_empty() && !folder.exists();
        let new: Vec<_> = folder.ancestors().take_while(is_new).collect();
        std::fs::create_dir_all(folder).map_err(|error| match error.kind() {
            // Said of the file it would mean that all is well.
            ErrorKind::AlreadyExists => {
                let why = format!("{} is no folder", folder.display());
                Error::new(ErrorKind::NotADirectory, why)
            }
            _ => error,
        })?;
        new.into_iter().rev().try_for_each(&mut lasts)?;
    }
    // Another one may be at it just now, also on another computer, where a number of a process says
    // nothing.
    let chance = RandomState::new().build_hasher().finish();
    let new = &crate::beside(file, &format!(".{chance:016x}"));
    let is_there = |error: &Error| error.kind() == ErrorKind::AlreadyExists;
    let made = write(new, file, content, to, None).and_then(|()| match link(new, file) {
        // It is there, or the disk has no links. What gives it the name then would replace one.
        Err(_) => match std::fs::symlink_metadata(file) {
            Ok(_) => Err(ErrorKind::AlreadyExists.into()),
            Err(_) => std::fs::rename(new, file),
        },
        linked => linked,
    });
    // It may not be there, and the reason to tell is another one.
    let _ = std::fs::remove_file(new);
    // Whoever has made it may not have come so far yet.
    if made.as_ref().err().is_none_or(is_there) {
        lasts(file)?;
    }
    made
}

/// Another program may hold it for a moment.
pub(crate) fn read(file: &Path) -> Result<Vec<u8>> {
    patiently(|| std::fs::read(file), HELD, std::thread::sleep)
}

/// Has what is in a file also under another name, before something takes its place. The file itself
/// stays: so there is no moment without one.
pub(crate) fn keep_as(file: &Path, other: &Path) -> Result<()> {
    if let Err(error) = std::fs::remove_file(other)
        && error.kind() != ErrorKind::NotFound
    {
        return Err(error);
    }
    keep_by(file, other, |file, other| std::fs::hard_link(file, other))
}

/// Not every disk has links.
fn keep_by(file: &Path, other: &Path, link: impl Fn(&Path, &Path) -> Result<()>) -> Result<()> {
    link(file, other).or_else(|_| {
        std::fs::copy(file, other).map(|_| ()).inspect_err(|_| {
            // A part of it, when the disk is full.
            let _ = std::fs::remove_file(other);
        })
    })
}

/// Not every folder can do it, such as one of another computer, and one that may only be written in
/// cannot be opened; that is no fault of the file.
#[cfg(unix)]
fn written_down(folder: Result<()>) -> Result<()> {
    folder.or_else(|error| match error.kind() {
        ErrorKind::InvalidInput | ErrorKind::PermissionDenied | ErrorKind::Unsupported => Ok(()),
        _ => Err(error),
    })
}

/// Access denied, which Windows says also to who has no right to it (that is then told half a second
/// later), a sharing violation and a lock violation. Elsewhere a file that is open can be replaced.
const HELD: &[i32] = if cfg!(windows) { &[5, 32, 33] } else { &[] };

/// On Windows another program, such as one that looks for viruses, can hold a file for a moment.
fn patiently<T>(
    mut this: impl FnMut() -> Result<T>,
    held: &[i32],
    pause: impl Fn(Duration),
) -> Result<T> {
    let is_held = |error: &Error| {
        error
            .raw_os_error()
            .is_some_and(|code| held.contains(&code))
    };
    for _ in 1..TRIES {
        match this() {
            Err(error) if is_held(&error) => pause(PAUSE),
            done => return done,
        }
    }
    this()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_the_old_one_or_the_new_one_and_nothing_is_left_behind() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("state");
        // Left behind by a program that was killed.
        std::fs::write(folder.path().join("state.new"), "left").unwrap();
        for (content, to) in [
            (&b"one"[..], For::Everybody),
            (&[0xff, 0], For::Owner),
            (b"", For::Owner),
        ] {
            replace(&file, content, to).unwrap();
            assert_eq!(std::fs::read(&file).unwrap(), content);
        }
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
        std::fs::create_dir_all(folder.path().join("state.new/inside")).unwrap();
        assert!(replace(&file, b"three", For::Everybody).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"");
        // Something that no file can take the place of.
        let taken = folder.path().join("taken");
        std::fs::create_dir_all(taken.join("inside")).unwrap();
        assert!(replace(&taken, b"x", For::Everybody).is_err());
        assert!(!folder.path().join("taken.new").exists());
    }

    #[test]
    fn what_is_in_a_file_is_kept_under_another_name() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        std::fs::write(at("file"), "1").unwrap();
        keep_as(&at("file"), &at("other")).unwrap();
        replace(&at("file"), b"2", For::Everybody).unwrap();
        assert_eq!(std::fs::read(at("other")).unwrap(), b"1");
        keep_as(&at("file"), &at("other")).unwrap();
        assert_eq!(std::fs::read(at("other")).unwrap(), b"2");
        let none = |_: &Path, _: &Path| Err(ErrorKind::Unsupported.into());
        keep_by(&at("file"), &at("copy"), none).unwrap();
        assert_eq!(std::fs::read(at("copy")).unwrap(), b"2");
        std::fs::create_dir(at("folder")).unwrap();
        keep_as(&at("file"), &at("folder")).unwrap_err();
    }

    #[test]
    fn a_time_is_later_than_another() {
        let at = |s| SystemTime::UNIX_EPOCH + Duration::from_secs(s);
        assert_eq!(later(at(9), at(8)), None);
        assert_eq!(later(at(8), at(8)), Some(at(10)));
        assert_eq!(later(at(3), at(8)), Some(at(10)));
    }

    #[test]
    fn a_file_is_made_once_with_its_folder() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a/b/key");
        create(&file, b"first", For::Owner).unwrap();
        let why = create(&file, b"second", For::Owner).unwrap_err();
        assert_eq!(why.kind(), ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&file).unwrap(), b"first");
        assert_eq!(file.parent().unwrap().read_dir().unwrap().count(), 1);
    }

    #[test]
    fn a_disk_without_links_keeps_a_file_too() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("key");
        let none = |_: &Path, _: &Path| Err(ErrorKind::PermissionDenied.into());
        create_by(&file, b"1", For::Owner, none, lasts).unwrap();
        let why = create_by(&file, b"2", For::Owner, none, lasts).unwrap_err();
        assert_eq!(why.kind(), ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&file).unwrap(), b"1");
        assert_eq!(folder.path().read_dir().unwrap().count(), 1);
    }

    #[test]
    fn what_stands_in_the_place_of_the_folder_is_said() {
        let folder = tempfile::tempdir().unwrap();
        let at = folder.path().join("data");
        std::fs::write(&at, "").unwrap();
        let why = create(&at.join("key"), b"1", For::Owner).unwrap_err();
        assert_eq!(why.kind(), ErrorKind::NotADirectory);
        assert!(why.to_string().contains("data is no folder"), "{why}");
    }

    #[test]
    fn a_file_that_is_made_lasts_and_each_new_folder_too() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        let made = |name: &str| {
            let mut last = Vec::new();
            let link = |new: &Path, file: &Path| std::fs::hard_link(new, file);
            let made = create_by(&at(name), b"1", For::Owner, link, |path| {
                assert!(path.exists(), "its name is not there yet");
                last.push(path.to_path_buf());
                Ok(())
            });
            (made.is_ok(), last)
        };
        assert_eq!(made("key"), (true, vec![at("key")]));
        assert_eq!(made("key"), (false, vec![at("key")]), "of somebody else");
        let all = vec![at("a"), at("a/b"), at("a/b/key")];
        assert_eq!(made("a/b/key"), (true, all));
        let fails = |_: &Path| Err(ErrorKind::StorageFull.into());
        let link = |new: &Path, file: &Path| std::fs::hard_link(new, file);
        let why = create_by(&at("other"), b"1", For::Owner, link, fails).unwrap_err();
        assert_eq!(why.kind(), ErrorKind::StorageFull);
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_is_not_there_does_not_last() {
        let folder = tempfile::tempdir().unwrap();
        lasts(&folder.path().join("key")).unwrap();
        lasts(&folder.path().join("none/key")).unwrap_err();
    }

    #[cfg(unix)]
    #[test]
    fn who_can_read_it() {
        use std::fs::Permissions;
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("state");
        let rights = || std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        replace(&file, b"1", For::Owner).unwrap();
        assert_eq!(rights(), 0o600);
        std::fs::set_permissions(&file, Permissions::from_mode(0o664)).unwrap();
        replace(&file, b"2", For::Everybody).unwrap();
        assert_eq!(rights(), 0o664, "as it was");
        replace(&file, b"3", For::Owner).unwrap();
        assert_eq!(rights(), 0o600);
        let new = folder.path().join("new");
        replace(&new, b"4", For::Everybody).unwrap();
        std::fs::write(&file, "").unwrap();
        let usual = folder.path().join("usual");
        std::fs::write(&usual, "").unwrap();
        let mode = |file: &Path| std::fs::metadata(file).unwrap().permissions().mode();
        assert_eq!(mode(&new), mode(&usual), "as the system has it");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_stays_one_except_for_a_secret() {
        use std::os::unix::fs::symlink;
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        let read = |name: &str| std::fs::read(at(name)).unwrap();
        std::fs::create_dir(at("disk")).unwrap();
        // To another link, and from there to what is not there yet.
        symlink("disk/link", at("state")).unwrap();
        symlink("real", at("disk/link")).unwrap();
        for content in [&b"1"[..], b"2"] {
            replace(&at("state"), content, For::Everybody).unwrap();
            assert_eq!(read("disk/real"), content);
        }
        assert!(at("state").is_symlink() && at("disk/link").is_symlink());
        replace(&at("state"), b"secret", For::Owner).unwrap();
        assert!(!at("state").is_symlink());
        assert_eq!(read("state"), b"secret");
        assert_eq!(read("disk/real"), b"2");
        symlink("circle", at("circle")).unwrap();
        replace(&at("circle"), b"3", For::Everybody).unwrap();
        assert_eq!(read("circle"), b"3");
    }

    /// Needs a user who is not root, as CI has.
    #[cfg(unix)]
    #[test]
    fn a_link_of_somebody_else_leads_nowhere() {
        let folder = tempfile::tempdir().unwrap();
        let link = folder.path().join("link");
        std::os::unix::fs::symlink("there", &link).unwrap();
        assert_eq!(behind_links_for(&link, own_user() + 1), link);
        assert_eq!(behind_links(&link), folder.path().join("there"));
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_cannot_be_written_down_is_no_fault() {
        written_down(Ok(())).unwrap();
        for kind in [
            ErrorKind::InvalidInput,
            ErrorKind::PermissionDenied,
            ErrorKind::Unsupported,
        ] {
            written_down(Err(kind.into())).unwrap();
        }
        written_down(Err(ErrorKind::StorageFull.into())).unwrap_err();
    }

    #[test]
    fn a_file_without_a_folder_is_where_the_program_is() {
        let file = Path::new("wstack-keep-test.json");
        let replaced = replace(file, b"here", For::Everybody);
        let read = std::fs::read(file);
        let _ = std::fs::remove_file(file);
        replaced.unwrap();
        assert_eq!(read.unwrap(), b"here");
    }

    #[test]
    fn only_a_file_that_is_held_is_waited_for_and_not_for_ever() {
        use std::cell::Cell;
        let run = |frees_at: u32, code: i32| {
            let (tries, pauses) = (Cell::new(0), Cell::new(0));
            let this = || {
                tries.set(tries.get() + 1);
                if tries.get() < frees_at {
                    Err(Error::from_raw_os_error(code))
                } else {
                    Ok(())
                }
            };
            let done = patiently(this, &[5, 32], |_| pauses.set(pauses.get() + 1));
            (done.is_ok(), tries.get(), pauses.get())
        };
        assert_eq!(run(1, 5), (true, 1, 0));
        assert_eq!(run(4, 32), (true, 4, 3));
        assert_eq!(run(4, 2), (false, 1, 0), "wrong for good");
        assert_eq!(run(99, 5), (false, TRIES, TRIES - 1));
    }

    /// As a program that looks for viruses holds it.
    #[cfg(windows)]
    #[test]
    fn a_file_that_another_program_holds_is_waited_for() {
        use std::os::windows::fs::OpenOptionsExt;
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("state");
        std::fs::write(&file, "old").unwrap();
        let hold = || {
            OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&file)
                .unwrap()
        };
        let held = hold();
        let freed = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            drop(held);
        });
        replace(&file, b"new", For::Everybody).unwrap();
        freed.join().unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"new");
        let held = hold();
        replace(&file, b"never", For::Everybody).unwrap_err();
        drop(held);
        assert_eq!(std::fs::read(&file).unwrap(), b"new");
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
    }
}
