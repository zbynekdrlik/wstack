use super::*;
use crate::serve::testing::{free, hello, reached};
use tokio::time::Instant;

const MINE: &str = "mine.example.org";
const OTHER: &str = "other.example.org";

type Told = mpsc::UnboundedReceiver<Option<String>>;

fn open_for(address: SocketAddr, name: &str, allow: fn(SocketAddr) -> bool) -> (Shared, Told) {
    let (tell, told) = mpsc::unbounded_channel();
    let tell = move |why| drop(tell.send(why));
    let shared = Shared::open(address, vec![name.into()], move |from, _| allow(from), tell);
    (shared, told)
}

/// Open, and told so.
async fn opened(address: SocketAddr, name: &str) -> Shared {
    let (shared, mut told) = open_for(address, name, |_| true);
    assert_eq!(told.recv().await, Some(None));
    shared
}

async fn within<T>(what: impl Future<Output = T>) -> T {
    let waited = timeout(Duration::from_secs(20), what).await;
    waited.expect("it comes")
}

/// Somebody who says the first message for `name`, and then `more`.
async fn visitor(address: SocketAddr, name: &'static str, more: &[u8]) -> (TcpStream, Vec<u8>) {
    let mut said = hello(name);
    said.extend(more);
    loop {
        let mut stream = reached(address).await;
        // It may have come to one who is just giving the port back.
        if stream.write_all(&said).await.is_ok() {
            return (stream, said);
        }
    }
}

/// What they are answered until the end.
async fn answered(mut stream: TcpStream) -> Vec<u8> {
    let mut answer = Vec::new();
    // Windows says the end of a connection in its own way.
    let _ = within(stream.read_to_end(&mut answer)).await;
    answer
}

/// A program that has the port, as another version of this part may be.
async fn holder(listener: &TcpListener) -> (TcpStream, Claim) {
    let (mut link, _) = within(listener.accept()).await.unwrap();
    let line = within(line::next(&mut link, &mut Vec::new()))
        .await
        .unwrap();
    (link, Claim::read(&line).unwrap())
}

/// A program without the port, as another version may be. Gives what it is answered first.
async fn claiming(address: SocketAddr, port: u16, name: &str) -> (TcpStream, String) {
    let mut link = reached(address).await;
    let line = format!("wstack-https 1 {port} 5ec7e7{port} {name}\n");
    // In two pieces, as a network may bring it.
    let (one, two) = line.split_at(7);
    link.write_all(one.as_bytes()).await.unwrap();
    link.flush().await.unwrap();
    sleep(Duration::from_millis(50)).await;
    link.write_all(two.as_bytes()).await.unwrap();
    let answer = within(line::next(&mut link, &mut Vec::new())).await;
    (link, answer.unwrap())
}

#[tokio::test]
async fn each_visitor_comes_to_the_program_whose_name_they_ask_for() {
    let address = free();
    let mut mine = opened(address, MINE).await;
    // However it is written in the configuration.
    let mut other = opened(address, "Other.Example.ORG").await;
    let much = vec![7; 300_000];
    for (shared, name) in [(&mut mine, MINE), (&mut other, OTHER)] {
        let (mut stream, said) = visitor(address, name, b"more").await;
        let mut visit = within(shared.accept()).await;
        assert_eq!(visit.from, stream.local_addr().unwrap());
        assert_eq!(visit.to, address);
        // As if nobody had looked at it, however little is read at once.
        let mut read = vec![0; said.len()];
        let (few, rest) = read.split_at_mut(5);
        within(visit.stream.read_exact(few)).await.unwrap();
        within(visit.stream.read_exact(rest)).await.unwrap();
        assert!(read == said, "{name}");

        // Much in both directions, and each ends by itself.
        let (sent, got) = (&much, &mut Vec::new());
        let there = async {
            stream.write_all(sent).await.unwrap();
            stream.shutdown().await.unwrap();
        };
        let (_, read) = within(async { tokio::join!(there, visit.stream.read_to_end(got)) }).await;
        assert_eq!(read.unwrap(), much.len());
        let back = async {
            visit.stream.write_all(sent).await.unwrap();
            visit.stream.flush().await.unwrap();
            visit.stream.shutdown().await.unwrap();
        };
        let (_, read) = tokio::join!(back, answered(stream));
        assert!(read == much, "{name}");
    }
}

