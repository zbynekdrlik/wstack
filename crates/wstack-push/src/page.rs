//! The page's half: whether this device gets notifications, and turning it on and off.
//!
//! ```no_run
//! # use leptos::prelude::*;
//! # use wstack_push::page::{Bell, Here, Why};
//! # async fn ask() -> Option<String> { None }
//! # async fn keep(_: wstack_push::Device) -> bool { true }
//! # async fn forget(_: String) -> bool { true }
//! # fn page() -> impl IntoView {
//! // The application's own routes: the key of its server, a device to keep, an address to forget.
//! let bell = Bell::new("/sw.js", ask, keep, forget);
//! let says = move || match bell.here().get() {
//!     Here::Looking | Here::Changing => "…",
//!     Here::Cannot(Why::Install) => "Add the page to the home screen first.",
//!     Here::Cannot(Why::Refused) => "The browser was told to refuse them.",
//!     Here::Cannot(Why::Unable) => "This browser cannot.",
//!     Here::Off => "Turn on",
//!     Here::On => "Turn off",
//! };
//! view! { <button on:click=move |_| bell.press()>{says}</button> }
//! # }
//! ```
//!
//! What the browser says is what counts, not the server: of one person one device can be on and
//! another one not.

use crate::Device;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use futures_util::future::{Either, LocalBoxFuture, select};
use futures_util::lock::Mutex;
use gloo_timers::future::TimeoutFuture;
use js_sys::{Function, JSON, Promise, Reflect, Uint8Array};
use leptos::prelude::*;
use leptos::task::spawn_local;
use std::cell::Cell;
use std::pin::pin;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    Event, Notification, NotificationPermission, PushManager, PushSubscription,
    PushSubscriptionOptionsInit, ServiceWorkerRegistration,
};

/// How long a worker may take until it works, and the application's server until it answers. Some
/// never say that it will not be.
const PATIENCE_MS: u32 = 10_000;

/// That somebody has turned this device on. A browser can lose what it agreed with its service, and
/// then the page does it again.
const WANTED: &str = "wstack-push";

/// How it stands with this device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Here {
    /// Not known yet.
    Looking,
    Cannot(Why),
    Off,
    /// It is being turned on or off.
    Changing,
    On,
}

/// Why a device cannot be turned on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// An iPhone or an iPad gives notifications only to a page that was added to the home screen.
    Install,
    /// Somebody has told the browser to refuse them. Only its settings change that.
    Refused,
    /// The browser has none, or not here: it wants HTTPS.
    Unable,
}

impl Why {
    fn of(able: bool, apple: bool, installed: bool, refused: bool) -> Option<Self> {
        match (able, refused) {
            (true, false) => None,
            (true, true) => Some(Self::Refused),
            (false, _) if apple && !installed => Some(Self::Install),
            (false, _) => Some(Self::Unable),
        }
    }
}

/// Who did not do what was asked for last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The browser or the service of its maker.
    Browser,
    /// The application's own server.
    Server,
}

/// The switch of this device. It can be copied into every part of a view.
#[derive(Clone, Copy)]
pub struct Bell {
    here: RwSignal<Here>,
    trouble: RwSignal<Option<Trouble>>,
    does: StoredValue<Does, LocalStorage>,
}

type Ask = dyn Fn() -> LocalBoxFuture<'static, Option<String>>;
type Tell<T> = dyn Fn(T) -> LocalBoxFuture<'static, bool>;

#[derive(Clone)]
struct Does {
    worker: &'static str,
    key: std::rc::Rc<Ask>,
    keep: std::rc::Rc<Tell<Device>>,
    forget: std::rc::Rc<Tell<String>>,
    turns: std::rc::Rc<Turns>,
}

/// Opening, turning on and turning off wait for others, and the next one does not wait for them: what
/// was begun later is what counts. Each has its number.
#[derive(Default)]
struct Turns {
    last: Cell<u32>,
    /// The last one that turned the device off.
    off: Cell<u32>,
    /// Held while the browser makes a subscription, which it does also for a page that is gone.
    making: Mutex<()>,
}

impl Turns {
    fn begin(&self) -> u32 {
        self.last.set(self.last.get() + 1);
        self.last.get()
    }

    /// Whether the device was turned off since.
    fn is_over(&self, turn: u32) -> bool {
        self.off.get() > turn
    }
}

