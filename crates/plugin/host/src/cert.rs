//! A server's certificate as curl prints it (`-w %{certs}`): the leaf's
//! public key pin and fingerprint, for servers a plugin's user approves.

/// What the user is shown and what Hexa pins.
#[derive(Clone, Debug, PartialEq)]
pub struct Probe {
    /// curl's `sha256//<base64>` pin: the SHA-256 of the leaf's
    /// SubjectPublicKeyInfo.
    pub pin: String,
    /// The SHA-256 of the whole certificate, as `AB:CD:…`, which is what
    /// browsers and Proxmox show.
    pub fingerprint: String,
}

/// The pin and fingerprint of the first certificate in `text`, which is
/// curl's `%{certs}` output (or plain PEM).
pub fn probe_from_certs(text: &str) -> Result<Probe, String> {
    use base64::Engine as _;

    let begin = "-----BEGIN CERTIFICATE-----";
    let end = "-----END CERTIFICATE-----";
    let start = text.find(begin).ok_or("the server sent no certificate")? + begin.len();
    let stop = text[start..]
        .find(end)
        .ok_or("the server's certificate is cut short")?
        + start;
    let body: String = text[start..stop].split_whitespace().collect();
    let der = base64::engine::general_purpose::STANDARD
        .decode(body)
        .map_err(|_| "the server's certificate is not valid base64".to_string())?;
    probe_from_der(&der)
}

/// The pin and fingerprint of a certificate as the server sends it.
pub fn probe_from_der(der: &[u8]) -> Result<Probe, String> {
    use base64::Engine as _;
    use sha2::{Digest as _, Sha256};

    let spki = subject_public_key_info(der).ok_or("the server's certificate can't be read")?;
    let pin = base64::engine::general_purpose::STANDARD.encode(Sha256::digest(spki));
    let fingerprint = Sha256::digest(der)
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":");
    Ok(Probe {
        pin: format!("sha256//{pin}"),
        fingerprint,
    })
}

/// One DER element at the start of `der`: its tag, its contents, and the
/// whole element (tag and length included).
fn element(der: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let tag = *der.first()?;
    let first = *der.get(1)?;
    let (len, header) = if first < 0x80 {
        (usize::from(first), 2)
    } else {
        let count = usize::from(first & 0x7f);
        if count == 0 || count > 4 {
            return None;
        }
        let mut len = 0usize;
        for b in der.get(2..2 + count)? {
            len = (len << 8) | usize::from(*b);
        }
        (len, 2 + count)
    };
    let total = header.checked_add(len)?;
    Some((tag, der.get(header..total)?, der.get(..total)?))
}

/// The SubjectPublicKeyInfo of an X.509 certificate, as DER: the 7th
/// element of the TBSCertificate, or the 6th when it has no version.
fn subject_public_key_info(der: &[u8]) -> Option<&[u8]> {
    const SEQUENCE: u8 = 0x30;
    let (tag, cert, _) = element(der)?;
    if tag != SEQUENCE {
        return None;
    }
    let (tag, mut tbs, _) = element(cert)?;
    if tag != SEQUENCE {
        return None;
    }
    // [0] version is optional; serial, signature, issuer, validity and
    // subject come before the key.
    let (tag, _, _) = element(tbs)?;
    let skip = if tag == 0xa0 { 6 } else { 5 };
    for _ in 0..skip {
        let (_, _, whole) = element(tbs)?;
        tbs = &tbs[whole.len()..];
    }
    let (tag, _, spki) = element(tbs)?;
    (tag == SEQUENCE).then_some(spki)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PVE: &str = include_str!("../tests/fixtures/pve.pem");
    const RSA: &str = include_str!("../tests/fixtures/rsa.pem");

    #[test]
    fn pins_an_ec_key() {
        assert_eq!(
            probe_from_certs(PVE).unwrap(),
            Probe {
                pin: "sha256//MKY2ZEnFf7pdIa+5tmulDOYj0hovMj2oBWk2+NuUpf0=".into(),
                fingerprint: "1A:B2:BC:E9:ED:78:95:02:2B:E4:A3:76:AE:CD:4E:51:7C:C3:4E:28:1E:39:0C:C1:28:89:67:84:2C:B1:00:F5".into(),
            }
        );
    }

    #[test]
    fn pins_an_rsa_key() {
        assert_eq!(
            probe_from_certs(RSA).unwrap().pin,
            "sha256//UFnuneygrFVOZQ2J/bzkBwhviaR8OnFAqWt2f5cT3bQ="
        );
    }

    #[test]
    fn takes_the_first_certificate_of_curls_output() {
        let output = format!(
            "Subject:CN=pve.lan\nIssuer:CN=pve.lan\nCert:\n{PVE}\nSubject:CN=rsa.lan\nCert:\n{RSA}"
        );
        assert_eq!(
            probe_from_certs(&output).unwrap().pin,
            "sha256//MKY2ZEnFf7pdIa+5tmulDOYj0hovMj2oBWk2+NuUpf0="
        );
    }

    #[test]
    fn junk_is_refused() {
        for text in [
            "",
            "Subject:CN=x\n",
            "-----BEGIN CERTIFICATE-----\nnot base64!\n-----END CERTIFICATE-----\n",
            "-----BEGIN CERTIFICATE-----\nMAMCAQE=\n-----END CERTIFICATE-----\n",
        ] {
            assert!(probe_from_certs(text).is_err(), "{text:?}");
        }
    }
}
