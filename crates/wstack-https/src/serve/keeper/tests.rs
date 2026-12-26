use super::*;
use crate::serve::acme::tests::Bench as Site;
use crate::serve::testing::{DAY, NAME, NO_TOKEN, good_for, now, token};
use std::sync::Mutex;

const HALF_A_DAY: Duration = Duration::from_secs(43_200);
const FIVE_MINUTES: Duration = Duration::from_secs(300);

/// Whoever keeps the certificate, and what comes of it.
struct Bench {
    site: Site,
    shown: Arc<Shown>,
    told: Arc<Mutex<Https>>,
}

impl Bench {
    async fn new(name: &str) -> Bench {
        let site = Site::new(name).await;
        site.store.keep_token(&token()).unwrap();
        Bench {
            site,
            shown: Arc::default(),
            told: Arc::default(),
        }
    }

    fn state(&self) -> Arc<State<impl Fn(Https) + use<>>> {
        let told = self.told.clone();
        Arc::new(State::new(NAME, move |https| *told.lock().unwrap() = https))
    }

    fn keeper<T: Fn(Https)>(&self, state: &Arc<State<T>>) -> Keeper<T> {
        let (acme, store) = (self.site.acme(), self.site.store.clone());
        Keeper::new(
            acme,
            store,
            NAME.into(),
            NO_TOKEN.into(),
            self.shown.clone(),
            state.clone(),
        )
    }

    fn error(&self) -> Option<String> {
        self.told.lock().unwrap().error.clone()
    }

    /// For how many days the certificate is good that whoever connects gets. The status says the
    /// same.
    fn days(&self) -> Option<u64> {
        let shown = self.shown.now();
        let until = shown.map(|shown| {
            let (_, read) = x509_parser::parse_x509_certificate(&shown.cert[0]).unwrap();
            u64::try_from(read.validity().not_after.timestamp()).unwrap()
        });
        assert_eq!(self.told.lock().unwrap().until, until);
        Some((until? - now()).div_ceil(DAY))
    }

    /// For how many days the certificate in the file is good.
    fn kept(&self) -> Option<u64> {
        let kept = self.site.store.certificate(NAME).unwrap()?;
        Some((kept.until - now()).div_ceil(DAY))
    }

    fn orders(&self) -> usize {
        self.site.authority.asked("new-order")
    }
}

#[tokio::test]
async fn the_first_certificate_is_asked_for_shown_and_kept() {
    let bench = Bench::new("first").await;
    let state = bench.state();
    let mut keeper = bench.keeper(&state);
    keeper.begin().await;
    assert_eq!((bench.days(), bench.error()), (None, None));
    assert_eq!(keeper.look().await, HALF_A_DAY);
    assert_eq!((bench.days(), bench.kept()), (Some(90), Some(90)));
    assert_eq!(bench.error(), None);
    // It is good for long: nobody is asked again, not even after a restart.
    assert_eq!(keeper.look().await, HALF_A_DAY);
    let state = bench.state();
    let mut keeper = bench.keeper(&state);
    keeper.begin().await;
    assert_eq!(bench.days(), Some(90));
    assert_eq!(keeper.look().await, HALF_A_DAY);
    assert_eq!(bench.orders(), 1);
}

#[tokio::test]
async fn an_old_certificate_is_shown_until_a_new_one_is_there() {
    let bench = Bench::new("old").await;
    bench.site.store.keep_certificate(&good_for(10)).unwrap();
    bench.site.authority.get().strict = true;
    let state = bench.state();
    let mut keeper = bench.keeper(&state);
    keeper.begin().await;
    for wait in [60, 120, 240] {
        assert_eq!(keeper.look().await, Duration::from_secs(wait));
        let error = bench.error().unwrap();
        assert!(error.starts_with("Let's Encrypt, the proof: "), "{error}");
        assert_eq!((bench.days(), bench.kept()), (Some(10), Some(10)));
    }
    bench.site.authority.get().strict = false;
    assert_eq!(keeper.look().await, HALF_A_DAY);
    assert_eq!((bench.days(), bench.kept()), (Some(90), Some(90)));
    assert_eq!(bench.error(), None);
    // The next failure is a first one again.
    keeper.now = Some(good_for(10));
    bench.site.zone.zone().broken = Some("Internal error");
    assert_eq!(keeper.look().await, FIRST);
}