impl Bell {
    /// Looks how it stands. `worker` is the address of the application's service worker, which has
    /// [`WORKER`](crate::WORKER) in it and is registered here.
    ///
    /// The application's server is asked three things: `key`, the public half of its key;
    /// `keep`, to keep a device, which it may have already: a device that is on is told at each
    /// opening, because browsers change it; and `forget`, with the address of a device. Each says
    /// whether the server did it.
    pub fn new<A, K, F>(
        worker: &'static str,
        key: impl Fn() -> A + 'static,
        keep: impl Fn(Device) -> K + 'static,
        forget: impl Fn(String) -> F + 'static,
    ) -> Self
    where
        A: Future<Output = Option<String>> + 'static,
        K: Future<Output = bool> + 'static,
        F: Future<Output = bool> + 'static,
    {
        let does = Does {
            worker,
            key: std::rc::Rc::new(move || Box::pin(key())),
            keep: std::rc::Rc::new(move |device| Box::pin(keep(device))),
            forget: std::rc::Rc::new(move |endpoint| Box::pin(forget(endpoint))),
            turns: std::rc::Rc::default(),
        };
        let bell = Self {
            here: RwSignal::new(Here::Looking),
            trouble: RwSignal::new(None),
            does: StoredValue::new_local(does.clone()),
        };
        spawn_local(async move {
            let turn = does.turns.begin();
            let stands = does.look(turn).await;
            bell.becomes(&does, turn, stands);
        });
        bell
    }

    #[must_use]
    pub fn here(self) -> Signal<Here> {
        self.here.into()
    }

    /// Why the last press or the opening came to nothing, or why the server does not have this
    /// device. The next press takes it away.
    #[must_use]
    pub fn trouble(self) -> Signal<Option<Trouble>> {
        self.trouble.into()
    }

    /// Turns a device on that is off, and off one that is on. It has to be called inside the press
    /// itself: a browser asks the person only then.
    pub fn press(self) {
        let Some(does) = self.does.try_get_value() else {
            return;
        };
        match self.here.get_untracked() {
            Here::Off => {
                // Before anything is waited for.
                let asked = Notification::request_permission();
                let turn = does.turns.begin();
                self.set(Here::Changing, None);
                spawn_local(async move {
                    let stands = does.turn_on(turn, asked).await;
                    self.becomes(&does, turn, stands);
                });
            }
            Here::On => spawn_local(self.leave()),
            Here::Looking | Here::Cannot(_) | Here::Changing => {}
        }
    }

    /// Turns this device off, if it is on. An application does it before somebody logs out, or the
    /// next one at this device reads what is for them. It counts also while the device is being
    /// turned on, and takes some seconds at most when the server does not answer.
    pub async fn leave(self) {
        let Some(does) = self.does.try_get_value() else {
            return;
        };
        let before = self.here.try_get_untracked();
        let turn = does.turns.begin();
        does.turns.off.set(turn);
        self.set(Here::Changing, None);
        let stands = match does.turn_off().await {
            // One that cannot stays so.
            Ok(()) => (cannot().map_or(Here::Off, Here::Cannot), None),
            Err(trouble) => {
                let here = match before {
                    Some(here @ (Here::Off | Here::Cannot(_))) => here,
                    _ => Here::On,
                };
                (here, Some(trouble))
            }
        };
        self.becomes(&does, turn, stands);
    }

    /// What came of it, when nothing was begun after it.
    fn becomes(self, does: &Does, turn: u32, (here, trouble): Stands) {
        if does.turns.last.get() == turn {
            self.set(here, trouble);
        }
    }

    /// The view may be gone by now.
    fn set(self, here: Here, trouble: Option<Trouble>) {
        self.trouble.try_set(trouble);
        self.here.try_set(here);
    }
}

type Stands = (Here, Option<Trouble>);

impl Does {
    async fn look(&self, turn: u32) -> Stands {
        let failed = (Here::Off, Some(Trouble::Browser));
        if let Some(why) = cannot() {
            return (Here::Cannot(why), None);
        }
        let Some(service) = self.service().await else {
            return failed;
        };
        let Ok(there) = there(&service).await else {
            return failed;
        };
        if there.is_none() && !wanted() {
            return (Here::Off, None);
        }
        let key = patient((self.key)()).await.flatten();
        if self.turns.is_over(turn) {
            return (Here::Off, None);
        }
        match (there, key) {
            // It is on, and whether with the right key is seen the next time.
            (Some(_), None) => (Here::On, Some(Trouble::Server)),
            (None, None) => (Here::Off, Some(Trouble::Server)),
            (Some(there), Some(key)) if with(&there, &key) => {
                want(true);
                let told = self.tell(turn, &there).await;
                (Here::On, (!told).then_some(Trouble::Server))
            }
            // The browser would ask the person, and nobody has pressed.
            _ if Notification::permission() != NotificationPermission::Granted => (Here::Off, None),
            // The browser has lost it, or the server has another key now.
            (_, Some(key)) => self.subscribe(turn, &service, &key).await,
        }
    }

