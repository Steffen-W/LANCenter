//! Empfängerangabe beim Verbindungsaufbau.
//!
//! Ein Mitglied wird unter allen bekannten Adressen gleichzeitig angewählt. Private
//! Netzwerke vergeben oft dieselben Adressen, und dann antwortet unter einer davon
//! womöglich ein fremdes `LANCenter`. Dessen Schlüssel passt nicht, und die erste
//! falsche Antwort würde den ganzen Versuch beenden. Deshalb nennt jeder Versuch den
//! gewünschten Empfänger, und alle anderen antworten gar nicht erst.
//!
//! Die Angabe steht lesbar im ersten Paket. Sie ist darum mit Zufall vermischt:
//! Wer mitliest, erkennt ein Gerät daran nicht wieder, außer er kennt dessen Schlüssel.
//!
//! Das ist nur eine Weiche. Wer am anderen Ende ist, beweist weiterhin allein TLS.
//! Das Format muss über alle Versionen hinweg gleich bleiben.

use iroh::{EndpointId, endpoint::Incoming};
use sha2::{Digest, Sha256};

const PREFIX: &[u8] = b"lancenter-to/";
const CONTEXT: &[u8] = b"LANCenter recipient";
const NONCE_LENGTH: usize = 8;
const TAG_LENGTH: usize = 16;

/// Kennung für einen Versuch, `recipient` zu erreichen. Sie wird als zusätzliches
/// Protokoll angeboten, das nie jemand auswählt.
pub(crate) fn recipient_alpn(recipient: EndpointId) -> Vec<u8> {
    let nonce: [u8; NONCE_LENGTH] = rand::random();
    [PREFIX, &nonce, &tag(nonce, recipient)].concat()
}

/// Ob der Versuch ausdrücklich einem anderen Gerät gilt. Im Zweifel nicht.
pub(crate) fn is_for_someone_else(incoming: &Incoming, own: EndpointId) -> bool {
    let Some(alpns) = incoming.decrypt().and_then(|initial| initial.alpns()) else {
        return false;
    };
    alpns.flatten().any(|alpn| names_someone_else(&alpn, own))
}

/// Ob das Gegenüber dieses Protokoll sprechen möchte.
pub(crate) fn offers(incoming: &Incoming, wanted: &[u8]) -> bool {
    let alpns = incoming.decrypt().and_then(|initial| initial.alpns());
    alpns.is_some_and(|alpns| alpns.flatten().any(|alpn| *alpn == *wanted))
}

fn names_someone_else(alpn: &[u8], own: EndpointId) -> bool {
    alpn.strip_prefix(PREFIX)
        .and_then(|rest| rest.split_first_chunk())
        .and_then(|(nonce, named)| Some((*nonce, <[u8; TAG_LENGTH]>::try_from(named).ok()?)))
        .is_some_and(|(nonce, named)| named != tag(nonce, own))
}

fn tag(nonce: [u8; NONCE_LENGTH], recipient: EndpointId) -> [u8; TAG_LENGTH] {
    let digest = Sha256::new()
        .chain_update(CONTEXT)
        .chain_update(nonce)
        .chain_update(recipient.as_bytes())
        .finalize();
    let mut tag = [0; TAG_LENGTH];
    tag.iter_mut().zip(digest).for_each(|(byte, source)| *byte = source);
    tag
}

#[cfg(test)]
mod tests {
    use iroh::SecretKey;

    use super::*;

    #[test]
    fn only_the_named_device_feels_addressed() {
        let [own, other] = [(); 2].map(|()| SecretKey::generate().public());
        let alpn = recipient_alpn(own);
        assert!(!names_someone_else(&alpn, own));
        assert!(names_someone_else(&alpn, other));
        assert_ne!(alpn, recipient_alpn(own), "nicht wiedererkennbar");
    }

    #[test]
    fn a_name_of_the_wrong_length_does_not_count() {
        let [own, other] = [(); 2].map(|()| SecretKey::generate().public());
        let alpn = recipient_alpn(other);
        for wrong in [&alpn[..alpn.len() - 1], &[&alpn[..], b"x"].concat()] {
            assert!(!names_someone_else(wrong, own));
        }
    }

    #[test]
    fn other_protocols_say_nothing_about_the_recipient() {
        let own = SecretKey::generate().public();
        for alpn in [&b"lancenter/0.1.0"[..], b"lancenter-update/1", b"lancenter-to/kurz", b""] {
            assert!(!names_someone_else(alpn, own));
        }
    }
}