#[tokio::test]
async fn without_a_token_nobody_is_asked_until_there_is_one() {
    let bench = Bench::new("token").await;
    let token_file = bench.site.root.0.join("tls/cloudflare-token.sealed");
    std::fs::remove_file(&token_file).unwrap();
    let state = bench.state();
    let mut keeper = bench.keeper(&state);
    for _ in 0..2 {
        assert_eq!(keeper.look().await, FIVE_MINUTES);
        assert_eq!(bench.error().as_deref(), Some(NO_TOKEN));
    }
    // One that cannot be read is no reason to wait longer.
    std::fs::create_dir(&token_file).unwrap();
    assert_eq!(keeper.look().await, FIVE_MINUTES);
    let error = bench.error().unwrap();
    assert!(error.contains("cloudflare-token.sealed: "), "{error}");
    assert_eq!(bench.site.zone.asked(""), 0);
    std::fs::remove_dir(&token_file).unwrap();
    bench.site.store.keep_token(&token()).unwrap();
    assert_eq!(keeper.look().await, HALF_A_DAY);
    assert_eq!((bench.days(), bench.error()), (Some(90), None));
}

#[tokio::test]
async fn nobody_is_asked_for_a_certificate_that_could_not_be_kept() {
    let bench = Bench::new("no-place").await;
    let file = bench.site.root.0.join("tls/certificate.sealed");
    std::fs::create_dir(&file).unwrap();
    let state = bench.state();
    let mut keeper = bench.keeper(&state);
    keeper.begin().await;
    for wait in [60, 120] {
        assert_eq!(keeper.look().await, Duration::from_secs(wait));
        assert!(bench.error().unwrap().contains("certificate.sealed: "));
    }
    assert_eq!((bench.days(), bench.orders()), (None, 0));
    std::fs::remove_dir(&file).unwrap();
    assert_eq!(keeper.look().await, HALF_A_DAY);
    assert_eq!((bench.kept(), bench.error()), (Some(90), None));
}

#[tokio::test]
async fn a_certificate_that_is_not_written_yet_is_shown_and_not_asked_for_again() {
    let bench = Bench::new("unwritten").await;
    let file = bench.site.root.0.join("tls/certificate.sealed");
    // It could still be written before Let's Encrypt was asked.
    let taken = file.clone();
    let happens = move || std::fs::create_dir(taken).unwrap();
    bench.site.authority.get().meanwhile = Some(Box::new(happens));
    let state = bench.state();
    let mut keeper = bench.keeper(&state);
    for wait in [60, 120] {
        assert_eq!(keeper.look().await, Duration::from_secs(wait));
        assert!(bench.error().unwrap().contains("certificate.sealed: "));
        assert_eq!((bench.days(), bench.orders()), (Some(90), 1));
    }
    std::fs::remove_dir(&file).unwrap();
    assert_eq!(keeper.look().await, HALF_A_DAY);
    assert_eq!((bench.kept(), bench.error()), (Some(90), None));
    assert_eq!(bench.orders(), 1);
    // Unless it is too old by then.
    keeper.show(good_for(10));
    keeper.unwritten = true;
    assert_eq!(keeper.look().await, HALF_A_DAY);
    assert_eq!((bench.days(), bench.kept()), (Some(90), Some(90)));
    assert_eq!(bench.orders(), 2);
}

#[tokio::test]
async fn an_error_goes_when_the_certificate_is_good_after_all() {
    let bench = Bench::new("clock").await;
    bench.site.zone.zone().broken = Some("Internal error");
    let state = bench.state();
    let mut keeper = bench.keeper(&state);
    keeper.show(good_for(10));
    assert_eq!(keeper.look().await, FIRST);
    assert!(bench.error().is_some());
    // As if the clock had been two months ahead until now.
    keeper.show(good_for(70));
    assert_eq!(keeper.look().await, HALF_A_DAY);
    assert_eq!(bench.error(), None);
    keeper.show(good_for(10));
    assert_eq!(keeper.look().await, FIRST, "it is a first failure again");
}

#[tokio::test]
async fn a_panic_is_a_failed_attempt() {
    let number = 7;
    let ended: Result<(), _> = caught(async { panic!("nobody knows why") }).await;
    assert_eq!(
        ended.unwrap_err(),
        "the attempt has panicked: nobody knows why"
    );
    let ended: Result<(), _> = caught(async { panic!("nobody has {number}") }).await;
    assert_eq!(ended.unwrap_err(), "the attempt has panicked: nobody has 7");
    let ended: Result<(), _> = caught(async { std::panic::panic_any(number) }).await;
    assert!(ended.unwrap_err().ends_with("it does not say why"));
    assert_eq!(caught(async { Ok(number) }).await, Ok(7));
}

