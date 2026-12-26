//! The program at the card, as an application has its own, and a picture to try it with.
//!
//! `wstack-view-example serve <folder> [h264|h265]` gives the picture of the share `example/picture`
//! under that folder at `<folder>/picture.sock`. `wstack-view-example draw <folder> <width> <height>`
//! draws one there.

#![cfg_attr(
    target_os = "linux",
    expect(unsafe_code, reason = "Vulkan has no other way in")
)]

#[cfg(target_os = "linux")]
mod memory;
#[cfg(target_os = "linux")]
mod pattern;
#[cfg(target_os = "linux")]
mod test_picture;

type Error = Box<dyn std::error::Error>;

#[cfg(target_os = "linux")]
fn main() -> Result<std::convert::Infallible, Error> {
    use std::path::Path;

    use test_picture::{TestPicture, draw};
    use wstack_view::card::card_share::ShareName;
    use wstack_view::card::{Gpu, Source, run};
    use wstack_view::message::Codec;

    let words: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let share = |folder: &str| ShareName::under(folder, "example/picture");
    match words[..] {
        ["serve", folder, ref codec @ ..] => {
            let mut source = Source::new(share(folder)?, Path::new(folder).join("picture.sock"));
            if codec == ["h265"] {
                source.codec = Codec::H265;
            }
            run(&source).map_err(Error::from)
        }
        ["draw", folder, width, height] => {
            let picture = TestPicture {
                width: width.parse()?,
                height: height.parse()?,
                pictures: 30,
            };
            draw(&Gpu::open()?, &share(folder)?, picture)
        }
        _ => Err("serve <folder> [h264|h265], or draw <folder> <width> <height>".into()),
    }
}

#[cfg(not(target_os = "linux"))]
fn main() -> Result<(), Error> {
    Err("it runs on Linux only".into())
}
