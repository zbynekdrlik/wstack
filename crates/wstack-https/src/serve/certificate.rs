//! A certificate that can be shown for one name.

use crate::serve::provider;
use rustls::RootCertStore;
use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::ServerCertVerifier;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::sign::CertifiedKey;
use std::sync::Arc;
use std::time::Duration;
use x509_parser::extensions::GeneralName;

#[derive(Clone)]
pub struct Certificate {
    pub(crate) pem: String,
    /// Both in seconds since 1970.
    pub(crate) from: u64,
    pub(crate) until: u64,
    pub(crate) shown: Arc<CertifiedKey>,
}

/// Nobody may read the key in a log.
impl std::fmt::Debug for Certificate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut told = f.debug_struct("Certificate");
        told.field("until", &self.until).finish_non_exhaustive()
    }
}

impl Certificate {
    /// `pem` has the certificate for `name`, those that vouch for it, and its key.
    pub fn read(pem: String, name: &str) -> Result<Certificate, String> {
        let chain: Result<Vec<_>, _> = CertificateDer::pem_slice_iter(pem.as_bytes()).collect();
        let chain = chain.map_err(|e| format!("the certificate cannot be read: {e}"))?;
        let first = chain.first().ok_or("there is no certificate")?;
        let (_, read) = x509_parser::parse_x509_certificate(first)
            .map_err(|e| format!("the certificate cannot be read: {e}"))?;
        let names = read
            .subject_alternative_name()
            .map_err(|e| format!("the names in the certificate cannot be read: {e}"))?;
        let is_ours = |named: &GeneralName| matches!(named, GeneralName::DNSName(named) if named.eq_ignore_ascii_case(name));
        if !names.is_some_and(|names| names.value.general_names.iter().any(is_ours)) {
            return Err(format!("the certificate is not for {name}"));
        }
        // One from before 1970 has ended as well.
        let from = read.validity().not_before.timestamp();
        let until = read.validity().not_after.timestamp();
        let key = PrivateKeyDer::from_pem_slice(pem.as_bytes())
            .map_err(|e| format!("the key cannot be read: {e}"))?;
        let shown = CertifiedKey::from_der(chain, key, &provider())
            .map_err(|e| format!("the certificate and the key do not belong together: {e}"))?;
        Ok(Certificate {
            pem,
            from: from.try_into().unwrap_or_default(),
            until: until.try_into().unwrap_or_default(),
            shown: Arc::new(shown),
        })
    }

    /// Whether it is time for a new one: with less than a third of its life left, or at the time
    /// that was `suggested`, but no later than with a sixth left. All in seconds since 1970.
    pub(crate) fn is_due(&self, now: u64, suggested: Option<u64>) -> bool {
        let life = self.until.saturating_sub(self.from);
        match suggested {
            Some(suggested) => now >= suggested.min(self.until.saturating_sub(life / 6)),
            None => self.until.saturating_sub(now) < life / 3,
        }
    }

    /// A moment between `start` and `end`, always the same one for this certificate. Those of
    /// others have others, so they do not all come at once.
    pub(crate) fn moment(&self, start: u64, end: u64) -> u64 {
        // The end of the signature is as good as thrown dice.
        let dice = self.shown.cert.first().and_then(|first| first.last_chunk());
        let dice = u64::from_be_bytes(dice.copied().unwrap_or_default());
        let length = u128::from(end.saturating_sub(start));
        let into = (length * u128::from(dice)) >> 64;
        start + u64::try_from(into).unwrap_or_default()
    }

