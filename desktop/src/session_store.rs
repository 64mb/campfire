use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::api::Result;

const SERVICE: &str = "ru.mb64.campfire";
fn entry_name(origin: &str, email: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(origin.as_bytes());
    hash.update([0]);
    hash.update(email.as_bytes());
    format!("desktop-session-v1-{:x}", hash.finalize())
}

#[derive(Deserialize, Serialize)]
pub struct SavedSession {
    pub origin: String,
    pub email: String,
    pub token: String,
}

impl SavedSession {
    pub fn matches(&self, origin: &str, email: &str) -> bool {
        self.origin == origin && self.email == email
    }
}

fn entry(origin: &str, email: &str) -> Result<keyring::Entry> {
    keyring::Entry::new(SERVICE, &entry_name(origin, email)).map_err(|_| "Could not open the system credential store".into())
}

pub fn load(origin: &str, email: &str) -> Result<Option<SavedSession>> {
    match entry(origin, email)?.get_secret() {
        Ok(data) => serde_json::from_slice(&data).map(Some).map_err(|_| "The remembered Campfire session is invalid".into()),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(_) => Err("Could not read the Campfire session from the system credential store".into()),
    }
}

pub fn save(session: &SavedSession) -> Result<()> {
    let data = serde_json::to_vec(session).map_err(|_| "Could not prepare the remembered session")?;
    entry(&session.origin, &session.email)?
        .set_secret(&data)
        .map_err(|_| "Could not save your session in the system credential store. You are signed in for this run only.".into())
}

pub fn remove(origin: &str, email: &str, expected: Option<&str>) -> Result<()> {
    if let Some(expected) = expected
        && !load(origin, email)?.is_some_and(|saved| saved.matches(origin, email) && saved.token == expected)
    {
        return Ok(());
    }
    match entry(origin, email)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(_) => Err("Could not remove the remembered session from the system credential store".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembered_session_matches_only_the_original_server_and_account() {
        let saved =
            SavedSession { origin: "https://chat.example.test:8443".into(), email: "member@example.test".into(), token: "opaque".into() };
        assert!(saved.matches("https://chat.example.test:8443", "member@example.test"));
        assert!(!saved.matches("https://chat.example.test", "member@example.test"));
        assert!(!saved.matches("https://chat.example.test:8443", "other@example.test"));
        assert_ne!(entry_name(&saved.origin, &saved.email), entry_name("https://chat.example.test", &saved.email));
        assert_ne!(entry_name(&saved.origin, &saved.email), entry_name(&saved.origin, "other@example.test"));
    }
}