#[tokio::test]
async fn whoever_is_left_takes_the_port() {
    let address = free();
    let mine = opened(address, MINE).await;
    let mut other = opened(address, OTHER).await;
    let mut third = opened(address, "third.example.org").await;
    let begun = Instant::now();
    drop(mine);
    // One of the two has the port now, and passes on for the other.
    for (shared, name) in [(&mut other, OTHER), (&mut third, "third.example.org")] {
        let come = async {
            loop {
                let (stream, _) = visitor(address, name, b"").await;
                // Between the two programs somebody can be sent away.
                match timeout(Duration::from_millis(500), shared.accept()).await {
                    Ok(visit) => return (stream, visit),
                    Err(_) => drop(stream),
                }
            }
        };
        within(come).await;
    }
    assert!(begun.elapsed() < Duration::from_secs(10));
    // The first one comes back, now as one without the port.
    let mut mine = opened(address, MINE).await;
    let (_stream, _) = visitor(address, MINE, b"").await;
    within(mine.accept()).await;
}

#[tokio::test]
async fn a_name_of_a_living_program_is_not_given_to_another() {
    let address = free();
    let _mine = opened(address, MINE).await;
    let _other = opened(address, OTHER).await;
    for name in [MINE, OTHER] {
        let (_shared, mut told) = open_for(address, name, |_| true);
        let why = format!("another program of this computer has the name {name}");
        assert_eq!(within(told.recv()).await, Some(Some(why)));
        let (_link, answer) = claiming(address, 1, name).await;
        assert_eq!(answer, format!("no {name}"));
        let both = format!("free.example.org {name}");
        let (_link, answer) = claiming(address, 1, &both).await;
        assert_eq!(answer, format!("no {name}"));
    }
}

/// Its connection is still there, as when a child process has inherited it.
#[tokio::test]
async fn a_name_of_a_dead_program_is_free() {
    let address = free();
    let mut mine = opened(address, MINE).await;
    let (mut dead, answer) = claiming(address, free().port(), OTHER).await;
    assert_eq!(answer, "yes");
    let (_third, answer) = claiming(address, free().port(), "third.example.org").await;
    assert_eq!(answer, "yes");
    let (mut next, answer) = claiming(address, free().port(), OTHER).await;
    assert_eq!(answer, "yes");
    // The one before is told by the end of its connection.
    within(dead.read_to_end(&mut Vec::new())).await.unwrap();

    // Or somebody asks for the name first.
    let (stream, _) = visitor(address, OTHER, b"").await;
    assert_eq!(answered(stream).await, b"");
    within(next.read_to_end(&mut Vec::new())).await.unwrap();
    let (stream, _) = visitor(address, OTHER, b"").await;
    assert_eq!(answered(stream).await, UNRECOGNIZED_NAME);
    // And nobody of them came to the wrong program.
    let (_stream, _) = visitor(address, MINE, b"").await;
    within(mine.accept()).await;
    assert!(mine.visits.try_recv().is_err());
}

#[tokio::test]
async fn a_program_that_ends_gives_its_name_back() {
    let address = free();
    let _mine = opened(address, MINE).await;
    for _ in 0..3 {
        let _other = opened(address, OTHER).await;
    }
    let waiting = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = waiting.local_addr().unwrap().port();
    let (link, answer) = claiming(address, port, "third.example.org").await;
    assert_eq!(answer, "yes");
    drop(link);
    // It does listen, so only the end of its connection says it.
    let refused = async {
        loop {
            let (stream, _) = visitor(address, "third.example.org", b"").await;
            if let Ok(passed) = timeout(Duration::from_millis(200), waiting.accept()).await {
                drop(passed);
                continue;
            }
            return answered(stream).await;
        }
    };
    assert_eq!(within(refused).await, UNRECOGNIZED_NAME);
}

