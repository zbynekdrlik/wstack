//! A line that does not carry the whole stream: the program's two sockets without a card, and
//! between the server and the page a line with a bit rate and room for everything that waits.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio_tungstenite::tungstenite::Message as Frame;
use wstack_view::message::{Ask, Codec, Message, PictureHead, State};
use wstack_view::socket::Server;
use wstack_view::{small_socket, unix_ns};

use super::Place;

/// The bytes of a picture at 60 Mbit/s, thirty a second.
const WHOLE: usize = 250_000;
/// The same at 16 Mbit/s, the most of the steps that a line of 20 Mbit/s carries.
const SMALL: usize = 16_000_000 / 8 / 30;

/// All that a page hears that has its picture.
const PLAYS: [State; 2] = [State::Starting, State::Live];

/// The program's end of one socket: thirty pictures a second in the bit rate it is asked for, a key picture
/// first and when one is asked for. While its socket is moved away it is as good as gone.
fn program(socket: &Path) {
    program_with(socket, |_| Some(()));
}

/// The same with an encoder that `place` gives: it is asked again and again, with the time since
/// the server came, and what it gives is held until the server goes.
fn program_with<T>(socket: &Path, mut place: impl FnMut(Duration) -> Option<T> + Send + 'static) {
    let server = Server::bind(socket, None).unwrap();
    let socket = socket.to_path_buf();
    std::thread::spawn(move || {
        loop {
            let client = server.accept().unwrap();
            let came = Instant::now();
            let place = loop {
                let place = place(came.elapsed());
                if place.is_some() || client.gone() {
                    break place;
                }
                client.send(&Message::Status(State::Refused, "no more encoders"));
                std::thread::sleep(Duration::from_millis(100));
            };
            if place.is_none() {
                continue;
            }
            client.send(&Message::Status(State::Live, ""));
            let start = Instant::now();
            for n in 0u32.. {
                let due = start + Duration::from_secs(1) * n / 30;
                std::thread::sleep(due.saturating_duration_since(Instant::now()));
                if client.gone() || !socket.exists() {
                    break;
                }
                let now = unix_ns();
                let head = PictureHead {
                    key: client.take_key_wish() || n == 0,
                    codec: Codec::H264,
                    width: 64,
                    height: 64,
                    number: u64::from(n) + 1,
                    grid_ns: now,
                    encoded_ns: now,
                };
                let size = client.rate().map_or(WHOLE, |bits| bits as usize / 8 / 30);
                client.send(&Message::Picture(head, &vec![0; size]));
            }
        }
    });
}

/// A line to `to` that carries so many bytes a second towards the page and keeps the rest.
async fn line(to: SocketAddr, bytes_a_second: f64) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (page, _) = listener.accept().await.unwrap();
        let (mut from_page, mut to_page) = page.into_split();
        let (mut from_server, mut to_server) = TcpStream::connect(to).await.unwrap().into_split();
        tokio::spawn(async move { tokio::io::copy(&mut from_page, &mut to_server).await });
        let (waits, mut waiting) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
        tokio::spawn(async move {
            let mut free = tokio::time::Instant::now();
            while let Some(bytes) = waiting.recv().await {
                let took = Duration::from_secs_f64(bytes.len() as f64 / bytes_a_second);
                // a sleep that ended late is made up for
                let idle = tokio::time::Instant::now() - Duration::from_millis(20);
                free = free.max(idle) + took;
                tokio::time::sleep_until(free).await;
                if to_page.write_all(&bytes).await.is_err() {
                    return;
                }
            }
        });
        let mut buffer = vec![0; 16 << 10];
        while let Ok(n @ 1..) = from_server.read(&mut buffer).await {
            if waits.send(buffer[..n].to_vec()).is_err() {
                return;
            }
        }
    });
    addr
}

/// One picture at the page: how old it was, its bytes, whether it follows the one before or is a key
/// picture.
struct Came {
    late: Duration,
    size: usize,
    fits: bool,
}

fn seen(number: u64) -> Frame {
    Frame::Binary(Ask::Seen(number).encode().into())
}