    /// Whether whoever trusts only `root` trusts this one for `name`. When it is good is not looked
    /// at.
    ///
    /// # Errors
    ///
    /// Fails with the reason when they do not.
    pub(crate) fn leads_to(&self, root: &str, name: &str, now: u64) -> Result<(), String> {
        let mut roots = RootCertStore::empty();
        let root = CertificateDer::from_pem_slice(root.as_bytes()).map_err(|e| e.to_string())?;
        roots.add(root).map_err(|e| e.to_string())?;
        let browser =
            WebPkiServerVerifier::builder_with_provider(Arc::new(roots), Arc::new(provider()));
        let browser = browser.build().map_err(|e| e.to_string())?;
        let (first, rest) = (self.shown.cert.split_first()).ok_or("there is no certificate")?;
        let name = ServerName::try_from(name).map_err(|e| e.to_string())?;
        let now = now.min(self.until.saturating_sub(1)).max(self.from);
        let now = UnixTime::since_unix_epoch(Duration::from_secs(now));
        let trusts = browser.verify_server_cert(first, rest, &name, &[], now);
        trusts.map(drop).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::serve::store::ISRG_ROOT_X1;
    use crate::serve::testing::{DAY, NAME, certificate, good_for, now};

    #[test]
    fn it_says_until_when_it_is_good_for_its_own_name() {
        let until = now() + 90 * DAY;
        let pem = certificate(&["other.example.org", NAME], until);
        for name in [NAME, "SONGS.example.ORG", "other.example.org"] {
            assert_eq!(Certificate::read(pem.clone(), name).unwrap().until, until);
        }
        for name in ["example.org", "x.songs.example.org"] {
            let error = Certificate::read(pem.clone(), name).unwrap_err();
            assert_eq!(error, format!("the certificate is not for {name}"));
        }
        let read = Certificate::read(pem, NAME).unwrap();
        assert_eq!(
            format!("{read:?}"),
            format!("Certificate {{ until: {until}, .. }}")
        );
    }

    #[test]
    fn what_cannot_be_shown_is_refused_with_its_reason() {
        let ours = certificate(&[NAME], now() + DAY);
        let other = certificate(&[NAME], now() + DAY);
        let key = |pem: &str| pem.find("-----BEGIN PRIVATE KEY").unwrap();
        let (chain, _) = ours.split_at(key(&ours));
        let (_, foreign) = other.split_at(key(&other));
        let broken = "-----BEGIN CERTIFICATE-----\n!!!\n-----END CERTIFICATE-----\n";
        let empty = "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";
        for (pem, reason) in [
            (String::new(), "there is no certificate"),
            (broken.into(), "the certificate cannot be read: "),
            (empty.into(), "the certificate cannot be read: "),
            (chain.into(), "the key cannot be read: "),
            (
                format!("{chain}{foreign}"),
                "the certificate and the key do not belong together: ",
            ),
        ] {
            let error = Certificate::read(pem, NAME).unwrap_err();
            assert!(error.starts_with(reason), "{error}");
        }
    }

    #[test]
    fn a_new_one_is_due_thirty_days_before_the_end() {
        let until = now() + 90 * DAY;
        let certificate = Certificate::read(certificate(&[NAME], until), NAME).unwrap();
        assert!(!certificate.is_due(until - 30 * DAY, None));
        assert!(certificate.is_due(until - 30 * DAY + 1, None));
        assert!(certificate.is_due(until + DAY, None), "it has ended");
    }

    #[test]
    fn a_shorter_one_is_due_later_and_a_suggested_time_counts_up_to_a_sixth() {
        let until = now() + 90 * DAY;
        let mut certificate = Certificate::read(certificate(&[NAME], until), NAME).unwrap();
        for (suggested, due) in [(80, 80), (20, 20), (15, 15), (14, 15), (0, 15)] {
            let suggested = Some(until - suggested * DAY);
            assert!(!certificate.is_due(until - due * DAY - 1, suggested));
            assert!(certificate.is_due(until - due * DAY, suggested));
        }
        certificate.from = until - 6 * DAY;
        assert!(!certificate.is_due(until - 2 * DAY, None));
        assert!(certificate.is_due(until - 2 * DAY + 1, None));
    }

    #[test]
    fn each_has_a_moment_of_its_own_that_stays() {
        let all: Vec<_> = (0..40).map(|_| good_for(90)).collect();
        let moments: Vec<_> = all.iter().map(|one| one.moment(1_000, 2_000)).collect();
        assert!(moments.iter().all(|moment| (1_000..2_000).contains(moment)));
        assert!(moments.iter().any(|moment| *moment < 1_500));
        assert!(moments.iter().any(|moment| *moment >= 1_500));
        assert_eq!(all[0].moment(1_000, 2_000), moments[0]);
        assert_eq!(all[0].moment(7, 7), 7);
        assert_eq!(
            all[0].moment(9, 7),
            9,
            "a window that ends before it begins"
        );
    }

    /// Let's Encrypt's own, of its public sites for tests, from 29.11.2026.
    #[test]
    fn its_usual_chain_leads_to_the_root_that_old_devices_know() {
        let read = |chain: &str, site: &str| {
            let name = format!("valid.{site}.test-certs.letsencrypt.org");
            let chain = CertificateDer::pem_slice_iter(chain.as_bytes());
            let chain: Vec<_> = chain.map(Result::unwrap).collect();
            let (_, first) = x509_parser::parse_x509_certificate(&chain[0]).unwrap();
            let time = |time: x509_parser::time::ASN1Time| time.timestamp().try_into().unwrap();
            let (from, until) = (first.validity().not_before, first.validity().not_after);
            let (from, until) = (time(from), time(until));
            // Nobody has the key of it.
            let key = good_for(1).shown.key.clone();
            let shown = Arc::new(CertifiedKey::new(chain, key));
            let pem = String::new();
            let one = Certificate {
                pem,
                from,
                until,
                shown,
            };
            one.leads_to(ISRG_ROOT_X1, &name, now())
        };
        assert_eq!(read(include_str!("testing/chains/to-x1.pem"), "ye"), Ok(()));
        let error = read(include_str!("testing/chains/to-x2.pem"), "x2").unwrap_err();
        assert!(error.contains("UnknownIssuer"), "{error}");
        let error = read(include_str!("testing/chains/to-x1.pem"), "x1").unwrap_err();
        assert!(error.contains("not valid for name"), "{error}");
    }
}
