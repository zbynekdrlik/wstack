//! What an application has for its notifications: three routes of its own, and the worker.

use axum::extract::{Json, State};
use axum::http::{StatusCode, header};
use axum::routing::{get, post};
use axum::{Router, response::IntoResponse};
use std::collections::HashMap;
use std::error::Error;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use wstack_push::{Device, Key, Note, Push, WORKER};

struct Kept {
    push: Push,
    devices: Mutex<HashMap<String, Device>>,
}

pub fn routes(folder: &Path) -> Result<Router, Box<dyn Error>> {
    let key = Key::open(&folder.join("push.key"))?;
    let kept = Arc::new(Kept {
        push: Push::new(key, "https://page.example.org")?,
        devices: Mutex::default(),
    });
    let worker = || async { ([(header::CONTENT_TYPE, "text/javascript")], WORKER) };
    Ok(Router::new()
        .route("/wstack-push.js", get(worker))
        .route(
            "/push-key",
            get(async |kept: State<Arc<Kept>>| kept.push.public()),
        )
        .route("/push-keep", post(keep))
        .route("/push-forget", post(forget))
        .route("/push-has", post(has))
        .route("/push-send", post(send))
        .with_state(kept))
}

async fn keep(State(kept): State<Arc<Kept>>, Json(device): Json<Device>) -> impl IntoResponse {
    if let Err(unfit) = kept.push.knows(&device) {
        return (StatusCode::BAD_REQUEST, unfit.to_string());
    }
    let mut devices = kept.devices.lock().unwrap_or_else(PoisonError::into_inner);
    devices.insert(device.endpoint.clone(), device);
    (StatusCode::OK, String::new())
}

async fn forget(State(kept): State<Arc<Kept>>, Json(endpoint): Json<String>) {
    let mut devices = kept.devices.lock().unwrap_or_else(PoisonError::into_inner);
    devices.remove(&endpoint);
}

/// For the tests: whether this device is kept.
async fn has(State(kept): State<Arc<Kept>>, Json(endpoint): Json<String>) -> Json<bool> {
    let devices = kept.devices.lock().unwrap_or_else(PoisonError::into_inner);
    Json(devices.contains_key(&endpoint))
}

/// Sends a notification to every device that is kept, and says what came of each.
async fn send(State(kept): State<Arc<Kept>>, Json(note): Json<Note>) -> String {
    let devices: Vec<Device> = {
        let devices = kept.devices.lock().unwrap_or_else(PoisonError::into_inner);
        devices.values().cloned().collect()
    };
    let mut came = String::new();
    for device in devices {
        came += &format!("{:?}\n", kept.push.send(&device, &note).await);
    }
    came
}