#[tokio::test]
async fn an_application_that_panics_when_it_is_told_has_its_certificate_all_the_same() {
    let bench = Bench::new("panic").await;
    let state = Arc::new(State::new(NAME, |_: Https| panic!("nobody knows why")));
    let mut keeper = bench.keeper(&state);
    keeper.begin().await;
    assert_eq!(keeper.look().await, HALF_A_DAY);
    assert_eq!(bench.kept(), Some(90));
}

#[tokio::test]
async fn it_ends_with_whoever_wanted_it() {
    let bench = Bench::new("ends").await;
    let keeper = bench.keeper(&bench.state());
    let (here, gone) = oneshot::channel();
    let thread = std::thread::spawn(move || keeper.run(gone));
    // The file is empty for a moment while it is tried whether it can be written.
    let is_kept = || {
        let kept = bench.site.store.certificate(NAME);
        kept.is_ok_and(|kept| kept.is_some())
    };
    let begun = std::time::Instant::now();
    while !is_kept() {
        assert!(begun.elapsed() < FIRST / 2, "it asks for none");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(!thread.is_finished(), "it waits for the next one");
    drop(here);
    let ended = tokio::task::spawn_blocking(move || thread.join());
    ended.await.unwrap().unwrap();
}

#[tokio::test]
async fn an_authority_that_never_answers_is_not_waited_for_without_an_end() {
    let mut bench = Bench::new("silent").await;
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    bench.site.directory = format!("http://{}", silent.local_addr().unwrap());
    let state = bench.state();
    let mut keeper = bench.keeper(&state);
    // The clock runs only from the moment when Let's Encrypt is asked: nothing but that is slow.
    let asked = async {
        let connection = silent.accept().await.unwrap();
        tokio::time::pause();
        std::future::pending::<()>().await;
        drop(connection);
    };
    let begun = tokio::time::Instant::now();
    let rest = tokio::select! {
        rest = keeper.look() => rest,
        () = asked => unreachable!(),
    };
    assert_eq!(rest, FIRST);
    assert_eq!(bench.error().as_deref(), Some("the attempt took too long"));
    let minutes = begun.elapsed().as_secs() / 60;
    assert_eq!(minutes, 30);
}

#[tokio::test]
async fn one_that_is_good_for_long_is_left_alone() {
    let bench = Bench::new("long").await;
    let kept = good_for(40);
    bench.site.store.keep_certificate(&kept).unwrap();
    let state = bench.state();
    let mut keeper = bench.keeper(&state);
    keeper.begin().await;
    assert_eq!(bench.told.lock().unwrap().until, Some(kept.until));
    assert_eq!(keeper.look().await, HALF_A_DAY);
    assert_eq!((bench.days(), bench.kept()), (Some(40), Some(40)));
    assert_eq!(bench.orders(), 0);
}

#[tokio::test]
async fn it_is_renewed_when_the_authority_wants_it() {
    let bench = Bench::new("wants").await;
    let state = bench.state();
    let mut keeper = bench.keeper(&state);
    assert_eq!(keeper.look().await, HALF_A_DAY);
    // It does not know, wants it later, or does not answer: the certificate is good for long.
    for renews in [None, Some((now() + DAY, now() + 2 * DAY))] {
        bench.site.authority.get().renews = renews;
        assert_eq!(keeper.look().await, HALF_A_DAY);
        assert_eq!(bench.orders(), 1);
    }
    assert_eq!(bench.site.authority.asked("renewal"), 2);
    bench.site.authority.get().renews = Some((now() - 2 * DAY, now() - DAY));
    assert_eq!(keeper.look().await, HALF_A_DAY);
    assert_eq!((bench.orders(), bench.error()), (2, None));
}

#[tokio::test]
async fn one_that_old_devices_would_not_trust_waits_for_the_end_of_the_other() {
    let mut bench = Bench::new("waits").await;
    let trust = bench.site.authority.get().trust.clone();
    bench.site.store = bench.site.store.clone().only_from(&trust);
    bench.site.authority.get().lasts = 20 * DAY;
    let state = bench.state();
    let mut keeper = bench.keeper(&state);
    assert_eq!(keeper.look().await, HALF_A_DAY);
    assert_eq!((bench.days(), bench.error()), (Some(20), None));

    // As if it were old.
    keeper.now.as_mut().unwrap().from = now() - 70 * DAY;
    bench.site.authority.get().change();
    bench.site.authority.get().lasts = 90 * DAY;
    let waits = "a new certificate waits until this one ends, because of old devices: ";
    for _ in 0..2 {
        assert_eq!(keeper.look().await, HALF_A_DAY);
        assert_eq!((bench.days(), bench.kept()), (Some(20), Some(20)));
        assert!(bench.error().unwrap().starts_with(waits));
        assert_eq!(bench.orders(), 2, "it is not asked for each time");
    }

    // The same after a restart, and nobody needs a token for that.
    let token_file = bench.site.root.0.join("tls/cloudflare-token.sealed");
    std::fs::remove_file(&token_file).unwrap();
    let state = bench.state();
    let mut keeper = bench.keeper(&state);
    keeper.begin().await;
    assert_eq!(keeper.look().await, HALF_A_DAY);
    assert_eq!((bench.days(), bench.orders()), (Some(20), 2));
    assert!(bench.error().unwrap().starts_with(waits));
    bench.site.store.keep_token(&token()).unwrap();

    // It takes over an hour before the end, and not a moment earlier.
    let until = keeper.now.as_ref().unwrap().until;
    keeper.now.as_mut().unwrap().until = now() + 3_600 + 100;
    let rest = keeper.look().await.as_secs();
    assert!((90..=100).contains(&rest), "{rest}");
    keeper.now.as_mut().unwrap().until = now() + 3_600;
    assert_eq!(keeper.look().await, HALF_A_DAY);
    assert_eq!((bench.days(), bench.orders()), (Some(90), 2));
    let error = bench.error().unwrap();
    let distrust = "old devices do not trust the certificate: ";
    assert!(error.starts_with(distrust), "{error}");
    assert_eq!(bench.kept(), Some(20), "the clock may be wrong");

    // A week later another one is asked for, and that one is good.
    keeper.now.as_mut().unwrap().until = until;
    keeper.waiting.as_mut().unwrap().from = now() - 7 * DAY + 100;
    assert_eq!(keeper.look().await, HALF_A_DAY);
    assert_eq!((bench.days(), bench.orders()), (Some(20), 2));
    keeper.waiting.as_mut().unwrap().from = now() - 7 * DAY;
    let trust = bench.site.authority.get().trust.clone();
    keeper.store = keeper.store.only_from(&trust);
    keeper.now = Some(good_for(20));
    assert_eq!(keeper.look().await, HALF_A_DAY);
    assert_eq!((bench.days(), bench.kept()), (Some(90), Some(90)));
    assert_eq!((bench.orders(), bench.error()), (3, None));
    assert!(bench.site.store.waiting(NAME).unwrap().is_none());
}

#[tokio::test]
async fn one_that_old_devices_would_not_trust_is_better_than_none() {
    let mut bench = Bench::new("distrust").await;
    let store = bench.site.store.clone();
    bench.site.store = store.clone().for_old_devices();
    let state = bench.state();
    let mut keeper = bench.keeper(&state);
    assert_eq!(keeper.look().await, HALF_A_DAY);
    assert_eq!((bench.days(), bench.kept()), (Some(90), Some(90)));
    let error = bench.error().unwrap();
    assert!(error.starts_with("old devices do not trust the certificate: "));

    // When they do not matter any more, one that waits is shown at once.
    store.keep_waiting(&good_for(60)).unwrap();
    bench.site.store = store;
    let state = bench.state();
    let mut keeper = bench.keeper(&state);
    keeper.begin().await;
    assert_eq!(bench.days(), Some(60));
    assert_eq!(keeper.look().await, HALF_A_DAY);
    assert_eq!((bench.kept(), bench.error()), (Some(60), None));
    assert!(bench.site.store.waiting(NAME).unwrap().is_none());
}

#[test]
fn after_every_failure_it_waits_twice_as_long_up_to_six_hours() {
    let minutes = |failed| pause(failed).as_secs() / 60;
    let waits: Vec<u64> = (1..=11).map(minutes).collect();
    assert_eq!(waits, [1, 2, 4, 8, 16, 32, 64, 128, 256, 360, 360]);
    assert_eq!(minutes(u32::MAX), 360);
}
