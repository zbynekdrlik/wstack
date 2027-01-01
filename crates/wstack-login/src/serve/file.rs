//! The folder and the files of whoever logs in.

use std::fs::File;
use std::io::{ErrorKind, Result};
use std::path::Path;

use serde::de::DeserializeOwned;
use serde_json::error::Category;

fn folder_of(file: &Path) -> &Path {
    file.parent().unwrap_or(Path::new("."))
}

/// Makes `folder` when it is not there, and lets one program at a time change what is in it, until
/// what this gives is dropped.
pub fn alone(folder: &Path) -> Result<File> {
    let above = folder_of(folder);
    std::fs::create_dir_all(above)?;
    match std::fs::create_dir(folder) {
        Ok(()) => give_folder(folder, above)?,
        Err(_) if folder.is_dir() => {}
        Err(error) => return Err(error),
    }
    // Windows has no lock for a folder.
    #[cfg(unix)]
    let file = File::open(folder)?;
    #[cfg(not(unix))]
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(folder.join("lock"))?;
    file.lock()?;
    Ok(file)
}

/// A command line that is run as root makes a folder that the server could not read. So a new one
/// belongs to whom the one above it belongs to.
///
/// It goes by what is open and not by a name, behind which the user of the server could put a folder
/// of root meanwhile.
#[cfg(unix)]
fn give_folder(new: &Path, like: &Path) -> Result<()> {
    use std::os::unix::fs::{MetadataExt, fchown};
    let open = File::open(new)?;
    let (is, named) = (open.metadata()?, std::fs::symlink_metadata(new)?);
    // A link in its place would be another one.
    if (is.dev(), is.ino()) != (named.dev(), named.ino()) {
        return Err(wrong(new, "it was replaced"));
    }
    let to = std::fs::metadata(like)?;
    // Only root can do it, and for everybody else the folder is their own.
    let _ = fchown(&open, Some(to.uid()), Some(to.gid()));
    Ok(())
}

#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn give_folder(_: &Path, _: &Path) -> Result<()> {
    Ok(())
}

/// What is in the file, or nothing when it is not there. What it cannot be is an error that names
/// the file.
pub fn read<T: DeserializeOwned + Default>(file: &Path) -> Result<T> {
    match std::fs::read(file) {
        Ok(text) => serde_json::from_slice(&text).map_err(|error| wrong(file, &place(&error))),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(error),
    }
}

/// The error itself has the wrong value in it, which can be a PIN that somebody wrote there.
fn place(error: &serde_json::Error) -> String {
    let what = match error.classify() {
        Category::Data => "what is there does not belong there",
        Category::Eof => "it ends too early",
        Category::Io | Category::Syntax => "it is no JSON",
    };
    let (line, column) = (error.line(), error.column());
    format!("{what}, line {line} column {column}")
}

pub fn wrong(file: &Path, why: &str) -> std::io::Error {
    std::io::Error::new(ErrorKind::InvalidData, format!("{}: {why}", file.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_made_when_it_is_not_there_and_a_link_is_not_given_away() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("above/new");
        for _ in 0..2 {
            alone(&folder).unwrap();
            assert!(folder.is_dir());
        }
        #[cfg(unix)]
        {
            let link = root.path().join("link");
            std::os::unix::fs::symlink(&folder, &link).unwrap();
            assert!(give_folder(&link, root.path()).is_err());
            give_folder(&folder, root.path()).unwrap();
        }
        std::fs::write(root.path().join("file"), "").unwrap();
        assert!(alone(&root.path().join("file")).is_err());
        assert!(alone(&root.path().join("file/new")).is_err());
    }

    #[test]
    fn what_is_wrong_in_a_file_is_told_without_what_is_in_it() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("pins.json");
        for (text, why) in [
            (
                "{\"everybody\": 2468}",
                "what is there does not belong there, line 1 column 18",
            ),
            ("{\"everybody\"\n2468}", "it is no JSON, line 2 column 1"),
            (
                "{\"everybody\": \"2468",
                "it ends too early, line 1 column 19",
            ),
        ] {
            std::fs::write(&file, text).unwrap();
            let error = read::<std::collections::BTreeMap<String, String>>(&file).unwrap_err();
            assert_eq!(error.to_string(), format!("{}: {why}", file.display()));
        }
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
