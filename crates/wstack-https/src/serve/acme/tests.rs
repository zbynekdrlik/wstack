//! The real client against doubles of Let's Encrypt and Cloudflare.

use super::*;
use crate::serve::testing::authority::Double as Authority;
use crate::serve::testing::cloudflare::{Double as Zone, Record};
use crate::serve::testing::{APP, DAY, Folder, NAME, now, token};

const PLACE: &str = "_acme-challenge.songs.example.org";

/// The proof of an attempt that was cut off.
fn left() -> Record {
    Record {
        name: PLACE.into(),
        content: "old".into(),
        comment: cloudflare::remark(APP),
    }
}

pub struct Bench {
    pub zone: Zone,
    pub authority: Authority,
    pub store: Store,
    pub directory: String,
    cloudflare: String,
    // It is removed last.
    pub root: Folder,
}

impl Bench {
    pub async fn new(name: &str) -> Bench {
        let (cloudflare, zone) = Zone::start().await;
        let (directory, authority) = Authority::start(zone.clone()).await;
        let root = Folder::new(name);
        Bench {
            zone,
            authority,
            store: Store::new(&root.0.join("tls")),
            directory,
            cloudflare,
            root,
        }
    }

    pub fn acme(&self) -> Acme {
        let quick = RetryPolicy::new().initial_delay(Duration::from_millis(5));
        Acme {
            directory: self.directory.clone(),
            cloudflare: self.cloudflare.clone(),
            settles: Duration::ZERO,
            patience: quick.timeout(Duration::from_secs(5)),
            ..Acme::new(NAME, APP, self.store.clone())
        }
    }
}

#[tokio::test]
async fn a_certificate_comes_for_a_proof_that_goes_again() {
    let site = Bench::new("acme").await;
    let acme = site.acme();
    let certificate = acme.order(&token()).await.unwrap();
    assert!((now() + 89 * DAY..=now() + 90 * DAY).contains(&certificate.until));
    assert_eq!(certificate.pem.matches("BEGIN CERTIFICATE").count(), 2);
    assert!(site.zone.zone().records.is_empty());
    assert_eq!(site.zone.asked("POST /zones/zone-1/dns_records"), 1);

    // It is kept, and the same account asks again, also after a restart: its proof still counts.
    site.store.keep_certificate(&certificate).unwrap();
    let next = site.acme().order(&token()).await.unwrap();
    assert_ne!(next.pem, certificate.pem);
    assert_eq!(site.authority.asked("new-account"), 1);
    assert_eq!(site.authority.asked("new-order"), 2);
    assert_eq!(site.authority.asked("look"), 1);
    assert_eq!(site.zone.asked("POST /zones/zone-1/dns_records"), 1);
}

/// The request of another computer, and its key.
pub fn foreign(name: &str) -> (Vec<u8>, KeyPair) {
    let key = KeyPair::generate().unwrap();
    (request(name, &key).unwrap(), key)
}

#[tokio::test]
async fn the_request_of_another_computer_is_signed_and_nothing_of_it_is_kept() {
    let site = Bench::new("foreign").await;
    let (csr, key) = foreign(NAME);
    let chain = site.acme().sign(&token(), &csr).await.unwrap();
    assert!(!chain.contains("PRIVATE KEY"));
    assert_eq!(chain.matches("BEGIN CERTIFICATE").count(), 2);
    // It is for that key.
    let whole = format!("{chain}\n{}", key.serialize_pem());
    assert!(Certificate::read(whole, NAME).is_ok());
    assert!(site.zone.zone().records.is_empty());
    assert!(site.store.order().unwrap().is_none());
    assert!(site.store.certificate(NAME).unwrap().is_none());

    // The next one has the same account.
    site.acme().sign(&token(), &foreign(NAME).0).await.unwrap();
    assert_eq!(site.authority.asked("new-account"), 1);
}

