//! Whether Windows shows the icon beside the clock or hides it behind the arrow.
//!
//! Windows 11 keeps that for each program file, and hides one that it does not know. Each version
//! of an application is a file of its own, `…\<version>\<name>.exe`, so after every update the icon
//! would be gone. What the user chose for the version before counts for the new one too.

/// An icon that Windows knows of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    /// The name of its settings.
    pub key: String,
    /// Its program file.
    pub program: String,
    /// Whether it is shown (1) or hidden (0); nothing while nobody chose.
    pub shown: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    /// Windows does not know this icon yet: it writes it down some time after it came.
    Wait,
    /// It stays as it is.
    Leave,
    /// The one with this key is to be shown.
    Show(String),
}

/// What to do with the icon of the program `own`: a choice that is there stays, and otherwise the
/// one for the newest version before counts. Whoever never chose has it shown.
pub fn choice(all: &[Known], own: &str) -> Choice {
    let is_own = |icon: &&Known| is_at(&icon.program, own);
    // Windows may have written it down twice.
    let mut mine = all.iter().filter(is_own).peekable();
    if mine.peek().is_none() {
        return Choice::Wait;
    }
    let Some(new) = mine.find(|icon| icon.shown.is_none()) else {
        return Choice::Leave;
    };
    let (own_file, own_version) = (file_of(own), version_of(own));
    let before = all
        .iter()
        .filter(|icon| !is_own(icon) && file_of(&icon.program) == own_file)
        .filter_map(|icon| Some((version_of(&icon.program)?, icon.shown?)))
        .filter(|(version, _)| own_version.is_none_or(|own| *version < own))
        .max();
    match before {
        Some((_, 0)) => Choice::Leave,
        _ => Choice::Show(new.key.clone()),
    }
}

/// Whether `known` is the program `own`. Of one in a folder of Windows' own, such as `Program
/// Files`, Windows writes the folder as a number: `{6D80…}\\example\\example.exe`.
fn is_at(known: &str, own: &str) -> bool {
    let (known, own) = (plain(known), plain(own));
    let rest = known
        .strip_prefix('{')
        .and_then(|rest| rest.split_once('}'));
    match rest {
        Some((_, rest)) => rest.starts_with('\\') && own.ends_with(rest),
        None => known == own,
    }
}

/// Windows does not tell large letters from small ones, nor the two strokes.
fn plain(path: &str) -> String {
    path.replace('/', "\\").to_lowercase()
}

fn file_of(path: &str) -> String {
    let plain = plain(path);
    plain.rsplit('\\').next().unwrap_or_default().to_owned()
}

/// The version that is the name of the program's folder.
fn version_of(path: &str) -> Option<[u64; 3]> {
    let plain = plain(path);
    let folder = plain.rsplit('\\').nth(1)?;
    let folder = folder.strip_prefix('v').unwrap_or(folder);
    let parts: Result<Vec<u64>, _> = folder.split('.').map(str::parse).collect();
    parts.ok()?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: &str = r"C:\ProgramData\example\app\1.60.9\example-tray.exe";

    fn known(key: &str, version: &str, shown: Option<u32>) -> Known {
        let program = format!(r"C:\ProgramData\example\app\{version}\example-tray.exe");
        at(key, &program, shown)
    }

    fn at(key: &str, program: &str, shown: Option<u32>) -> Known {
        Known {
            key: key.into(),
            program: program.into(),
            shown,
        }
    }

    fn show() -> Choice {
        Choice::Show("own".into())
    }

    #[test]
    fn it_waits_until_windows_knows_the_icon() {
        assert_eq!(choice(&[], OWN), Choice::Wait);
        assert_eq!(choice(&[known("1", "1.60.8", Some(1))], OWN), Choice::Wait);
    }

    #[test]
    fn a_choice_that_is_there_stays() {
        for shown in [0, 1] {
            let all = [
                known("before", "1.60.8", Some(1)),
                known("own", "1.60.9", Some(shown)),
            ];
            assert_eq!(choice(&all, OWN), Choice::Leave);
        }
    }

    #[test]
    fn a_new_icon_is_shown_unless_the_one_of_the_version_before_was_hidden() {
        let own = known("own", "1.60.9", None);
        assert_eq!(choice(std::slice::from_ref(&own), OWN), show());
        let of = |old: Option<u32>, before: Option<u32>| {
            // As a text 1.9.0 would be the later one.
            let all = [
                known("old", "1.9.0", old),
                own.clone(),
                known("before", "v1.60.8", before),
            ];
            choice(&all, OWN)
        };
        assert_eq!(of(None, None), show());
        assert_eq!(of(Some(0), Some(1)), show());
        assert_eq!(of(Some(1), Some(0)), Choice::Leave);
        assert_eq!(of(Some(0), None), Choice::Leave);
    }

    #[test]
    fn who_goes_back_to_an_older_version_has_the_choice_from_before_it() {
        let all = [
            known("before", "1.60.8", Some(1)),
            known("newer", "1.61.0", Some(0)),
            known("own", "1.60.9", None),
        ];
        assert_eq!(choice(&all, OWN), show());
    }

    #[test]
    fn other_programs_and_other_places_choose_nothing() {
        for other in [
            r"C:\tools\1.0.0\other.exe",
            r"C:\src\target\release\example-tray.exe",
            r"C:\a\1.60\example-tray.exe",
            r"C:\a\1.60.8.1\example-tray.exe",
            r"D:\example\app\1.60.9\example-tray.exe",
            "example-tray.exe",
        ] {
            let all = [at("other", other, Some(0)), known("own", "1.60.9", None)];
            assert_eq!(choice(&all, OWN), show(), "{other}");
        }
    }

    #[test]
    fn a_program_outside_a_folder_of_its_version_follows_the_newest() {
        let own = r"C:\example\example-tray.exe";
        let all = [known("before", "1.60.8", Some(0)), at("own", own, None)];
        assert_eq!(choice(&all, own), Choice::Leave);
    }

    #[test]
    fn a_folder_of_windows_may_be_a_number() {
        let own = r"C:\Program Files\example\1.60.9\example.exe";
        let of = |rest: &str, shown| {
            let folder = "{6D809377-6AF0-444B-8957-A3773F02200E}";
            at("own", &format!("{folder}{rest}"), shown)
        };
        let is = r"\Example\1.60.9\example.exe";
        assert_eq!(choice(&[of(is, None)], own), show());
        assert_eq!(choice(&[of(is, Some(0))], own), Choice::Leave);
        for other in [r"\other\1.60.9\example.exe", "", "example.exe"] {
            assert_eq!(choice(&[of(other, None)], own), Choice::Wait, "{other}");
        }
    }

    #[test]
    fn a_path_is_the_same_however_it_is_written() {
        let all = [at("own", &OWN.to_uppercase().replace('\\', "/"), None)];
        assert_eq!(choice(&all, OWN), show());
        let twice = [known("a", "1.60.9", Some(1)), known("own", "1.60.9", None)];
        assert_eq!(choice(&twice, OWN), show());
    }
}
