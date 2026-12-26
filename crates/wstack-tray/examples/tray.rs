//! An application's icon, as small as it can be: the tests start it. It asks the address it is
//! given, and `--end` ends the one that runs.

use std::process::ExitCode;
use wstack_tray::{Ended, Picture, Shown, Tray, ask, copy, open};

const NAME: &str = "wstack-tray-example";
const PAGE: &str = "https://page.example.org/?a=1&b=2";

fn main() -> ExitCode {
    let first = std::env::args().nth(1).unwrap_or_default();
    if first == "--end" {
        return end();
    }
    let shown = |colour, line| Shown {
        picture: Picture::draw(16, |x, y| (x > 2 && y > 2).then_some(colour)),
        line,
    };
    let look = move || match ask::<String>(&first) {
        Ok(line) => shown([0, 160, 80], line),
        Err(_) => shown([140, 140, 140], "it does not answer".into()),
    };
    let tray = Tray::new(NAME, shown([140, 140, 140], "just started".into()))
        .title("The example")
        .click(|| open(PAGE))
        .line("Open", || open(PAGE))
        .line("Copy", || copy(PAGE))
        .gap()
        .end("Exit");
    match tray.run(look) {
        Ok(Ended::ByHand) => ExitCode::SUCCESS,
        Ok(Ended::ThereIsOne) => ExitCode::from(3),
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

#[cfg(not(windows))]
fn end() -> ExitCode {
    ExitCode::FAILURE
}
