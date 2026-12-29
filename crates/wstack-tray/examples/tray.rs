//! An application's icon, as small as it can be: the tests start it. It asks the address it is
//! given, `--application` is one of the rig at the server it is given, `--end` ends the one that runs, `--panel` has no menu, and `--many` has a new picture all
//! the time.

use std::ops::ControlFlow;
use std::process::ExitCode;
use wstack_tray::{Application, Ended, Line, Picture, Shown, Tray, ask, copy, open};

const NAME: &str = "wstack-tray-example";
const PAGE: &str = "https://page.example.org/?a=1&b=2";

#[derive(Clone, PartialEq)]
enum Do {
    Open,
    Copy(String),
    End,
}

/// What it was told: `well|Card:2 ms,*5 ms` is the state, and a line with two below it, one of them
/// marked.
fn menu(told: &str) -> Vec<Line<Do>> {
    let mut parts = told.split('|');
    let mut menu = vec![Line::Text(parts.next().unwrap_or_default().into())];
    menu.extend(parts.map(|part| match part.split_once(':') {
        Some((text, below)) => {
            let line = |text: &str| {
                let name = text.trim_start_matches('*');
                Line::Marked(name.into(), name != text, Do::Copy(name.into()))
            };
            Line::More(text.into(), below.split(',').map(line).collect())
        }
        None => Line::Text(part.into()),
    }));
    let does = |text: &str, does| Line::Does(text.into(), does);
    let copies = does("Copy", Do::Copy(PAGE.into()));
    menu.extend([Line::Gap, does("Open", Do::Open), copies]);
    menu.extend([Line::Gap, does("Exit", Do::End)]);
    menu
}

fn shown(colour: [u8; 3], told: &str) -> Shown<Do> {
    Shown {
        picture: Picture::draw(16, |x, y| (x > 2 && y > 2).then_some(colour)),
        over: told.into(),
        menu: menu(told),
    }
}

