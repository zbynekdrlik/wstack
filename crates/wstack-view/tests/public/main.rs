//! A picture's way through the web server: a program without a card at one end (the real
//! [`Server`]), pages at the other.
#![cfg(unix)]

mod line;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::routing::get;
use futures_util::{SinkExt, StreamExt};
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::Message as Frame;
use wstack_view::message::{Ask, Codec, Message, PictureHead, State};
use wstack_view::socket::{Client, Server};
use wstack_view::{Rates, Upgrade, View, unix_ns};

const LIMIT: Duration = Duration::from_secs(20);
/// Longer than the pause before the program is looked for again.
const AGAIN: Duration = Duration::from_millis(1300);

struct Place {
    _dir: tempfile::TempDir,
    socket: PathBuf,
}

/// The web server of an application. Gives the address of the WebSocket; a page is let go when
/// `ends` is `true`.
async fn serve(view: View, ends: watch::Receiver<bool>) -> String {
    let answer = async move |page: Upgrade| {
        let mut ends = ends.clone();
        view.answer(page, async move {
            if ends.wait_for(|ends| *ends).await.is_err() {
                std::future::pending::<()>().await;
            }
        })
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let web = Router::new().route("/ws/picture", get(answer));
    tokio::spawn(async move { axum::serve(listener, web).await.unwrap() });
    format!("ws://{address}/ws/picture")
}

fn never() -> watch::Receiver<bool> {
    watch::channel(false).1
}

impl Place {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("picture.sock");
        Self { _dir: dir, socket }
    }

    fn view(&self) -> View {
        View::new(&self.socket, &Rates::default())
    }

    async fn serve(&self) -> String {
        serve(self.view(), never()).await
    }
}

/// The next web server that connects to the program.
async fn accept(server: &Arc<Server>) -> Client {
    let server = server.clone();
    let accepted = tokio::task::spawn_blocking(move || server.accept().unwrap());
    tokio::time::timeout(LIMIT, accepted)
        .await
        .expect("the server connects")
        .unwrap()
}