#[tokio::test]
async fn a_name_that_nobody_has_is_refused_once_the_port_is_shared() {
    let address = free();
    let mut mine = opened(address, MINE).await;
    // Alone it decides by itself.
    let (_stream, _) = visitor(address, OTHER, b"").await;
    within(mine.accept()).await;

    let _third = opened(address, "third.example.org").await;
    let (stream, _) = visitor(address, OTHER, b"").await;
    assert_eq!(answered(stream).await, UNRECOGNIZED_NAME);
    // The tunnel of a program can ask for the computer, and a browser for an address, which it
    // does not say.
    for name in ["localhost", "127.0.0.1"] {
        let (_stream, _) = visitor(address, name, b"").await;
        within(mine.accept()).await;
    }
    // No TLS at all: the application says that.
    let mut plain = reached(address).await;
    plain.write_all(b"GET / HTTP/1.1\r\n\r\n").await.unwrap();
    let mut visit = within(mine.accept()).await;
    let mut read = [0; 3];
    visit.stream.read_exact(&mut read).await.unwrap();
    assert_eq!(&read, b"GET");
}

#[tokio::test]
async fn whoever_is_not_allowed_is_cut_off_unread() {
    let address = free();
    let (mut mine, mut told) = open_for(address, MINE, |from| !from.ip().is_loopback());
    assert_eq!(told.recv().await, Some(None));
    assert_eq!(answered(reached(address).await).await, b"");
    drop((mine.visits.try_recv().unwrap_err(), mine));

    // A program without the port is asked too, whoever passes them on.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (mut mine, _told) = open_for(address, MINE, |from| from.port() != 7);
    let (mut link, claim) = holder(&listener).await;
    link.write_all(b"yes\n").await.unwrap();
    for from in ["192.0.2.1:7", "192.0.2.1:8"] {
        let mut passed = reached((Ipv4Addr::LOCALHOST, claim.port).into()).await;
        let line = line::passed(&claim.word, from.parse().unwrap(), address);
        passed.write_all(line.as_bytes()).await.unwrap();
        if from.ends_with('7') {
            assert_eq!(answered(passed).await, b"");
        } else {
            let visit = within(mine.accept()).await;
            assert_eq!(visit.from.to_string(), from);
        }
    }
}

#[tokio::test]
async fn only_whoever_has_the_port_can_pass_somebody_on() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (mut mine, _told) = open_for(address, MINE, |_| true);
    let (mut link, claim) = holder(&listener).await;
    assert_eq!(claim.names, [MINE]);
    link.write_all(b"yes\n").await.unwrap();
    for line in [
        "wstack-https 1 guessed 192.0.2.1:8 192.0.2.2:443\n",
        "GET / HTTP/1.1\r\n",
    ] {
        let mut stranger = reached((Ipv4Addr::LOCALHOST, claim.port).into()).await;
        stranger.write_all(line.as_bytes()).await.unwrap();
        assert_eq!(answered(stranger).await, b"");
    }
    assert!(mine.visits.try_recv().is_err());
}

/// From another address of this computer, which looks as one of the network does.
#[tokio::test]
async fn nobody_from_elsewhere_can_have_a_name() {
    let address = free();
    let mut mine = opened(address, MINE).await;
    let socket = TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.2:0".parse().unwrap()).unwrap();
    let mut stream = socket.connect(address).await.unwrap();
    let line = format!("wstack-https 1 50123 5ec7e7 {OTHER}\n");
    stream.write_all(line.as_bytes()).await.unwrap();
    // It is no TLS, as any other nonsense.
    let visit = within(mine.accept()).await;
    assert_eq!(visit.from.ip().to_string(), "127.0.0.2");
    let (_stream, _) = visitor(address, OTHER, b"").await;
    within(mine.accept()).await;
}

