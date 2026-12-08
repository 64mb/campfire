use std::{
    io::{self, Write},
    path::Path,
};

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Preferences {
    pub server: String,
    pub email: String,
    #[serde(deserialize_with = "optional_preference")]
    pub auto_updates: bool,
    #[serde(deserialize_with = "optional_preference")]
    pub dark: Option<bool>,
}

impl Preferences {
    pub fn load() -> Self {
        ProjectDirs::from("ru", "64mb", "Campfire")
            .and_then(|dirs| load_at(&dirs.config_dir().join("preferences.json")).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> io::Result<()> {
        let dirs = ProjectDirs::from("ru", "64mb", "Campfire").ok_or_else(|| io::Error::other("no user configuration directory"))?;
        self.save_at(&dirs.config_dir().join("preferences.json"))
    }

    fn save_at(&self, path: &Path) -> io::Result<()> {
        let parent = path.parent().ok_or_else(|| io::Error::other("preferences path has no parent"))?;
        std::fs::create_dir_all(parent)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer(&mut file, self)?;
        file.flush()?;
        file.persist(path)?;
        Ok(())
    }
}

fn optional_preference<'de, D, T>(value: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    Ok(serde_json::from_value(serde_json::Value::deserialize(value)?).unwrap_or_default())
}

fn load_at(path: &Path) -> io::Result<Preferences> {
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_optional_preferences_do_not_erase_the_server_address() {
        let saved: Preferences = serde_json::from_str(
            r#"{"server":"https://chat.example.test","email":"member@example.test","auto_updates":"yes","dark":"yes"}"#,
        )
        .unwrap();
        assert_eq!(saved.server, "https://chat.example.test");
        assert!(!saved.auto_updates);
        assert_eq!(saved.dark, None);
    }

    #[test]
    fn settings_round_trip_and_replace_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config/preferences.json");
        assert!(load_at(&path).is_err());
        let mut preferences = Preferences {
            server: "https://chat.example.test".into(),
            email: "member@example.test".into(),
            auto_updates: true,
            dark: Some(true),
        };
        preferences.save_at(&path).unwrap();
        preferences.email = "other@example.test".into();
        preferences.save_at(&path).unwrap();
        let loaded = load_at(&path).unwrap();
        assert_eq!(loaded.server, preferences.server);
        assert_eq!(loaded.email, preferences.email);
        assert!(loaded.auto_updates);
        assert_eq!(loaded.dark, Some(true));
    }
}
