//! The program at the card, without a card: a film of a real one, round and round. It is a process
//! of its own, as the real one is, and is killed as the real one may be.
//!
//! The film is the test picture of `wstack-view-example` at 1280x720, encoded by a card in H.264.
//! It has what the socket had: each message behind its length. Only the first of its 90 pictures is
//! a key picture, so it begins again when one is asked for. For a line that is too narrow there is
//! the same film: a test on a busy machine may get there.

use std::error::Error;
use std::path::Path;
use std::time::{Duration, Instant};

use wstack_view::message::{Message, PictureHead, State};
use wstack_view::socket::Server;
use wstack_view::{small_socket, unix_ns};

const FILM: &[u8] = include_bytes!("../test-picture.film");

pub fn play(socket: &Path) -> Result<(), Box<dyn Error>> {
    let small = small_socket(socket);
    std::thread::spawn(move || show(&small).expect("the small picture"));
    show(socket)
}

fn show(socket: &Path) -> Result<(), Box<dyn Error>> {
    let mut film = Vec::new();
    let mut rest = FILM;
    while let Some((length, more)) = rest.split_first_chunk::<4>() {
        let (message, after) = more
            .split_at_checked(u32::from_le_bytes(*length) as usize)
            .ok_or("the film is cut off")?;
        if let Message::Picture(head, stream) = Message::decode(message)? {
            film.push((head, stream));
        }
        rest = after;
    }
    let server = Server::bind(socket, None)?;
    loop {
        let client = server.accept()?;
        client.send(&Message::Status(State::Live, ""));
        let start = Instant::now();
        let mut at = 0;
        for n in 0u32.. {
            let due = start + Duration::from_secs(1) * n / 30;
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            if client.gone() {
                break;
            }
            if at == film.len() || client.take_key_wish() {
                at = 0;
            }
            let (head, stream) = film[at];
            at += 1;
            // With numbers that go on, and as if it was encoded now.
            let now = unix_ns();
            let head = PictureHead {
                number: u64::from(n) + 1,
                grid_ns: now - (head.encoded_ns - head.grid_ns),
                encoded_ns: now,
                ..head
            };
            client.send(&Message::Picture(head, stream));
        }
    }
}