/// A page that answers each picture as the real one does. Gives the pictures of `length` that came
/// after `settled`. It is told nothing but what it `may` be.
async fn watch(addr: SocketAddr, may: &[State], settled: Duration, length: Duration) -> Vec<Came> {
    let url = format!("ws://{addr}/ws/picture");
    let (mut page, _) = tokio_tungstenite::connect_async(url).await.unwrap();
    page.send(seen(0)).await.unwrap();
    let start = Instant::now();
    let mut came = Vec::new();
    let mut last = None;
    while start.elapsed() < settled + length {
        let frame = tokio::time::timeout(Duration::from_secs(10), page.next()).await;
        let Frame::Binary(bytes) = frame.expect("in time").expect("open").unwrap() else {
            panic!("only binary messages");
        };
        let (head, stream) = match Message::decode(&bytes).unwrap() {
            Message::Picture(head, stream) => (head, stream),
            Message::Status(state, _) if may.contains(&state) => continue,
            other => panic!("it is told {other:?}"),
        };
        let late = Duration::from_nanos((unix_ns() - head.encoded_ns).max(0) as u64);
        page.send(seen(head.number)).await.unwrap();
        if start.elapsed() >= settled {
            came.push(Came {
                late,
                size: stream.len(),
                fits: head.key || last.is_some_and(|last| last + 1 == head.number),
            });
        }
        last = Some(head.number);
    }
    came
}

fn p95(came: &[Came]) -> Duration {
    let mut late: Vec<_> = came.iter().map(|c| c.late).collect();
    late.sort_unstable();
    late[(late.len() - 1) * 95 / 100]
}

#[tokio::test(flavor = "multi_thread")]
async fn a_line_that_is_too_narrow_gets_a_smaller_stream_in_time() {
    let place = Place::new();
    program(&place.socket);
    program(&small_socket(&place.socket));
    let view = place.view();
    let url = super::serve(view.clone(), super::never()).await;
    let server: SocketAddr = url.split('/').nth(2).unwrap().parse().unwrap();
    let narrow = line(server, 20e6 / 8.0).await;
    let both = async {
        // By now one of them has the other stream.
        tokio::time::sleep(Duration::from_secs(7)).await;
        view.viewers()
    };
    let (outside, hall, viewers) = tokio::join!(
        watch(
            narrow,
            &PLAYS,
            Duration::from_secs(5),
            Duration::from_secs(4)
        ),
        watch(
            server,
            &PLAYS,
            Duration::from_secs(1),
            Duration::from_secs(8)
        ),
        both,
    );
    assert_eq!(viewers, 2);
    let late = p95(&outside);
    assert!(late < Duration::from_millis(200), "{late:?} late");
    assert!(outside.len() >= 25 * 4, "{} in 4 s", outside.len());
    let sizes: std::collections::BTreeSet<_> = outside.iter().map(|c| c.size).collect();
    assert_eq!(sizes, [SMALL].into(), "bytes a picture");
    assert!(
        outside.iter().all(|c| c.fits),
        "a gap without a key picture"
    );
    // and who has the room sees nothing of it
    assert!(hall.len() >= 29 * 8, "{} in 8 s", hall.len());
    assert!(hall.iter().all(|c| c.size == WHOLE && c.fits));
    assert!(p95(&hall) < Duration::from_millis(100));
}

/// A page on a line of 20 Mbit/s, of a program whose whole stream is there: what came to it in five
/// seconds, when all is settled.
async fn on_a_narrow_line(place: &Place) -> Vec<Came> {
    on_a_narrow_line_after(place, &PLAYS, Duration::from_secs(8)).await
}

async fn on_a_narrow_line_after(place: &Place, may: &[State], settled: Duration) -> Vec<Came> {
    program(&place.socket);
    let url = super::serve(place.view(), super::never()).await;
    let server: SocketAddr = url.split('/').nth(2).unwrap().parse().unwrap();
    let narrow = line(server, 20e6 / 8.0).await;
    watch(narrow, may, settled, Duration::from_secs(5)).await
}

fn is_the_whole_one(came: &[Came]) {
    assert!(came.len() >= 5 * 3, "{} in 5 s", came.len());
    assert!(came.iter().all(|c| c.size == WHOLE && c.fits));
}

