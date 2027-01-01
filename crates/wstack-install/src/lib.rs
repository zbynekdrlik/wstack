//! Installs an application on Windows: a folder for each version, tasks in the session of the desktop
//! user that bring its programs back, a firewall rule, rights, the way back to the version before when
//! the new one does not work, and the update from a release.
//!
//! The work is done by scripts of Windows PowerShell 5.1, which every Windows has. This crate carries
//! them, so that an application pins them as it pins every other part, and writes them into its bundle.
//! Beside them the application lays its own `app.ps1`, which describes it: see the README of wstack.
//!
//! The application has this crate as a dev-dependency and an example that its CI runs:
//!
//! ```no_run
//! let bundle = std::env::args_os().nth(1).expect("the folder of the bundle");
//! wstack_install::write(bundle.as_ref(), env!("CARGO_PKG_VERSION")).expect("the installer is written");
//! ```

use std::path::Path;
use std::{fs, io};

/// The scripts, by their names in the bundle.
pub const SCRIPTS: [(&str, &str); 4] = [
    (
        "Wstack.Install.psm1",
        include_str!("../scripts/Wstack.Install.psm1"),
    ),
    ("install.ps1", include_str!("../scripts/install.ps1")),
    ("uninstall.ps1", include_str!("../scripts/uninstall.ps1")),
    ("update.ps1", include_str!("../scripts/update.ps1")),
];

/// Writes the scripts into the folder of a bundle, and `version.txt`, from which they know which
/// version of the application it is. `version` has to be the one that the application says at
/// `/api/status`, such as `1.2.3`.
///
/// # Errors
///
/// A file cannot be written, or `version` is none.
pub fn write(bundle: &Path, version: &str) -> io::Result<()> {
    let numbers: Vec<_> = version.split('.').collect();
    let is_number = |part: &&str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    if numbers.len() != 3 || !numbers.iter().all(is_number) {
        let text = format!("'{version}' is not a version such as 1.2.3");
        return Err(io::Error::new(io::ErrorKind::InvalidInput, text));
    }
    fs::create_dir_all(bundle)?;
    for (name, text) in SCRIPTS {
        fs::write(bundle.join(name), text)?;
    }
    fs::write(bundle.join("version.txt"), version)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bundle_gets_every_script_and_its_version() {
        let folder = tempfile::tempdir().unwrap();
        let bundle = folder.path().join("new/bundle");
        write(&bundle, "1.20.3").unwrap();
        for (name, text) in SCRIPTS {
            assert_eq!(fs::read_to_string(bundle.join(name)).unwrap(), text);
        }
        assert_eq!(
            fs::read_to_string(bundle.join("version.txt")).unwrap(),
            "1.20.3"
        );
        assert_eq!(fs::read_dir(&bundle).unwrap().count(), 5);
    }

    #[test]
    fn what_is_no_version_is_refused_before_anything_is_written() {
        let folder = tempfile::tempdir().unwrap();
        for wrong in ["", "1.2", "1.2.3.4", "v1.2.3", "1.2.3-rc1", "1..3"] {
            assert!(write(folder.path(), wrong).is_err(), "{wrong}");
        }
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
    }

    /// Windows PowerShell 5.1 reads a file without a mark as one of the old code page.
    #[test]
    fn the_scripts_are_plain_ascii() {
        for (name, text) in SCRIPTS {
            assert!(text.is_ascii(), "{name}");
        }
    }
}
