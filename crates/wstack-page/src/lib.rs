//! The page that a program carries, over HTTP. Trunk makes its files, and the application puts them
//! into the program:
//!
//! ```ignore
//! #[derive(rust_embed::Embed)]
//! #[folder = "../ui/dist"]
//! struct Built;
//!
//! fn files(name: &str) -> Option<Cow<'static, [u8]>> {
//!     Built::get(name).map(|file| file.data)
//! }
//!
//! let router = router.fallback(async |request: Request| {
//!     wstack_page::answer(files, &request).unwrap_or_else(|| nothing_is_there())
//! });
//! ```

use std::borrow::Cow;

use axum::extract::Request;
use axum::response::Response;

/// Gives a file of the page by its name, such as `icons/192.png`.
pub type Files = fn(&str) -> Option<Cow<'static, [u8]>>;

/// The answer to a request for a file of the page; `/` is its `index.html`.
#[must_use]
pub fn answer(_files: Files, _request: &Request) -> Option<Response> {
    None
}

/// The answer with this file, whatever the address is.
#[must_use]
pub fn file(_files: Files, _name: &str, _request: &Request) -> Option<Response> {
    None
}
