//! A private file, replaced in one step.

use std::fs::OpenOptions;
use std::io::{ErrorKind, Result, Write};
use std::path::Path;

/// Whoever reads it sees the old one or the new one, never a half of it, not even after the
/// computer was switched off. No other user can read it, not even while it is being written; on
/// Windows the folder says who can.
pub fn replace_private(file: &Path, content: &[u8]) -> Result<()> {
    let mut new = file.as_os_str().to_owned();
    new.push(".new");
    let new = Path::new(&new);
    let replaced = write(new, content).and_then(|()| std::fs::rename(new, file));
    // Without it the old one could be back after the power went off. Not every folder can do it.
    #[cfg(unix)]
    let _ = file
        .parent()
        .map(|folder| std::fs::File::open(folder)?.sync_all());
    if replaced.is_err() {
        // It may not be there, and the reason to tell is the first one.
        let _ = std::fs::remove_file(new);
    }
    replaced
}

fn write(file: &Path, content: &[u8]) -> Result<()> {
    // The rights are given only to a file that is made here, so one that was left behind goes.
    if let Err(e) = std::fs::remove_file(file)
        && e.kind() != ErrorKind::NotFound
    {
        return Err(e);
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(file)?;
    file.write_all(content)?;
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::serve::testing::Folder;

    #[test]
    fn it_is_only_for_its_user_from_the_beginning_and_nothing_is_left_behind() {
        let root = Folder::new("file");
        let file = root.0.join("private");
        // Left behind by a program that was killed, and everybody can read it.
        std::fs::write(root.0.join("private.new"), "left").unwrap();
        for content in [&b"one"[..], &[0xff, 0]] {
            replace_private(&file, content).unwrap();
            assert_eq!(std::fs::read(&file).unwrap(), content);
        }
        assert_eq!(std::fs::read_dir(&root.0).unwrap().count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let rights = std::fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(rights & 0o777, 0o600);
        }
        std::fs::create_dir_all(root.0.join("private.new/inside")).unwrap();
        assert!(replace_private(&file, b"three").is_err());
        assert_eq!(std::fs::read(&file).unwrap(), [0xff, 0]);
    }

    #[test]
    fn a_failed_attempt_leaves_nothing_behind() {
        let root = Folder::new("file-failed");
        // Something that no file can take the place of.
        let taken = root.0.join("taken");
        std::fs::create_dir_all(taken.join("inside")).unwrap();
        assert!(replace_private(&taken, b"x").is_err());
        assert_eq!(std::fs::read_dir(&root.0).unwrap().count(), 1);
    }
}
