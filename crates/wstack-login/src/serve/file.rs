//! A private file, replaced in one step.

use std::fs::File;
use std::io::{ErrorKind, Result, Write};
use std::path::Path;

use serde::de::DeserializeOwned;

/// Whoever reads it sees the old one or the new one, never a half of it, and after the computer was
/// switched off it is still the new one. No other user can read it; on Windows the folder says who
/// can.
pub fn replace(file: &Path, content: &[u8]) -> Result<()> {
    let folder = file.parent().unwrap_or(Path::new("."));
    let mut new = tempfile::NamedTempFile::new_in(folder)?;
    new.write_all(content)?;
    give(new.path(), folder)?;
    new.as_file().sync_all()?;
    new.persist(file)?;
    // The new name is in the folder, which is kept by itself.
    #[cfg(unix)]
    File::open(folder)?.sync_all()?;
    Ok(())
}

/// Lets one program at a time change what is in `folder`, until what this gives is dropped.
pub fn alone(folder: &Path) -> Result<File> {
    let name = folder.join("lock");
    let mut options = File::options();
    let file = options
        .create(true)
        .truncate(false)
        .write(true)
        .open(&name)?;
    give(&name, folder)?;
    file.lock()?;
    Ok(file)
}

/// A command line that is run as root makes files that the server could not read. So they belong to
/// whom the folder belongs to.
#[cfg(unix)]
fn give(file: &Path, folder: &Path) -> Result<()> {
    use std::os::unix::fs::{MetadataExt, chown};
    let to = std::fs::metadata(folder)?;
    // Only root can do it, and for everybody else the file is their own.
    let _ = chown(file, Some(to.uid()), Some(to.gid()));
    Ok(())
}

#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn give(_: &Path, _: &Path) -> Result<()> {
    Ok(())
}

/// What is in the file, or nothing when it is not there. What it cannot be is an error that names
/// the file.
pub fn read<T: DeserializeOwned + Default>(file: &Path) -> Result<T> {
    match std::fs::read(file) {
        Ok(text) => serde_json::from_slice(&text).map_err(|error| wrong(file, &error.to_string())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(error),
    }
}

pub fn wrong(file: &Path, why: &str) -> std::io::Error {
    std::io::Error::new(ErrorKind::InvalidData, format!("{}: {why}", file.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_only_for_its_user_and_nothing_is_left_behind() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("private");
        for content in [&b"one"[..], b"2"] {
            replace(&file, content).unwrap();
            assert_eq!(std::fs::read(&file).unwrap(), content);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let rights = std::fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(rights & 0o777, 0o600);
        }
        // Something that no file can take the place of.
        let taken = folder.path().join("taken");
        std::fs::create_dir_all(taken.join("inside")).unwrap();
        assert!(replace(&taken, b"x").is_err());
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 2);
    }

    #[test]
    fn a_file_that_is_not_there_is_empty_and_a_wrong_one_is_named() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("numbers.json");
        assert!(read::<Vec<u8>>(&file).unwrap().is_empty());
        std::fs::write(&file, "[1,2]").unwrap();
        assert_eq!(read::<Vec<u8>>(&file).unwrap(), [1, 2]);
        std::fs::write(&file, "[1,").unwrap();
        let error = read::<Vec<u8>>(&file).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidData);
        assert!(error.to_string().contains("numbers.json"), "{error}");
        assert!(read::<Vec<u8>>(folder.path()).is_err());
    }
}