#[tokio::test]
async fn a_signing_that_was_dropped_leaves_nothing_for_good() {
    let site = Bench::new("dropped").await;
    let slow = Acme {
        settles: Duration::from_secs(60),
        ..site.acme()
    };
    let (token, (csr, _)) = (token(), foreign(NAME));
    let dropped = async {
        while site.zone.zone().records.is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::select! {
        _ = slow.sign(&token, &csr) => panic!("it did not wait"),
        () = dropped => {}
    }
    assert_eq!(site.zone.zone().records.len(), 1);
    site.acme().sign(&token, &csr).await.unwrap();
    assert!(site.zone.zone().records.is_empty());
}

#[tokio::test]
async fn a_certificate_that_was_given_is_fetched_and_not_asked_for_again() {
    type Fault = fn(&mut crate::serve::testing::authority::Authority);
    let faults: [(&str, Fault); 3] = [
        ("deaf-finish", |authority| authority.deaf = Some("finish")),
        ("lost-finish", |authority| authority.lost = Some("finish")),
        ("deaf-fetch", |authority| {
            authority.deaf = Some("certificate")
        }),
    ];
    for (name, fault) in faults {
        let site = Bench::new(name).await;
        fault(&mut site.authority.get());
        let error = site.acme().order(&token()).await.unwrap_err();
        assert!(error.contains("it is "), "{error}");
        // Nobody else can fail for it either.
        site.zone.zone().broken = Some("Internal error");
        let given = site.acme().order(&token()).await.expect(name);
        assert_eq!(site.authority.asked("new-order"), 1);
        // It is there until it is kept.
        let again = site.acme().order(&token()).await.unwrap();
        assert_eq!(again.pem, given.pem);
        site.store.keep_certificate(&given).unwrap();
        site.zone.zone().broken = None;
        let next = site.acme().order(&token()).await.unwrap();
        assert_ne!(next.pem, given.pem);
        assert_eq!(site.authority.asked("new-order"), 2);
    }
}

#[tokio::test]
async fn an_order_that_is_worth_nothing_makes_room_for_a_new_one() {
    for forgetful in [true, false] {
        let site = Bench::new(if forgetful { "forgotten" } else { "invalid" }).await;
        site.authority.get().deaf = Some("finish");
        site.acme().order(&token()).await.unwrap_err();
        site.authority.get().forgetful = forgetful;
        if !forgetful {
            site.authority.get().spoil();
        }
        let error = site.acme().order(&token()).await.unwrap_err();
        assert!(
            error.starts_with("Let's Encrypt, the certificate"),
            "{error}"
        );
        site.authority.get().forgetful = false;
        assert_eq!(site.authority.asked("new-order"), 1);
        site.acme().order(&token()).await.unwrap();
        assert_eq!(site.authority.asked("new-order"), 2);
    }
}

#[tokio::test]
async fn an_order_that_fails_when_it_is_finalized_is_forgotten_at_once() {
    let site = Bench::new("spoiled").await;
    let authority = site.authority.clone();
    site.authority.get().lost = Some("finish");
    site.authority.get().spoils = true;
    site.acme().order(&token()).await.unwrap_err();
    authority.get().spoils = false;
    site.acme().order(&token()).await.unwrap();
    assert_eq!(site.authority.asked("new-order"), 2);
}

#[tokio::test]
async fn an_order_is_not_waited_for_when_it_is_old_or_of_another_name() {
    let hour = 60 * 60;
    let other = "other.example.org";
    for (number, name, age, orders, finished) in [
        // Within the first hour it is only slow.
        (0, NAME, hour - 60, 1, 2),
        // After it the order is tried once more, and then it is given up.
        (1, NAME, hour, 2, 3),
        (2, NAME, 7 * 24 * hour - 60, 2, 3),
        (3, NAME, 7 * 24 * hour, 2, 2),
        (4, other, 0, 2, 2),
    ] {
        let site = Bench::new(&format!("age-{number}")).await;
        site.authority.get().deaf = Some("finish");
        site.acme().order(&token()).await.unwrap_err();
        let mut ordered = site.store.order().unwrap().unwrap();
        (ordered.name, ordered.made) = (name.into(), now() - age);
        site.store.keep_order(&ordered).unwrap();
        site.authority.get().deaf = Some("certificate");
        assert!(site.acme().order(&token()).await.is_err());
        site.acme().order(&token()).await.unwrap();
        assert_eq!(site.authority.asked("new-order"), orders, "{number}");
        assert_eq!(site.authority.asked("finish"), finished, "{number}");
    }
    assert!(is_over(OrderStatus::Processing, HANGS));
    assert!(!is_over(OrderStatus::Processing, HANGS - 1));
    assert!(is_over(OrderStatus::Invalid, 0));
}

#[tokio::test]
async fn what_was_ordered_and_cannot_be_read_makes_room() {
    let site = Bench::new("order-unreadable").await;
    site.store.keep_token(&token()).unwrap();
    let file = site.root.0.join("tls/order.sealed");
    crate::serve::sealed::write(&file, b"{").unwrap();
    site.acme().order(&token()).await.unwrap();
    assert_eq!(site.authority.asked("new-order"), 1);
}

#[tokio::test]
async fn nothing_is_asked_for_that_could_not_be_fetched_later() {
    let site = Bench::new("order-unkept").await;
    std::fs::create_dir_all(site.root.0.join("tls/order.sealed")).unwrap();
    let error = site.acme().order(&token()).await.unwrap_err();
    assert!(error.contains("order.sealed: "), "{error}");
    assert_eq!(site.authority.asked("finish"), 0);
}

#[tokio::test]
async fn a_proof_that_was_left_behind_goes_first_and_those_of_others_stay() {
    let site = Bench::new("left").await;
    let foreign = Record {
        comment: "certbot".into(),
        ..left()
    };
    for (id, record) in [("ours", left()), ("foreign", foreign)] {
        site.zone.zone().records.insert(id.into(), record);
    }
    site.acme().order(&token()).await.unwrap();
    let left: Vec<String> = site.zone.zone().records.keys().cloned().collect();
    assert_eq!(left, ["foreign"]);
}

#[tokio::test]
async fn a_proof_that_is_not_believed_goes_too() {
    let site = Bench::new("strict").await;
    site.authority.get().strict = true;
    let error = site.acme().order(&token()).await.unwrap_err();
    let why = "Let's Encrypt, the proof: API error: no such record ";
    assert!(error.starts_with(why), "{error}");
    assert_eq!(site.zone.asked("POST /zones/zone-1/dns_records"), 1);
    assert!(site.zone.zone().records.is_empty());
    assert_eq!(site.authority.asked("finish"), 0);
}

#[tokio::test]
async fn the_reason_of_a_refusal_is_not_waited_for_without_an_end() {
    let site = Bench::new("silent-why").await;
    site.authority.get().strict = true;
    site.authority.get().silent = true;
    let (acme, token) = (site.acme(), token());
    // The clock jumps ahead from the moment when it is asked for the reason.
    let asked = async {
        while site.authority.asked("proof") < 2 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        tokio::time::pause();
        std::future::pending::<()>().await;
    };
    let begun = tokio::time::Instant::now();
    let error = tokio::select! {
        made = acme.order(&token) => made.unwrap_err(),
        () = asked => unreachable!(),
    };
    assert_eq!(error, "Let's Encrypt, the proof: the order is Invalid");
    assert!(begun.elapsed() < Duration::from_secs(60));
}

#[test]
fn what_lets_encrypt_says_is_told_with_what_it_was_asked_for() {
    let error = instant_acme::Error::Str("nobody is there");
    let text = told("a new account", &error);
    assert!(text.starts_with("Let's Encrypt, a new account: "), "{text}");
    assert!(text.ends_with("nobody is there"), "{text}");
}

#[tokio::test]
async fn an_authority_that_does_not_look_in_time_is_told_so() {
    let site = Bench::new("late").await;
    let mut acme = site.acme();
    acme.patience = RetryPolicy::new().timeout(Duration::ZERO);
    let error = acme.order(&token()).await.unwrap_err();
    assert!(error.starts_with("Let's Encrypt, the proof: "), "{error}");
    assert!(error.to_lowercase().contains("timed out"), "{error}");
}

#[tokio::test]
async fn a_proof_that_cannot_be_removed_costs_no_certificate() {
    let site = Bench::new("sticky").await;
    site.zone.zone().records.insert("ours".into(), left());
    site.zone.zone().sticky = true;
    site.acme().order(&token()).await.unwrap();
    assert_eq!(site.zone.asked("DELETE"), 2, "the old one and the new one");
    assert_eq!(site.zone.zone().records.len(), 2);
}

#[tokio::test]
async fn nothing_is_asked_of_lets_encrypt_while_cloudflare_refuses() {
    let site = Bench::new("refused").await;
    site.zone.zone().broken = Some("Internal error");
    let error = site.acme().order(&token()).await.unwrap_err();
    assert!(error.ends_with("Internal error"), "{error}");
    assert!(site.authority.get().asked.is_empty());
}

#[tokio::test]
async fn an_account_that_cannot_be_read_is_made_anew() {
    let site = Bench::new("account").await;
    let file = site.root.0.join("tls/account.sealed");
    std::fs::create_dir(site.root.0.join("tls")).unwrap();
    // No text at all, as for one that another user has sealed, and a text that is no account.
    for (made, wrong) in [(1, &[0xff][..]), (2, b"{no JSON")] {
        crate::serve::sealed::write(&file, wrong).unwrap();
        for _ in 0..2 {
            site.acme().order(&token()).await.unwrap();
            assert_eq!(site.authority.asked("new-account"), made);
        }
    }
    // One that cannot be kept either is enough for one certificate.
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    site.acme().order(&token()).await.unwrap();
    assert_eq!(site.authority.asked("new-account"), 3);
}

#[test]
fn outside_of_tests_it_is_the_real_lets_encrypt_and_the_real_cloudflare() {
    let folder = Folder::new("real");
    let acme = Acme::new(NAME, APP, Store::new(&folder.0));
    let addresses = [acme.directory.as_str(), acme.cloudflare.as_str()];
    let real = [
        "https://acme-v02.api.letsencrypt.org/directory",
        "https://api.cloudflare.com/client/v4",
    ];
    assert_eq!(addresses, real);
}