    async fn turn_on(&self, turn: u32, asked: Result<Promise, JsValue>) -> Stands {
        let failed = (Here::Off, Some(Trouble::Browser));
        let Ok(asked) = asked else {
            return failed;
        };
        if JsFuture::from(asked).await.is_err() {
            return failed;
        }
        match Notification::permission() {
            NotificationPermission::Granted => {}
            NotificationPermission::Denied => return (Here::Cannot(Why::Refused), None),
            // The question was closed without an answer: it can be asked again.
            _ => return (Here::Off, None),
        }
        let Some(service) = self.service().await else {
            return failed;
        };
        let Some(key) = patient((self.key)()).await.flatten() else {
            return (Here::Off, Some(Trouble::Server));
        };
        self.subscribe(turn, &service, &key).await
    }

    /// Makes a new one, and it counts only when the server has it.
    async fn subscribe(&self, turn: u32, service: &PushManager, key: &str) -> Stands {
        let making = self.turns.making.lock().await;
        if self.turns.is_over(turn) {
            return (Here::Off, None);
        }
        let Ok(new) = subscribe(service, key).await else {
            return (Here::Off, Some(Trouble::Browser));
        };
        // From here on whoever turns it off finds it.
        drop(making);
        let told = self.tell(turn, &new).await;
        if self.turns.is_over(turn) {
            return (Here::Off, None);
        }
        if told {
            want(true);
            return (Here::On, None);
        }
        // Else it would be on at the next opening, which nobody was told.
        let _ = end(&new).await;
        (Here::Off, Some(Trouble::Server))
    }

    async fn turn_off(&self) -> Result<(), Trouble> {
        want(false);
        if cannot().is_some() {
            return Ok(());
        }
        let Some(_making) = patient(self.turns.making.lock()).await else {
            return Err(Trouble::Browser);
        };
        // Without a worker there is none that could be on.
        let Some(service) = self.service().await else {
            return Ok(());
        };
        let there = there(&service).await.map_err(|_| Trouble::Browser)?;
        if let Some(there) = there {
            if end(&there).await.is_err() {
                want(true);
                return Err(Trouble::Browser);
            }
            // A server that does not hear it is told by the service that the device is gone.
            patient((self.forget)(there.endpoint())).await;
        }
        Ok(())
    }

    async fn tell(&self, turn: u32, subscription: &PushSubscription) -> bool {
        let Some(device) = device(subscription) else {
            return false;
        };
        let told = patient((self.keep)(device)).await.unwrap_or_default();
        if self.turns.is_over(turn) {
            // It may have come there after the word to forget it.
            patient((self.forget)(subscription.endpoint())).await;
        }
        told
    }

    /// The browser's end, once the worker works.
    async fn service(&self) -> Option<PushManager> {
        let workers = window().navigator().service_worker();
        let begin = async {
            JsFuture::from(workers.register(self.worker)).await.ok()?;
            let ready = JsFuture::from(workers.ready().ok()?).await.ok()?;
            let ready: ServiceWorkerRegistration = ready.unchecked_into();
            ready.push_manager().ok()
        };
        patient(begin).await.flatten()
    }
}

async fn patient<T>(what: impl Future<Output = T>) -> Option<T> {
    match select(pin!(what), TimeoutFuture::new(PATIENCE_MS)).await {
        Either::Left((done, _)) => Some(done),
        Either::Right(_) => None,
    }
}

fn has(of: &JsValue, name: &str) -> bool {
    Reflect::has(of, &name.into()).unwrap_or(false)
}

fn cannot() -> Option<Why> {
    let window = window();
    let navigator = window.navigator();
    let able = has(&window, "PushManager")
        && has(&window, "Notification")
        && has(&navigator, "serviceWorker");
    let refused = able && Notification::permission() == NotificationPermission::Denied;
    Why::of(able, apple(), installed(), refused)
}

/// Whether this is an iPhone or an iPad. An iPad says that it is a Mac, but no Mac can be touched.
/// Its page is added to the home screen by hand, which the application can say.
#[must_use]
pub fn apple() -> bool {
    let navigator = window().navigator();
    let agent = navigator.user_agent().unwrap_or_default();
    let phone = ["iPhone", "iPad", "iPod"];
    phone.iter().any(|name| agent.contains(name))
        || (agent.contains("Macintosh") && navigator.max_touch_points() > 1)
}

/// Whether the page runs as an application of its own, from the home screen.
#[must_use]
pub fn installed() -> bool {
    let shown = window().match_media("(display-mode: standalone)");
    shown.is_ok_and(|shown| shown.is_some_and(|shown| shown.matches()))
}

