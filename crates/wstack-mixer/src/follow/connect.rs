//! The way to a mixer.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use rustls::ClientConfig;
use rustls::crypto::CryptoProvider;
use rustls::pki_types::ServerName;
use rustls_platform_verifier::BuilderVerifierExt;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::header::AUTHORIZATION;
use tokio_tungstenite::tungstenite::http::{HeaderValue, StatusCode, Uri};
use tokio_tungstenite::tungstenite::{Error, handshake::client::Request};
use tokio_tungstenite::{WebSocketStream, client_async};

const OPENING: Duration = Duration::from_secs(5);

pub(super) trait Stream: AsyncRead + AsyncWrite + Send + Unpin {}

impl<T: AsyncRead + AsyncWrite + Send + Unpin> Stream for T {}

pub(super) type Socket = WebSocketStream<Box<dyn Stream>>;

/// Where a mixer is, and the key for it.
#[derive(Clone)]
pub(super) struct Way {
    /// With the port.
    place: String,
    host: String,
    tls: Option<TlsConnector>,
    /// Nobody writes it into a log.
    key: HeaderValue,
    name: Option<HeaderValue>,
}

/// An address or a key that cannot be one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BadAddress(String);

impl fmt::Display for BadAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BadAddress {}

impl fmt::Display for Way {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.place)
    }
}

impl Way {
    pub fn new(address: &str, key: &str, name: &str) -> Result<Self, BadAddress> {
        let bad = |why: &str| BadAddress(format!("{address:?} is no address of a mixer: {why}"));
        let uri: Uri = address.parse().map_err(|_| bad("it cannot be read"))?;
        let host = uri.host().ok_or_else(|| bad("there is no host"))?;
        if !matches!(uri.path(), "" | "/") || uri.query().is_some() {
            return Err(bad("there is something behind the host"));
        }
        let (tls, port) = match uri.scheme_str() {
            Some("http") => (None, 80),
            Some("https") => (Some(tls().map_err(|e| bad(&e.to_string()))?), 443),
            _ => return Err(bad("it begins with neither http:// nor https://")),
        };
        let place = format!("{host}:{}", uri.port_u16().unwrap_or(port));
        let mut key = HeaderValue::from_str(&format!("Bearer {key}"))
            .map_err(|_| BadAddress("the key has characters that no key has".into()))?;
        key.set_sensitive(true);
        Ok(Self {
            place,
            host: host.trim_start_matches('[').trim_end_matches(']').into(),
            tls,
            key,
            name: HeaderValue::from_bytes(name.as_bytes()).ok(),
        })
    }

    /// Opens one of the two sockets, or says why not.
    pub async fn open(&self, which: &str) -> Result<Socket, String> {
        match timeout(OPENING, self.try_open(which)).await {
            Ok(Ok(socket)) => Ok(socket),
            Ok(Err(Error::Http(answer))) if answer.status() == StatusCode::UNAUTHORIZED => {
                Err("it does not know the key".into())
            }
            Ok(Err(e)) => Err(e.to_string()),
            Err(_) => Err("it does not answer".into()),
        }
    }

    async fn try_open(&self, which: &str) -> Result<Socket, Error> {
        let request = self.request(which)?;
        let stream = TcpStream::connect(&self.place).await?;
        // A finger on a fader is many small messages.
        stream.set_nodelay(true)?;
        let stream: Box<dyn Stream> = match &self.tls {
            None => Box::new(stream),
            Some(tls) => {
                let name =
                    ServerName::try_from(self.host.clone()).map_err(std::io::Error::other)?;
                Box::new(tls.connect(name, stream).await?)
            }
        };
        Ok(client_async(request, stream).await?.0)
    }

    fn request(&self, which: &str) -> Result<Request, Error> {
        let scheme = if self.tls.is_some() { "wss" } else { "ws" };
        let address = format!("{scheme}://{}/api/v1/{which}", self.place);
        let mut request = address.into_client_request()?;
        let headers = request.headers_mut();
        headers.insert(AUTHORIZATION, self.key.clone());
        if let Some(name) = &self.name {
            headers.insert("x-client", name.clone());
        }
        Ok(request)
    }
}

/// As in `wstack-https`, which says why: one for the whole program.
#[allow(deprecated)]
fn provider() -> CryptoProvider {
    rustls::crypto::ring::default_provider()
}

fn tls() -> Result<TlsConnector, rustls::Error> {
    let config = ClientConfig::builder_with_provider(Arc::new(provider()))
        .with_safe_default_protocol_versions()?
        .with_platform_verifier()?
        .with_no_client_auth();
    Ok(TlsConnector::from(Arc::new(config)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_leads_to_a_mixer() {
        let way = |address: &str| Way::new(address, "key", "hub");
        let place = |address: &str| way(address).unwrap().place;
        assert_eq!(place("http://10.0.0.5:8931"), "10.0.0.5:8931");
        assert_eq!(place("http://mixer/"), "mixer:80");
        assert_eq!(place("https://mixer.example.org"), "mixer.example.org:443");
        let v6 = way("http://[::1]:8931").unwrap();
        assert_eq!(
            (v6.to_string().as_str(), v6.host.as_str()),
            ("[::1]:8931", "::1")
        );
        for bad in [
            "mixer",
            "ws://mixer",
            "http://mixer/api",
            "http://mixer/?key=1",
            "",
            "/x",
        ] {
            let why = way(bad).err().expect(bad).to_string();
            assert!(why.contains("is no address of a mixer"), "{why}");
        }
        assert!(Way::new("http://mixer", "two\nlines", "hub").is_err());
    }

    #[test]
    fn the_key_goes_along_and_is_not_shown() {
        let way = |address| Way::new(address, "secret", "hub").unwrap();
        let request = way("http://mixer").request("live").unwrap();
        assert_eq!(request.uri(), "ws://mixer:80/api/v1/live");
        assert_eq!(request.headers()[AUTHORIZATION], "Bearer secret");
        assert_eq!(request.headers()["x-client"], "hub");
        assert!(!format!("{request:?}").contains("secret"));
        let request = way("https://mixer").request("ws").unwrap();
        assert_eq!(request.uri(), "wss://mixer:443/api/v1/ws");
    }
}