fn main() -> ExitCode {
    let first = std::env::args().nth(1).unwrap_or_default();
    match first.as_str() {
        "--application" => return application(),
        "--end" => return end(),
        "--panel" => return panel(),
        "--many" => return many(),
        _ => {}
    }
    let look = move || match ask::<String>(&first) {
        Ok(told) => shown([0, 160, 80], &told),
        Err(_) => shown([140, 140, 140], "it does not answer"),
    };
    let ended = Tray::new(NAME, shown([140, 140, 140], "just started"))
        .title("The example")
        .click(Do::Open)
        .run(look, |what| {
            match what {
                Do::Open => open(PAGE),
                Do::Copy(text) => copy(&text),
                Do::End => return ControlFlow::Break(()),
            }
            ControlFlow::Continue(())
        });
    // An application may go on without its icon.
    std::thread::sleep(std::time::Duration::from_millis(300));
    match ended {
        Ok(Ended::ByHand) => ExitCode::SUCCESS,
        Ok(Ended::ThereIsOne) => ExitCode::from(3),
        Ok(Ended::ByProgram) => ExitCode::from(6),
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn application() -> ExitCode {
    let server = std::env::args().nth(2).unwrap_or_default();
    let page = std::env::args().nth(3);
    let application = Application {
        name: "example",
        program: "wstack-tray-application",
        server: &server,
        page: page.as_deref(),
        picture: |x: u32, y: u32| (x > 2 && y > 2).then_some([0, 160, 80]),
    };
    match application.run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(windows)]
fn end() -> ExitCode {
    match wstack_tray::end(NAME) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(4),
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// Ends with a click of the right button, and well only when it had kept the message 32775 for
/// itself before.
#[cfg(windows)]
fn panel() -> ExitCode {
    use std::cell::Cell;
    use std::rc::Rc;
    use wstack_tray::{Button, Event, Next};

    let is_well = Rc::new(Cell::new(false));
    let (kept, seen) = (Rc::clone(&is_well), Rc::new(Cell::new(false)));
    let sees = Rc::clone(&seen);
    let mut first = shown([0, 160, 80], "a panel");
    first.menu.clear();
    let ended = Tray::<Do>::new("wstack-tray-panel", first)
        .before(move |message| {
            let is_ours = message.message == 32_775;
            sees.set(sees.get() || is_ours);
            is_ours
        })
        .drive(move |event| match event {
            Some(Event::Click(Button::Right, place)) => {
                kept.set(seen.get() && place.width > 0 && place.height > 0);
                Next::End
            }
            _ => Next::Stay,
        });
    match ended {
        Ok(Ended::ByHand) if is_well.get() => ExitCode::SUCCESS,
        Ok(Ended::ByProgram) => ExitCode::from(6),
        other => {
            eprintln!("{other:?}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn end() -> ExitCode {
    ExitCode::FAILURE
}

#[cfg(not(windows))]
fn panel() -> ExitCode {
    ExitCode::FAILURE
}

/// Ends well when GTK looks for the last picture in no more places than for the first, and has found
/// each of them at once.
#[cfg(target_os = "linux")]
fn many() -> ExitCode {
    use std::cell::RefCell;
    use std::rc::Rc;
    use wstack_tray::Next;

    let picture = |number| shown([number, 160, 80], "many");
    let counts = Rc::new(RefCell::new(Vec::new()));
    let (counted, mut number) = (Rc::clone(&counts), 0);
    let missing = Rc::new(RefCell::new(Vec::new()));
    let missed = Rc::clone(&missing);
    let ended = Tray::<Do>::new("wstack-tray-many", picture(0)).drive(move |_| {
        counted.borrow_mut().push(places());
        // The first is not looked for while a bar may still come.
        if number > 5 {
            missed.borrow_mut().extend(unknown());
        }
        number += 1;
        if number == 40 {
            return Next::End;
        }
        Next::Show(picture(number))
    });
    // GTK draws it itself only after a moment without a bar.
    let is_well = counts.borrow().last() == Some(&1);
    if matches!(ended, Ok(Ended::ByHand)) && is_well && missing.borrow().is_empty() {
        return ExitCode::SUCCESS;
    }
    let (counts, missing) = (counts.borrow(), missing.borrow());
    eprintln!("{ended:?}, places: {counts:?}, not found: {missing:?}");
    ExitCode::FAILURE
}

/// The pictures that GTK does not find.
#[cfg(target_os = "linux")]
fn unknown() -> Vec<String> {
    use gtk::prelude::IconThemeExt;

    let folder = std::env::var("XDG_RUNTIME_DIR").expect("the test sets it");
    let files = std::fs::read_dir(format!("{folder}/wstack-tray-many-pictures"));
    let theme = gtk::IconTheme::default().expect("there is a screen");
    // Before 0.18.1 each had a folder of its own.
    let names = files.into_iter().flatten().flatten();
    let names = names.map(|file| file.path().with_extension(""));
    let names = names.filter_map(|name| Some(name.file_name()?.to_str()?.to_owned()));
    // `has_icon` knows only those of a whole theme.
    let is_there = |name: &str| {
        let found = theme.lookup_icon(name, 16, gtk::IconLookupFlags::empty());
        found.is_some()
    };
    names.filter(|name| !is_there(name)).collect()
}

/// In how many places of this icon GTK looks for a picture.
#[cfg(target_os = "linux")]
#[allow(unsafe_code)] // The library does not give it.
fn places() -> usize {
    use gtk::glib::translate::FromGlibPtrContainer;

    let (mut all, mut count) = (std::ptr::null_mut(), 0);
    // SAFETY: on the thread of GTK, and the list is ours afterwards.
    let all: Vec<String> = unsafe {
        let theme = gtk::ffi::gtk_icon_theme_get_default();
        gtk::ffi::gtk_icon_theme_get_search_path(theme, &mut all, &mut count);
        FromGlibPtrContainer::from_glib_full(all)
    };
    let is_ours = |place: &&String| place.contains("wstack-tray-many");
    all.iter().filter(is_ours).count()
}

#[cfg(not(target_os = "linux"))]
fn many() -> ExitCode {
    ExitCode::FAILURE
}