fn wanted() -> bool {
    let kept = window().local_storage().ok().flatten();
    kept.is_some_and(|kept| kept.get_item(WANTED).is_ok_and(|on| on.is_some()))
}

fn want(on: bool) {
    // Without a place to keep it, only the mending is missing.
    if let Ok(Some(kept)) = window().local_storage() {
        let _ = if on {
            kept.set_item(WANTED, "on")
        } else {
            kept.remove_item(WANTED)
        };
    }
}

async fn there(service: &PushManager) -> Result<Option<PushSubscription>, JsValue> {
    let there = JsFuture::from(service.get_subscription()?).await?;
    Ok((!there.is_null() && !there.is_undefined()).then(|| there.unchecked_into()))
}

/// Whether it was made with this key. A browser that does not say it is believed.
fn with(subscription: &PushSubscription, key: &str) -> bool {
    let made = subscription.options().application_server_key();
    match made {
        Ok(Some(made)) => URL_SAFE_NO_PAD.encode(Uint8Array::new(&made).to_vec()) == key,
        _ => true,
    }
}

async fn end(subscription: &PushSubscription) -> Result<(), JsValue> {
    JsFuture::from(subscription.unsubscribe()?).await.map(drop)
}

async fn subscribe(service: &PushManager, key: &str) -> Result<PushSubscription, JsValue> {
    // A browser refuses a second one with another key.
    if let Some(old) = there(service).await? {
        if with(&old, key) {
            return Ok(old);
        }
        end(&old).await?;
    }
    let key = URL_SAFE_NO_PAD.decode(key).map_err(|_| JsValue::NULL)?;
    let options = PushSubscriptionOptionsInit::new();
    options.set_user_visible_only(true);
    options.set_application_server_key(&Uint8Array::from(&key[..]));
    let new = JsFuture::from(service.subscribe_with_options(&options)?).await?;
    Ok(new.unchecked_into())
}

/// The browser writes it in the one form that is sure.
fn device(subscription: &PushSubscription) -> Option<Device> {
    let text = JSON::stringify(subscription).ok()?.as_string()?;
    serde_json::from_str(&text).ok()
}

/// Android's offer to install the page as an application, as a button of the page's own. Other
/// browsers make none.
///
/// The browser can make it before the program of the page runs. So that it is not lost,
/// `index.html` keeps it:
///
/// ```html
/// <script>addEventListener('beforeinstallprompt', (e) => { e.preventDefault(); window.wstackInstall = e; });</script>
/// ```
#[derive(Clone, Copy)]
pub struct Install {
    offer: RwSignal<Option<JsValue>, LocalStorage>,
}

const OFFER: &str = "wstackInstall";

impl Install {
    #[must_use]
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let kept = Reflect::get(&window(), &OFFER.into()).ok();
        let offer = RwSignal::new_local(kept.filter(JsValue::is_object));
        let made = window_event_listener_untyped("beforeinstallprompt", move |event: Event| {
            event.prevent_default();
            offer.try_set(Some(event.into()));
        });
        let done = window_event_listener_untyped("appinstalled", move |_| {
            offer.try_set(None);
        });
        on_cleanup(move || {
            made.remove();
            done.remove();
        });
        Self { offer }
    }

    /// Whether there is an offer now: the button is there only then.
    #[must_use]
    pub fn offered(self) -> bool {
        self.offer.with(Option::is_some)
    }

    /// Lets the browser ask the person. It has to be called inside the press itself. An offer is
    /// good for one time.
    pub fn press(self) {
        let Some(offer) = self.offer.get_untracked() else {
            return;
        };
        self.offer.set(None);
        let _ = Reflect::set(&window(), &OFFER.into(), &JsValue::NULL);
        let prompt = Reflect::get(&offer, &"prompt".into());
        if let Ok(prompt) = prompt.and_then(JsCast::dyn_into::<Function>) {
            let _ = prompt.call0(&offer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn why_a_device_cannot() {
        let (yes, no) = (true, false);
        assert_eq!(Why::of(yes, no, no, no), None);
        assert_eq!(Why::of(yes, yes, yes, no), None);
        assert_eq!(Why::of(yes, yes, yes, yes), Some(Why::Refused));
        // An iPhone has nothing at all until the page is on the home screen.
        assert_eq!(Why::of(no, yes, no, no), Some(Why::Install));
        // An old one has nothing there either.
        assert_eq!(Why::of(no, yes, yes, no), Some(Why::Unable));
        assert_eq!(Why::of(no, no, no, no), Some(Why::Unable));
    }
}
