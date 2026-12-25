//! Secrets in files, those of the application too. Windows seals them for the user of the service
//! (DPAPI): others can perhaps read the file, but nobody else can open it. Other systems have no
//! such seal, there only the rights of the file keep others away.

use crate::serve::file::replace_private;
use std::io::{ErrorKind, Result};
use std::path::Path;

#[cfg(windows)]
#[path = "sealed/dpapi.rs"]
mod seal;
#[cfg(not(windows))]
mod seal {
    use std::io::Result;

    pub fn close(secret: &[u8]) -> Result<Vec<u8>> {
        Ok(secret.into())
    }

    pub fn open(sealed: Vec<u8>) -> Result<Vec<u8>> {
        Ok(sealed)
    }
}

/// `None` when there is no such file. One that cannot be opened is an error: it was sealed by
/// another user or on another computer.
pub fn read(file: &Path) -> Result<Option<Vec<u8>>> {
    match std::fs::read(file) {
        Ok(sealed) => seal::open(sealed).map(Some),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Makes the folder of `file` too when it is not there.
pub fn write(file: &Path, secret: &[u8]) -> Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    replace_private(file, &seal::close(secret)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::serve::testing::Folder;

    #[test]
    fn a_secret_comes_back_and_no_other_user_can_read_it() {
        let folder = Folder::new("sealed");
        let file = folder.0.join("new").join("secret");
        assert_eq!(read(&file).unwrap(), None);
        for secret in [&b"first"[..], b"second"] {
            write(&file, secret).unwrap();
            assert_eq!(read(&file).unwrap().as_deref(), Some(secret));
        }
        #[cfg(windows)]
        {
            let stored = std::fs::read(&file).unwrap();
            assert!(!stored.windows(6).any(|part| part == b"second"));
            std::fs::write(&file, b"second").unwrap();
            assert!(read(&file).is_err(), "nobody sealed this");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let rights = std::fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(rights & 0o777, 0o600);
        }
        assert!(read(&folder.0).is_err(), "a folder is no file");
    }
}
