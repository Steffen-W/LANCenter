//! Beitritt mit Passwort zu einer Gruppe aus dem LAN.
//!
//! Hat eine Gruppe ein Passwort, steht in ihrer Bekanntgabe statt des Geheimnisses nur noch
//! eine Kennung. Das Geheimnis rückt ein Mitglied heraus, dem man das Passwort über die
//! verschlüsselte Verbindung nennt. Weil jeder Versuch bei ihm ankommen muss, kann es sie
//! bremsen; aus der Bekanntgabe allein lässt sich nichts erraten.
//!
//! Das Format muss gleich bleiben: Auch wer eine andere Version hat, soll beitreten und sich
//! dann in der Gruppe aktualisieren können.

use std::{io, time::Duration};

use iroh::{Endpoint, EndpointAddr, endpoint::Connection};
use serde::{Deserialize, Serialize};
use tokio::{
    sync::{Mutex, OwnedSemaphorePermit, watch},
    time::{sleep, timeout},
};

use crate::{
    endpoint::connect,
    group::EndReason,
    invite::Secret,
    protocol::{
        CloseCode, HANDSHAKE_TIMEOUT, Latest, Password, read_frame, write_frame, write_last,
    },
};

pub(crate) const UNLOCK_ALPN: &[u8] = b"lancenter-unlock/1";
/// So lange dauert jeder falsche Versuch. Weitere warten dahinter.
const PENALTY: Duration = Duration::from_secs(1);

#[derive(Serialize, Deserialize)]
struct Request {
    password: Password,
}

#[derive(Serialize, Deserialize)]
enum Answer {
    Unlocked(Secret),
    WrongPassword,
}

/// Fragt ein Mitglied nach dem Geheimnis der Gruppe.
pub(crate) async fn unlock(
    endpoint: &Endpoint,
    host: &EndpointAddr,
    password: Password,
) -> Result<Secret, EndReason> {
    let connection = connect(endpoint, host, &[UNLOCK_ALPN]).await.ok_or(EndReason::Unreachable)?;
    let exchange = async {
        let (mut send, mut recv) = connection.open_bi().await?;
        write_frame(&mut send, &Request { password }).await?;
        read_frame::<Answer>(&mut recv).await
    };
    let answer = timeout(HANDSHAKE_TIMEOUT, exchange).await;
    CloseCode::Offline.close(&connection);
    match answer {
        Ok(Ok(Answer::Unlocked(secret))) => Ok(secret),
        Ok(Ok(Answer::WrongPassword)) => Err(EndReason::WrongPassword),
        Ok(Err(error)) => {
            tracing::info!(%error, "Anfrage mit Passwort fehlgeschlagen");
            Err(EndReason::Unreachable)
        }
        Err(_) => Err(EndReason::Unreachable),
    }
}

/// Prüft Passwörter auf der Seite eines Mitglieds.
pub(crate) struct Gate {
    password: watch::Receiver<Latest<Password>>,
    secret: Secret,
    /// Es wird immer nur ein Versuch zugleich geprüft, auch von verschiedenen Absendern.
    turn: Mutex<()>,
}

impl Gate {
    pub(crate) fn new(password: watch::Receiver<Latest<Password>>, secret: Secret) -> Self {
        Self { password, secret, turn: Mutex::new(()) }
    }

    /// `_permit` begrenzt, wie viele Fremde gleichzeitig warten können.
    pub(crate) async fn serve(&self, connection: &Connection, _permit: OwnedSemaphorePermit) {
        let result = timeout(HANDSHAKE_TIMEOUT, self.try_serve(connection)).await;
        if !matches!(result, Ok(Ok(()))) {
            tracing::info!("Anfrage mit Passwort nicht beantwortet");
        }
        CloseCode::Rejected.close(connection);
    }

    async fn try_serve(&self, connection: &Connection) -> io::Result<()> {
        let (mut send, mut recv) = connection.accept_bi().await?;
        let request = read_frame::<Request>(&mut recv).await?;
        let turn = self.turn.lock().await;
        // Ohne Passwort steht das Geheimnis ohnehin in der Bekanntgabe.
        let accepted = {
            let password = &self.password.borrow().value;
            password.is_empty() || *password == request.password
        };
        tracing::info!(accepted, "Beitritt mit Passwort");
        if !accepted {
            sleep(PENALTY).await;
        }
        drop(turn);
        let answer = if accepted { Answer::Unlocked(self.secret) } else { Answer::WrongPassword };
        write_last(connection, &mut send, &answer).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Schlägt dieser Test fehl, können Versionen untereinander nicht mehr mit Passwort beitreten.
    #[test]
    fn message_formats_never_change() {
        let request = Request { password: "geheim".to_owned().into() };
        assert_eq!(postcard::to_stdvec(&request).unwrap(), b"\x06geheim");
        let secret: Secret = postcard::from_bytes(&[9; 16]).unwrap();
        let unlocked = postcard::to_stdvec(&Answer::Unlocked(secret)).unwrap();
        assert_eq!(unlocked, [&[0][..], &[9; 16]].concat());
        assert_eq!(postcard::to_stdvec(&Answer::WrongPassword).unwrap(), [1]);
    }
}
