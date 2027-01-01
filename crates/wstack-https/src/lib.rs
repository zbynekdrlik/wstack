//! A page over HTTPS under its public name, beside plain HTTP on the port of its service.
//!
//! Without a feature there is only [`Https`], what a page shows of it. With `serve` there is the
//! server's half: `serve` listens, gets the certificate and renews it.

#[cfg(feature = "serve")]
mod serve;

#[cfg(feature = "serve")]
pub use serve::{
    ByName, Certificate, Kept, Shared, Site, Store, Token, Visit, Visitor, config, http, is_public,
    keep, sealed, serve, sign,
};

use serde::{Deserialize, Serialize};

/// How it stands with the page under its public name.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Https {
    pub name: String,
    /// Until when the certificate is good, in seconds since 1970. While there is none, nobody gets
    /// in.
    pub until: Option<u64>,
    /// Why nobody gets in, why there is no newer certificate, or, for a page that has to open on
    /// old devices, why they do not trust it.
    pub error: Option<String>,
}
