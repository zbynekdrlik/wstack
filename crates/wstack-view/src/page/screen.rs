//! Keeps the screen of the computer on. A browser does so by itself for a `<video>`, and not for a
//! canvas. web-sys has the lock only behind an unstable build flag.

use std::cell::RefCell;
use std::rc::Rc;

use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};

use super::now;

/// After a refusal, as with a battery that is low, it is asked again so long after, ms.
const REST_MS: f64 = 60_000.0;

#[wasm_bindgen]
extern "C" {
    type Navigator;

    /// Browsers have it on secure pages only, and older ones not at all.
    #[wasm_bindgen(method, getter, js_name = wakeLock)]
    fn wake_lock(this: &Navigator) -> Option<WakeLock>;

    type WakeLock;

    #[wasm_bindgen(method, catch)]
    fn request(this: &WakeLock, what: &str) -> Result<js_sys::Promise, JsValue>;

    type Lock;

    /// Also when the browser took it away, as it does with a page that is hidden.
    #[wasm_bindgen(method, getter)]
    fn released(this: &Lock) -> bool;

    #[wasm_bindgen(method, catch)]
    fn release(this: &Lock) -> Result<js_sys::Promise, JsValue>;
}

#[derive(Clone, Default)]
pub struct Screen(Rc<RefCell<Held>>);

#[derive(Default)]
struct Held {
    is_wanted: bool,
    lock: Option<Lock>,
    /// The browser is being asked.
    asks: bool,
    rests_until: Option<f64>,
}

impl Screen {
    /// Says whether the screen is to stay on. Said again and again, it takes a lock anew that the
    /// browser took away.
    pub fn stays_on(&self, is_wanted: bool) {
        let mut held = self.0.borrow_mut();
        held.is_wanted = is_wanted;
        if !is_wanted {
            held.rests_until = None;
            held.let_go();
            return;
        }
        let has_one = held.lock.as_ref().is_some_and(|lock| !lock.released());
        if has_one || held.asks || held.rests_until.is_some_and(|until| now() < until) {
            return;
        }
        let Some(locks) = web_sys::window()
            .and_then(|window| window.navigator().unchecked_into::<Navigator>().wake_lock())
        else {
            return;
        };
        held.asks = true;
        drop(held);
        let screen = self.clone();
        spawn_local(async move {
            let given = match locks.request("screen") {
                Ok(asked) => JsFuture::from(asked).await,
                Err(e) => Err(e),
            };
            let mut held = screen.0.borrow_mut();
            held.asks = false;
            match given {
                Ok(lock) => held.lock = Some(lock.unchecked_into()),
                Err(_) => held.rests_until = Some(now() + REST_MS),
            }
            // Meanwhile it may have become too much.
            if !held.is_wanted {
                held.rests_until = None;
                held.let_go();
            }
        });
    }
}

impl Held {
    fn let_go(&mut self) {
        // Nobody waits for it, and one that is gone already is no error.
        if let Some(Ok(done)) = self.lock.take().map(|lock| lock.release()) {
            spawn_local(async move {
                let _ = JsFuture::from(done).await;
            });
        }
    }
}