async fn until(what: &str, done: impl Fn() -> bool) {
    let end = Instant::now() + LIMIT;
    while !done() {
        assert!(Instant::now() < end, "{what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn picture(client: &Client, number: u64, key: bool, size: usize) {
    let head = PictureHead {
        key,
        codec: Codec::H264,
        width: 64,
        height: 64,
        number,
        grid_ns: 1,
        encoded_ns: 2,
    };
    client.send(&Message::Picture(head, &vec![number as u8; size]));
}

/// An open page.
struct Page(
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
);

impl Page {
    async fn open(url: &str) -> Self {
        Self(tokio_tungstenite::connect_async(url).await.unwrap().0)
    }

    async fn next(&mut self) -> Vec<u8> {
        let frame = tokio::time::timeout(LIMIT, self.0.next()).await;
        match frame.expect("in time").expect("open").unwrap() {
            Frame::Binary(bytes) => bytes.into(),
            other => panic!("{other:?}"),
        }
    }

    async fn state(&mut self, want: State) {
        loop {
            if let Message::Status(state, _) = Message::decode(&self.next().await).unwrap()
                && state == want
            {
                return;
            }
        }
    }

    /// The next picture's number and whether it is a key picture.
    async fn picture(&mut self) -> (u64, bool) {
        loop {
            if let Message::Picture(head, _) = Message::decode(&self.next().await).unwrap() {
                return (head.number, head.key);
            }
        }
    }

    async fn closes(&mut self) {
        let end = async {
            while let Some(Ok(frame)) = self.0.next().await {
                if frame.is_close() {
                    break;
                }
            }
        };
        tokio::time::timeout(LIMIT, end)
            .await
            .expect("it is let go");
    }

    async fn ask(&mut self, ask: Ask) {
        self.0
            .send(Frame::Binary(ask.encode().into()))
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn the_program_works_only_while_a_page_is_open() {
    let place = Place::new();
    let server = Arc::new(Server::bind(&place.socket, None).unwrap());
    let url = place.serve().await;
    let connecting = accept(&server);
    tokio::pin!(connecting);
    let early = tokio::time::timeout(Duration::from_millis(1500), &mut connecting).await;
    assert!(early.is_err(), "nobody watches");

    let mut page = Page::open(&url).await;
    let program = connecting.await;
    page.state(State::Starting).await;
    until("a key picture is asked for", || program.take_key_wish()).await;
    program.send(&Message::Status(State::Live, ""));
    page.state(State::Live).await;
    picture(&program, 7, false, 10);
    picture(&program, 8, true, 10);
    picture(&program, 9, false, 10);
    assert_eq!(page.picture().await, (8, true), "a decoder can start");
    assert_eq!(page.picture().await, (9, false));

    // a second page begins at a key picture too, and the first is not disturbed
    let mut second = Page::open(&url).await;
    second.state(State::Live).await;
    until("another key picture", || program.take_key_wish()).await;
    picture(&program, 10, false, 10);
    picture(&program, 11, true, 10);
    assert_eq!(second.picture().await, (11, true));
    assert_eq!(page.picture().await, (10, false));
    assert_eq!(page.picture().await, (11, true));

    drop(page);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!program.gone(), "one still watches");
    drop(second);
    until("the program is let go", || program.gone()).await;
    // and again
    let _page = Page::open(&url).await;
    accept(&server).await;
}

#[tokio::test]
async fn a_page_is_told_what_is_wrong_and_goes_on_by_itself() {
    let place = Place::new();
    let view = place.view();
    let url = serve(view.clone(), never()).await;
    let mut page = Page::open(&url).await;
    page.state(State::NoProgram).await;
    drop(page);
    until("the view is idle", || view.viewers() == 0).await;
    tokio::time::sleep(AGAIN).await;
    // Whoever comes now does not hear why the last connection ended.
    let mut page = Page::open(&url).await;
    let first = page.next().await;
    assert_eq!(
        Message::decode(&first),
        Ok(Message::Status(State::Starting, ""))
    );
    page.state(State::NoProgram).await;

    let server = Arc::new(Server::bind(&place.socket, None).unwrap());
    let program = accept(&server).await;
    program.send(&Message::Status(State::NoWriter, "no share"));
    page.state(State::NoWriter).await;
    picture(&program, 1, true, 10);
    program.send(&Message::Status(State::Refused, "why"));
    assert_eq!(page.picture().await, (1, true));
    page.state(State::Refused).await;

    drop(program);
    page.state(State::NoProgram).await;
    accept(&server).await;
}

#[tokio::test]
async fn a_view_that_is_off_lets_the_card_alone() {
    let place = Place::new();
    let server = Arc::new(Server::bind(&place.socket, None).unwrap());
    let (switch, on) = watch::channel(true);
    let view = View::only_while(on, &place.socket, &Rates::default());
    let url = serve(view, never()).await;
    let mut page = Page::open(&url).await;
    let program = accept(&server).await;
    switch.send(false).unwrap();
    until("the program is let go", || program.gone()).await;
    page.state(State::Off).await;
    switch.send(true).unwrap();
    accept(&server).await;
    page.state(State::Starting).await;
    // It stays as it is when the switch is gone.
    drop(switch);
    drop(page);
    let _page = Page::open(&url).await;
    accept(&server).await;
}

/// Such as with its login.
#[tokio::test]
async fn a_page_that_may_not_any_more_is_let_go() {
    let place = Place::new();
    let server = Arc::new(Server::bind(&place.socket, None).unwrap());
    let (end, ends) = watch::channel(false);
    let view = place.view();
    let url = serve(view.clone(), ends).await;
    let mut page = Page::open(&url).await;
    let program = accept(&server).await;
    assert_eq!(view.viewers(), 1);
    end.send(true).unwrap();
    page.closes().await;
    until("the program is let go", || program.gone()).await;
    assert_eq!(view.viewers(), 0);
}

/// An application that reads its settings anew makes another view of the same program.
#[tokio::test]
async fn a_view_that_is_dropped_leaves_the_program_to_the_next() {
    let place = Place::new();
    let server = Arc::new(Server::bind(&place.socket, None).unwrap());
    let view = Arc::new(std::sync::Mutex::new(Some(place.view())));
    let answer = {
        let view = view.clone();
        async move |page: Upgrade| {
            let view = view.lock().unwrap().clone().unwrap();
            view.answer(page, std::future::pending())
        }
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/ws/picture", listener.local_addr().unwrap());
    let web = Router::new().route("/ws/picture", get(answer));
    tokio::spawn(async move { axum::serve(listener, web).await.unwrap() });
    let mut old = Page::open(&url).await;
    let program = accept(&server).await;
    *view.lock().unwrap() = Some(place.view());
    old.closes().await;
    until("the program is let go", || program.gone()).await;
    let _new = Page::open(&url).await;
    accept(&server).await;
}

/// 100 pictures of 1 MB: far more than the buffers on the way hold, so the page that takes none
/// falls behind for certain.
#[tokio::test]
async fn a_slow_page_goes_on_at_a_key_picture_and_holds_up_nobody() {
    // the slow page is behind after a few; all have to go before the server gives it up (10 s)
    const COUNT: u64 = 100;
    let place = Place::new();
    let server = Arc::new(Server::bind(&place.socket, None).unwrap());
    let url = place.serve().await;
    let mut slow = Page::open(&url).await;
    let mut quick = Page::open(&url).await;
    let program = accept(&server).await;
    slow.state(State::Starting).await;
    quick.state(State::Starting).await;
    until("a key picture is asked for", || program.take_key_wish()).await;

    for number in 1..=COUNT {
        let sender = program.clone();
        tokio::task::spawn_blocking(move || picture(&sender, number, number == 1, 1 << 20))
            .await
            .unwrap();
        // in step with the quick page, so only the slow one can fall behind
        assert_eq!(quick.picture().await, (number, number == 1));
    }
    assert!(!program.gone(), "the program was never held up");

    // now it reads: what was on the way, without a gap, and then nothing it could not decode
    let mut last = 0;
    let behind = loop {
        let next = tokio::time::timeout(Duration::from_secs(1), slow.picture()).await;
        let Ok((number, _)) = next else { break last };
        assert_eq!(number, last + 1);
        last = number;
    };
    assert!(behind < COUNT, "it was behind");
    until("it asks for a key picture", || program.take_key_wish()).await;
    picture(&program, COUNT + 1, false, 10);
    picture(&program, COUNT + 2, true, 10);
    assert_eq!(slow.picture().await, (COUNT + 2, true));
    assert_eq!(quick.picture().await, (COUNT + 1, false));
}

#[tokio::test]
async fn a_page_learns_the_servers_clock_and_can_ask_for_a_key_picture() {
    let place = Place::new();
    let server = Arc::new(Server::bind(&place.socket, None).unwrap());
    let url = place.serve().await;
    let mut page = Page::open(&url).await;
    let program = accept(&server).await;
    until("the first wish", || program.take_key_wish()).await;
    page.ask(Ask::Key).await;
    until("the page's own wish", || program.take_key_wish()).await;

    let before = unix_ns();
    page.ask(Ask::Clock(77)).await;
    let unix_ns = loop {
        if let Message::Clock { asked, unix_ns } = Message::decode(&page.next().await).unwrap() {
            assert_eq!(asked, 77);
            break unix_ns;
        }
    };
    let clock = before..=wstack_view::unix_ns();
    assert!(clock.contains(&unix_ns), "{unix_ns} in {clock:?}");

    let unknown = Frame::Binary(b"?".to_vec().into());
    page.0.send(unknown).await.unwrap();
    page.closes().await;
}