/// The driver gives only so many encoders to all programs of the machine together.
#[tokio::test(flavor = "multi_thread")]
async fn a_narrow_line_keeps_the_whole_stream_when_the_small_one_is_refused() {
    let place = Place::new();
    let small = Server::bind(&small_socket(&place.socket), None).unwrap();
    let (tell, tried) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        loop {
            let client = small.accept().unwrap();
            let _ = tell.send(());
            // The program begins anew each time, and that is no sign of a picture.
            while !client.gone() {
                client.send(&Message::Status(State::Refused, "no more encoders"));
                std::thread::sleep(Duration::from_millis(250));
                client.send(&Message::Status(State::Starting, ""));
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    });
    is_the_whole_one(&on_a_narrow_line(&place).await);
    assert_eq!(tried.try_iter().count(), 1, "the small one was tried once");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_narrow_line_keeps_the_whole_stream_when_there_is_no_small_one() {
    is_the_whole_one(&on_a_narrow_line(&Place::new()).await);
}

/// A page that was alone has only just let go of the encoder that the small stream needs.
#[tokio::test(flavor = "multi_thread")]
async fn a_small_stream_that_is_refused_for_a_moment_is_waited_for() {
    let place = Place::new();
    let after = |time| (time > Duration::from_millis(700)).then_some(());
    program_with(&small_socket(&place.socket), after);
    let came = on_a_narrow_line(&place).await;
    assert!(came.len() >= 25 * 5, "{} in 5 s", came.len());
    assert!(came.iter().all(|c| c.size == SMALL && c.fits));
}

/// Such as with an update: that is no encoder that is refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_begins_again_gives_the_small_stream_soon() {
    let place = Place::new();
    let sockets = [place.socket.clone(), small_socket(&place.socket)];
    program(&sockets[1]);
    let again = async {
        tokio::time::sleep(Duration::from_secs(6)).await;
        let away = |socket: &Path| socket.with_extension("away");
        for socket in &sockets {
            std::fs::rename(socket, away(socket)).unwrap();
        }
        tokio::time::sleep(Duration::from_secs(4)).await;
        for socket in &sockets {
            std::fs::rename(away(socket), socket).unwrap();
        }
    };
    let may = [State::Starting, State::Live, State::NoProgram];
    let watching = on_a_narrow_line_after(&place, &may, Duration::from_secs(20));
    let (came, ()) = tokio::join!(watching, again);
    assert!(came.len() >= 25 * 5, "{} in 5 s", came.len());
    assert!(came.iter().all(|c| c.size == SMALL && c.fits));
}

/// Another program has taken the second encoder meanwhile, and the small stream may be the quicker
/// one.
#[tokio::test(flavor = "multi_thread")]
async fn the_last_encoder_is_for_the_whole_stream() {
    tokio::join!(with_one_encoder(0, 300), with_one_encoder(300, 0));
}

async fn with_one_encoder(whole: u64, small: u64) {
    let place = Place::new();
    let encoders = Arc::new(Semaphore::new(2));
    for (socket, wait) in [
        (place.socket.clone(), whole),
        (small_socket(&place.socket), small),
    ] {
        let encoders = encoders.clone();
        program_with(&socket, move |time| {
            let is_time = time >= Duration::from_millis(wait);
            is_time.then(|| encoders.clone().try_acquire_owned().ok())?
        });
    }
    let (switch, on) = tokio::sync::watch::channel(true);
    let view = wstack_view::View::only_while(on, &place.socket, &wstack_view::Rates::default());
    let url = super::serve(view, super::never()).await;
    let server: SocketAddr = url.split('/').nth(2).unwrap().parse().unwrap();
    let narrow = line(server, 8e6 / 8.0).await;
    let one_less = async {
        tokio::time::sleep(Duration::from_secs(6)).await;
        assert_eq!(encoders.available_permits(), 0, "both streams run");
        switch.send(false).unwrap();
        let other = encoders.acquire().await.unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        switch.send(true).unwrap();
        tokio::time::sleep(Duration::from_secs(16)).await;
        drop(other);
    };
    let may = [State::Starting, State::Live, State::Off, State::Refused];
    let (settled, length) = (Duration::from_secs(13), Duration::from_secs(6));
    let (slow, good, ()) = tokio::join!(
        watch(narrow, &may, settled, length),
        watch(server, &may, settled, length),
        one_less,
    );
    assert!(good.len() >= 25 * 6, "{} in 6 s", good.len());
    assert!(slow.len() >= 6, "{} in 6 s on the narrow line", slow.len());
    assert!(good.iter().chain(&slow).all(|c| c.size == WHOLE && c.fits));
}
