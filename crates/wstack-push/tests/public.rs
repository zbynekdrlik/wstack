//! As an application has it: the test is the service that the messages go to.

use axum::Router;
use axum::body::Bytes;
use axum::http::{HeaderMap, Response};
use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::net::TcpListener;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use wstack_push::{Device, Key, KeyError, Note, Phone, Push, PushError, Sent, Unfit};

const CONTACT: &str = "https://page.example.org";

struct Service {
    origin: String,
    got: UnboundedReceiver<(HeaderMap, Bytes)>,
}

/// A service that always answers the same.
async fn service(status: u16, after: Option<&'static str>, says: &'static str) -> Service {
    let (tell, got) = unbounded_channel();
    let app = Router::new().fallback(async move |headers: HeaderMap, body: Bytes| {
        tell.send((headers, body)).unwrap();
        let mut answer = Response::builder().status(status);
        if let Some(after) = after {
            answer = answer.header("retry-after", after);
        }
        // Somewhere that would say yes.
        answer = answer.header("location", "/other");
        answer.body(says.to_owned()).unwrap()
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    Service { origin, got }
}

fn key() -> Key {
    Key::open(&tempfile::tempdir().unwrap().path().join("key")).unwrap()
}

fn push(also: &str) -> Push {
    Push::new(key(), CONTACT).unwrap().also(also)
}

fn plain(text: &str) -> Vec<u8> {
    use base64::Engine as _;
    let engine = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    engine.decode(text).unwrap()
}

#[tokio::test]
async fn a_phone_reads_what_was_sent() {
    let mut service = service(201, None, "").await;
    let push = push(&service.origin);
    let phone = Phone::new(&format!("{}/send/1", service.origin));
    push.knows(&phone.device()).unwrap();
    let note = Note {
        open: Some("/#/clip-7".into()),
        tag: Some("clip 7".into()),
        stays: true,
        shakes: vec![300, 100],
        ..Note::new("Nový klip", "Dá sa už pozrieť.")
    };
    assert_eq!(push.send(&phone.device(), &note).await, Sent::Sent);
    let (headers, body) = service.got.recv().await.unwrap();
    assert_eq!(phone.read(&body), Some(note.clone()));
    assert_eq!(Phone::new("x").read(&body), None);
    assert_eq!(phone.read(&body[..20]), None);
    assert_eq!(headers["content-encoding"], "aes128gcm");
    assert_eq!(headers["ttl"], "86400");
    assert_eq!(headers["urgency"], "normal");
    let topic = headers["topic"].to_str().unwrap();
    assert_eq!(topic.len(), 32);
    assert!(
        topic
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_".contains(c))
    );

    // Each message has its own salt and key.
    let urgent = Note {
        tag: None,
        worth: Duration::from_secs(60),
        urgent: true,
        ..note
    };
    push.send(&phone.device(), &urgent).await;
    let (headers, again) = service.got.recv().await.unwrap();
    assert_ne!(body[..16], again[..16]);
    assert_ne!(body[21..86], again[21..86]);
    assert_eq!(headers["ttl"], "60");
    assert_eq!(headers["urgency"], "high");
    assert!(!headers.contains_key("topic"));
}

/// What a service checks (RFC 8292).
#[tokio::test]
async fn a_message_is_signed_with_the_key_that_the_page_has() {
    let mut service = service(201, None, "").await;
    let push = push(&service.origin);
    let phone = Phone::new(&format!("{}/send/1", service.origin));
    push.send(&phone.device(), &Note::new("t", "x")).await;
    let (headers, _) = service.got.recv().await.unwrap();
    let signed = headers["authorization"].to_str().unwrap();
    let (token, key) = signed
        .strip_prefix("vapid t=")
        .unwrap()
        .split_once(", k=")
        .unwrap();
    assert_eq!(key, push.public());
    let (said, signature) = token.rsplit_once('.').unwrap();
    let key = VerifyingKey::from_sec1_bytes(&plain(key)).unwrap();
    let signature = Signature::from_slice(&plain(signature)).unwrap();
    key.verify(said.as_bytes(), &signature).unwrap();
    let (head, claims) = said.split_once('.').unwrap();
    assert_eq!(plain(head), br#"{"typ":"JWT","alg":"ES256"}"#);
    let claims: serde_json::Value = serde_json::from_slice(&plain(claims)).unwrap();
    assert_eq!(claims["aud"], service.origin);
    assert_eq!(claims["sub"], CONTACT);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let left = claims["exp"].as_u64().unwrap() - now;
    assert!((43_000..=43_200).contains(&left), "{left}");
}

#[tokio::test]
async fn what_the_answers_mean() {
    let minute = Some(Duration::from_secs(60));
    for (status, after, says, meant) in [
        (200, None, "", Sent::Sent),
        (202, None, "", Sent::Sent),
        (404, None, "", Sent::Gone),
        (410, None, "", Sent::Gone),
        (429, Some("60"), "", Sent::Later(minute)),
        // Microsoft's, for one that sends too many.
        (406, Some("60"), "", Sent::Later(minute)),
        (500, None, "", Sent::Later(None)),
        (503, Some("tomorrow"), "", Sent::Later(None)),
        (
            403,
            None,
            "another key\n",
            Sent::Refused("403 Forbidden another key".into()),
        ),
        (413, None, "", Sent::Refused("413 Payload Too Large".into())),
        // It is not followed.
        (
            307,
            None,
            "",
            Sent::Refused("307 Temporary Redirect".into()),
        ),
    ] {
        let mut service = service(status, after, says).await;
        let phone = Phone::new(&format!("{}/send/1", service.origin));
        let sent = push(&service.origin)
            .send(&phone.device(), &Note::new("t", "x"))
            .await;
        assert_eq!(sent, meant, "{status}");
        service.got.recv().await.unwrap();
        assert!(service.got.try_recv().is_err(), "{status}: sent twice");
    }
}

#[tokio::test]
async fn a_long_refusal_is_cut() {
    let long: &'static str = "ž".repeat(1000).leak();
    let service = service(400, None, long).await;
    let phone = Phone::new(&service.origin);
    let sent = push(&service.origin)
        .send(&phone.device(), &Note::new("t", "x"))
        .await;
    let Sent::Refused(why) = sent else {
        panic!("{sent:?}");
    };
    assert_eq!(why.matches('ž').count(), 300);
}

#[tokio::test]
async fn a_service_that_is_not_there_or_says_nothing_is_tried_later() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let phone = Phone::new(&origin);
    let push = push(&origin);
    let begun = Instant::now();
    assert_eq!(
        push.send(&phone.device(), &Note::new("t", "x")).await,
        Sent::Later(None)
    );
    let took = begun.elapsed();
    assert!((9..13).contains(&took.as_secs()), "{took:?}");
    drop(listener);
    assert_eq!(
        push.send(&phone.device(), &Note::new("t", "x")).await,
        Sent::Later(None)
    );
}

/// The server sends to the address, so nobody may lead it into the network it stands in.
#[tokio::test]
async fn only_the_services_of_the_browsers_are_sent_to() {
    let push = Push::new(key(), CONTACT).unwrap();
    let at = |endpoint: &str| Phone::new(endpoint).device();
    for good in [
        "https://fcm.googleapis.com/fcm/send/abc:def",
        "https://jmt17.google.com/fcm/send/abc",
        "https://updates.push.services.mozilla.com/wpush/v2/abc",
        "https://wns2-db5p.notify.windows.com/w/?token=abc",
        "https://web.push.apple.com/abc",
    ] {
        assert_eq!(push.knows(&at(good)), Ok(()), "{good}");
    }
    let of = |length: usize| format!("{:a<length$}", "https://web.push.apple.com/");
    assert_eq!(push.knows(&at(&of(2000))), Ok(()));
    let long = of(2001);
    for bad in [
        "http://fcm.googleapis.com/fcm/send/abc",
        "https://fcm.googleapis.com:8443/fcm/send/abc",
        "https://fcm.googleapis.com.example.org/",
        "https://fcm.googleapis.com@example.org/",
        "https://evilfcm.googleapis.com/",
        "https://evilpush.apple.com/",
        "https://push.apple.com/",
        "https://127.0.0.1/",
        "http://127.0.0.1:4000/",
        "file:///etc/passwd",
        "data:,",
        "",
        &long,
    ] {
        assert_eq!(push.knows(&at(bad)), Err(Unfit::Address), "{bad}");
    }
    // Also one that was kept before somebody looked.
    let sent = push
        .send(&at("http://127.0.0.1:4000/"), &Note::new("t", "x"))
        .await;
    assert_eq!(sent, Sent::Refused(Unfit::Address.to_string()));
}

#[tokio::test]
async fn keys_that_are_none_harm_nobody() {
    let push = Push::new(key(), CONTACT).unwrap();
    let good = Phone::new("https://web.push.apple.com/abc").device();
    push.knows(&good).unwrap();
    let with = |p256dh: &str, auth: &str| {
        let mut device = good.clone();
        device.keys.p256dh = p256dh.into();
        device.keys.auth = auth.into();
        device
    };
    let filled = with(
        &format!("{}=", good.keys.p256dh),
        &format!("{}==", good.keys.auth),
    );
    assert_eq!(push.knows(&filled), Ok(()));
    // The RFC's point, in the short way of writing it: it is one, but no browser sends it.
    let short = "AiVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcx";
    let none = format!("B{}", "A".repeat(86));
    for bad in [
        with("", ""),
        with(&good.keys.p256dh, ""),
        with(&good.keys.p256dh, "AAAA"),
        with("not a key", &good.keys.auth),
        with(&good.keys.auth, &good.keys.auth),
        with(short, &good.keys.auth),
        with(&none, &good.keys.auth),
    ] {
        assert_eq!(push.knows(&bad), Err(Unfit::Keys));
        let sent = push.send(&bad, &Note::new("t", "x")).await;
        assert_eq!(sent, Sent::Refused(Unfit::Keys.to_string()));
    }
}

#[tokio::test]
async fn a_title_that_is_too_long_is_said() {
    let phone = Phone::new("https://web.push.apple.com/abc");
    let push = Push::new(key(), CONTACT).unwrap();
    let sent = push
        .send(&phone.device(), &Note::new("t".repeat(5000), ""))
        .await;
    assert!(matches!(sent, Sent::Refused(why) if why.contains("too long")));
}

#[test]
fn a_contact_that_apple_refuses_is_none() {
    for good in ["https://page.example.org", "mailto:admin@example.org"] {
        assert!(Push::new(key(), good).is_ok(), "{good}");
    }
    for bad in [
        "",
        "admin@example.org",
        "mailto:",
        "mailto: a@example.org",
        "mailto:<a@example.org>",
    ] {
        let none = Push::new(key(), bad).err();
        assert!(matches!(none, Some(PushError::Contact)), "{bad}");
    }
}

#[test]
fn a_key_is_made_once_and_never_thrown_away() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("data").join("push.key");
    let made = Key::open(&file).unwrap().public();
    assert_eq!(made.len(), 87);
    assert_eq!(Key::open(&file).unwrap().public(), made);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    for broken in [&b"half a k"[..], b"", b"\xff\xfe"] {
        std::fs::write(&file, broken).unwrap();
        assert!(matches!(Key::open(&file), Err(KeyError::NotAKey)));
        assert_eq!(std::fs::read(&file).unwrap(), broken);
    }
    assert!(matches!(Key::open(folder.path()), Err(KeyError::File(_))));
}

/// The sender's key in the example of RFC 8291.
/// The name is one that Linux takes, and the one beside it, where the key is written first, is longer.
#[cfg(unix)]
#[test]
fn why_a_key_was_not_written_is_said() {
    let folder = tempfile::tempdir().unwrap();
    let Err(KeyError::File(why)) = Key::open(&folder.path().join("k".repeat(250))) else {
        panic!("it was written");
    };
    assert_eq!(why.kind(), std::io::ErrorKind::InvalidFilename);
}

#[test]
fn a_key_that_exists_is_read() {
    let public =
        "BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8";
    for written in [
        "yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw",
        " yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw=\n",
    ] {
        assert_eq!(Key::read(written).unwrap().public(), public);
    }
    // 31 bytes, 16 bytes, no base64url, and a number that is no key.
    let zero = "A".repeat(43);
    for bad in [
        "A".repeat(42).as_str(),
        "AAAAAAAAAAAAAAAAAAAAAA",
        "no key",
        &zero,
    ] {
        assert!(matches!(Key::read(bad), Err(KeyError::NotAKey)), "{bad}");
    }
}

/// A browser writes more into it than is needed, and a log gets nothing of it.
#[test]
fn a_device_as_a_browser_writes_it() {
    let text = r#"{"endpoint":"https://web.push.apple.com/abc","expirationTime":null,"keys":{"p256dh":"B","auth":"c"}}"#;
    let device: Device = serde_json::from_str(text).unwrap();
    assert_eq!(device.endpoint, "https://web.push.apple.com/abc");
    assert_eq!(
        format!("{device:?} {:?}", device.keys),
        "Device(..) Keys(..)"
    );
}

#[test]
fn programs_that_begin_together_have_the_same_key() {
    for _ in 0..50 {
        let folder = tempfile::tempdir().unwrap();
        let file = &folder.path().join("push.key");
        let begin = &std::sync::Barrier::new(8);
        let keys: Vec<String> = std::thread::scope(|scope| {
            let programs = [(); 8].map(|()| {
                scope.spawn(|| {
                    begin.wait();
                    Key::open(file).unwrap().public()
                })
            });
            programs.map(|program| program.join().unwrap()).into()
        });
        assert!(keys.iter().all(|key| *key == keys[0]), "{keys:?}");
        assert_eq!(Key::open(file).unwrap().public(), keys[0]);
        // Nothing is left beside it.
        assert_eq!(folder.path().read_dir().unwrap().count(), 1);
    }
}
