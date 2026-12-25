//! A certificate that can be shown for one name.

use crate::serve::provider;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::sign::CertifiedKey;
use std::sync::Arc;
use x509_parser::extensions::GeneralName;

/// It is renewed when it has less than this left, 30 days.
pub const RENEWED_BEFORE: u64 = 30 * 24 * 60 * 60;

#[derive(Clone)]
pub struct Certificate {
    pub(crate) pem: String,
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
        let until = read.validity().not_after.timestamp();
        let key = PrivateKeyDer::from_pem_slice(pem.as_bytes())
            .map_err(|e| format!("the key cannot be read: {e}"))?;
        let shown = CertifiedKey::from_der(chain, key, &provider())
            .map_err(|e| format!("the certificate and the key do not belong together: {e}"))?;
        Ok(Certificate {
            pem,
            // One from before 1970 has ended as well.
            until: until.try_into().unwrap_or_default(),
            shown: Arc::new(shown),
        })
    }

    /// Whether it is time for a new one. `now` is in seconds since 1970.
    pub(crate) fn is_due(&self, now: u64) -> bool {
        self.until.saturating_sub(now) < RENEWED_BEFORE
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::serve::testing::{DAY, NAME, certificate, now};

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
        assert!(!certificate.is_due(until - 30 * DAY));
        assert!(certificate.is_due(until - 30 * DAY + 1));
        assert!(certificate.is_due(until + DAY), "it has ended");
    }
}
