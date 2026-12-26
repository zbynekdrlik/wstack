//! An application's icon, as small as it can be: the tests start it. It asks the address it is
//! given, `--end` ends the one that runs, and `--panel` has no menu.

use std::ops::ControlFlow;
use std::process::ExitCode;
use wstack_tray::{Ended, Line, Picture, Shown, Tray, ask, copy, open};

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
        "--end" => return end(),
        "--panel" => return panel(),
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