#[tokio::test]
async fn a_program_with_the_port_that_is_silent_is_gone() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (_mine, mut told) = open_for(address, MINE, |_| true);
    let (mut link, _) = holder(&listener).await;
    link.write_all(b"yes\n").await.unwrap();
    assert_eq!(within(told.recv()).await, Some(None));
    tokio::time::pause();
    let begun = Instant::now();
    for _ in 0..3 {
        sleep(Duration::from_secs(5)).await;
        link.write_all(b"\n").await.unwrap();
    }
    // It comes again with a new connection, and the old one is still open here.
    let (_next, _) = holder(&listener).await;
    let seconds = begun.elapsed().as_secs();
    assert!((20..=22).contains(&seconds), "{seconds}");
}

#[tokio::test]
async fn whoever_has_the_port_says_so_again_and_again() {
    let address = free();
    let _mine = opened(address, MINE).await;
    let (mut link, _) = claiming(address, free().port(), OTHER).await;
    tokio::time::pause();
    for _ in 0..3 {
        let begun = Instant::now();
        assert_eq!(link.read_u8().await.unwrap(), b'\n');
        assert!(begun.elapsed() < SILENT / 2, "{:?}", begun.elapsed());
        link.write_all(b"\n").await.unwrap();
    }
    // Whoever does not answer any more is gone.
    let begun = Instant::now();
    let _ = link.read_to_end(&mut Vec::new()).await;
    let seconds = begun.elapsed().as_secs();
    assert!((6..=9).contains(&seconds), "{seconds}");
}

/// Two of them, for as long as it takes to see that a silence would have ended it.
#[tokio::test]
async fn two_programs_stay_together() {
    let address = free();
    let _mine = opened(address, MINE).await;
    let (_other, mut told) = open_for(address, OTHER, |_| true);
    assert_eq!(told.recv().await, Some(None));
    sleep(SILENT + BEAT * 2).await;
    assert!(told.try_recv().is_err(), "it had to come again");
}

/// The program hangs up, and the visitor does not.
#[tokio::test]
async fn whoever_was_passed_on_does_not_stay_longer_than_the_program_wants() {
    let address = free();
    let _mine = opened(address, MINE).await;
    let waiting = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = waiting.local_addr().unwrap().port();
    let (_link, answer) = claiming(address, port, OTHER).await;
    assert_eq!(answer, "yes");
    let (_stays, _) = visitor(address, OTHER, b"").await;
    let (mut passed, _) = within(waiting.accept()).await.unwrap();
    passed.shutdown().await.unwrap();
    // The holder ends it on both sides.
    answered(passed).await;
}

#[tokio::test]
async fn a_program_that_had_others_beside_it_does_not_answer_for_them() {
    let address = free();
    let mine = opened(address, MINE).await;
    let _other = opened(address, OTHER).await;
    drop(mine);
    let refused = async {
        loop {
            let (stream, _) = visitor(address, MINE, b"").await;
            let answer = answered(stream).await;
            if !answer.is_empty() {
                return answer;
            }
        }
    };
    assert_eq!(within(refused).await, UNRECOGNIZED_NAME);
}

/// A program changes its name while it runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_port_that_is_given_back_just_now_is_no_failure() {
    let address = free();
    for _ in 0..20 {
        drop(opened(address, MINE).await);
        drop(opened(address, OTHER).await);
    }
}

/// What nobody else can be asked for does not keep the others away.
#[tokio::test]
async fn only_public_names_are_said_to_others() {
    let address = free();
    let _mine = opened(address, MINE).await;
    let names = vec!["localhost".into(), OTHER.into()];
    let (tell, mut told) = mpsc::unbounded_channel();
    let tell = move |why| drop(tell.send(why));
    let mut other = Shared::open(address, names, |_, _| true, tell);
    assert_eq!(within(told.recv()).await, Some(None));
    let (_stream, _) = visitor(address, OTHER, b"").await;
    within(other.accept()).await;
}

/// Without a runtime of its own it ends with the one that it runs in, and a program can close it.
#[tokio::test]
async fn the_port_is_given_back() {
    let address = free();
    let mine = opened(address, MINE).await;
    let (stream, _) = visitor(address, MINE, b"").await;
    drop(mine);
    answered(stream).await;
    let free = async {
        while std::net::TcpListener::bind(address).is_err() {
            sleep(Duration::from_millis(5)).await;
        }
    };
    within(free).await;
}
