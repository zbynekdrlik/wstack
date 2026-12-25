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
