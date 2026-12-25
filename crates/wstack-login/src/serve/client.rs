//! Where a try comes from.

use std::collections::HashSet;
use std::net::{IpAddr, Ipv6Addr};

use axum::http::HeaderMap;

/// How a browser reached the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Origin {
    Direct,
    /// Through a tunnel of Cloudflare that ends on this computer.
    Tunnel,
}

/// Whose mistakes are counted together.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Client {
    pub origin: Origin,
    /// Of IPv6 only the first half: a home has all addresses that begin with it.
    pub address: IpAddr,
}

/// The addresses of this computer. A connection from one of them comes from a program on it: the
/// end of the tunnel, which says in the header `CF-Connecting-IP` whom it speaks for. Anybody else
/// can write such a header too, and is not believed. Another proxy on this computer must take the
/// header away from what it hands on, or everybody can say they are somebody else.
#[derive(Clone, Debug, Default)]
pub struct Host(HashSet<IpAddr>);

impl Host {
    /// Reads them from the system.
    #[must_use]
    pub fn read() -> Self {
        match local_ip_address::list_afinet_netifas() {
            Ok(all) => Self::new(all.into_iter().map(|(_, address)| address)),
            Err(error) => {
                tracing::warn!(%error, "the computer's addresses are unknown: only a tunnel to 127.0.0.1 is one");
                Self::default()
            }
        }
    }

    /// These, and always the computer's own 127.0.0.1.
    #[must_use]
    pub fn new(addresses: impl IntoIterator<Item = IpAddr>) -> Self {
        Self(addresses.into_iter().map(|a| a.to_canonical()).collect())
    }

    /// Who sent a request that came from `peer` with `headers`.
    #[must_use]
    pub fn client(&self, peer: IpAddr, headers: &HeaderMap) -> Client {
        let (origin, address) = self.address(peer, headers);
        let address = home(address);
        Client { origin, address }
    }

    /// The same with the whole address, to write down.
    #[must_use]
    pub fn address(&self, peer: IpAddr, headers: &HeaderMap) -> (Origin, IpAddr) {
        let peer = peer.to_canonical();
        let told = headers.get("cf-connecting-ip");
        let told = told.and_then(|told| told.to_str().ok()?.trim().parse::<IpAddr>().ok());
        match told {
            Some(address) if peer.is_loopback() || self.0.contains(&peer) => {
                (Origin::Tunnel, address.to_canonical())
            }
            _ => (Origin::Direct, peer),
        }
    }
}

fn home(address: IpAddr) -> IpAddr {
    match address {
        IpAddr::V6(all) => {
            let [a, b, c, d, ..] = all.segments();
            Ipv6Addr::new(a, b, c, d, 0, 0, 0, 0).into()
        }
        all => all,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(peer: &str, header: Option<&str>) -> (Origin, String) {
        let host = Host::new(["10.0.0.5".parse().unwrap()]);
        let mut headers = HeaderMap::new();
        if let Some(header) = header {
            headers.insert("cf-connecting-ip", header.parse().unwrap());
        }
        let client = host.client(peer.parse().unwrap(), &headers);
        (client.origin, client.address.to_string())
    }

    #[test]
    fn a_header_is_believed_only_from_this_computer() {
        let tunnel = |address: &str| (Origin::Tunnel, address.to_string());
        let direct = |address: &str| (Origin::Direct, address.to_string());
        let told = Some(" 203.0.113.9 ");
        for here in ["127.0.0.1", "::1", "10.0.0.5", "::ffff:10.0.0.5"] {
            assert_eq!(of(here, told), tunnel("203.0.113.9"), "{here}");
        }
        assert_eq!(of("10.0.0.6", told), direct("10.0.0.6"));
        assert_eq!(of("127.0.0.1", None), direct("127.0.0.1"));
        assert_eq!(of("127.0.0.1", Some("nobody")), direct("127.0.0.1"));
    }

    #[test]
    fn all_addresses_of_a_home_are_one() {
        let (_, one) = of("2001:db8:1:2:3:4:5:6", None);
        let (_, two) = of("2001:db8:1:2:ffff::1", None);
        assert_eq!(
            (one.as_str(), two.as_str()),
            ("2001:db8:1:2::", "2001:db8:1:2::")
        );
        assert_eq!(of("2001:db8:1:3::1", None).1, "2001:db8:1:3::");
        assert_eq!(of("::ffff:10.0.0.6", None).1, "10.0.0.6");
    }

    #[test]
    fn the_system_says_which_addresses_it_has() {
        let own = Host::read().0;
        assert!(own.iter().any(IpAddr::is_loopback), "{own:?}");
    }
}
