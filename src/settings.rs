//! The plugin's settings, stored as JSON in its OBS config directory
//! (`obs_module_config_path("settings.json")`), except the password, which
//! lives in the operating system's credential store (`obs_rs::secret`).

use std::collections::BTreeSet;
use std::fmt;
use std::io;
use std::path::Path;

use restreamer::Credentials;
use serde::{Deserialize, Serialize};

/// What the user entered in the dock's settings panel, plus automation.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Restreamer URL, e.g. `http://restreamer.example:8080`.
    pub server_url: String,
    /// Restreamer login.
    pub username: String,
    /// Restreamer password. Kept in the credential store, never written to
    /// the file; still read from it once to migrate older settings files.
    #[serde(skip_serializing)]
    pub password: String,
    /// Egress process ids started with OBS's stream and stopped with it.
    pub auto_egresses: BTreeSet<String>,
}

impl fmt::Debug for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Settings")
            .field("server_url", &self.server_url)
            .field("username", &self.username)
            .field(
                "password",
                &(!self.password.is_empty()).then_some("<redacted>"),
            )
            .field("auto_egresses", &self.auto_egresses)
            .finish()
    }
}

/// The server to connect to, if the settings name one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    pub url: String,
    pub credentials: Credentials,
}

impl Settings {
    /// `None` until a URL is entered.
    pub fn connection(&self) -> Option<Connection> {
        let url = self.server_url.trim();
        (!url.is_empty()).then(|| Connection {
            url: url.to_owned(),
            credentials: Credentials {
                username: self.username.trim().to_owned(),
                password: self.password.clone(),
            },
        })
    }

    /// Reads `path` and the password from the credential store. A password
    /// still in the file (older versions kept it there) is moved to the
    /// store and the file rewritten without it.
    pub fn load_with_secret(path: &Path) -> io::Result<Self> {
        let mut settings = Self::load(path)?;
        if settings.password.is_empty() {
            match secrets().get(&settings.account()) {
                Ok(password) => settings.password = password.unwrap_or_default(),
                Err(err) => log::warn!("[restreamer] could not read the stored password: {err}"),
            }
        } else {
            settings.save_with_secret(path)?;
            log::info!("[restreamer] moved the password from settings.json to the password store");
        }
        Ok(settings)
    }

    /// Writes the password to the credential store and the rest to `path`.
    /// The file is only written once the password is safely stored, so a
    /// failing store never loses it.
    pub fn save_with_secret(&self, path: &Path) -> io::Result<()> {
        secrets()
            .set(&self.account(), &self.password)
            .map_err(io::Error::other)?;
        self.save(path)
    }

    /// Removes this login's password from the credential store, e.g. after
    /// the server or username changed.
    pub fn forget_secret(&self) {
        if let Err(err) = secrets().delete(&self.account()) {
            log::warn!("[restreamer] could not remove the old stored password: {err}");
        }
    }

    /// The credential-store account of this login.
    fn account(&self) -> String {
        format!("{}@{}", self.username, self.server_url)
    }

    /// Reads `path`; a missing file gives the defaults.
    fn load(path: &Path) -> io::Result<Self> {
        obs_rs::settings::load(path)
    }

    /// Writes `path` without the password (see `obs_rs::settings::save`).
    pub fn save(&self, path: &Path) -> io::Result<()> {
        obs_rs::settings::save(path, self)
    }
}

/// The plugin's entries in the OS credential store.
fn secrets() -> obs_rs::secret::Store {
    obs_rs::secret::Store::new("obs-restreamer")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_without_the_password_and_defaults_when_missing() {
        let dir = std::env::temp_dir().join(format!("obs-restreamer-test-{}", std::process::id()));
        let path = dir.join("nested").join("settings.json");
        assert_eq!(Settings::load(&path).unwrap(), Settings::default());
        let settings = Settings {
            server_url: "http://restreamer.example:8080".into(),
            username: "admin".into(),
            password: "pw".into(),
            auto_egresses: BTreeSet::from(["restreamer-ui:egress:youtube:x".to_owned()]),
        };
        settings.save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            !text.contains("password"),
            "the password is never written: {text}"
        );
        let loaded = Settings::load(&path).unwrap();
        assert_eq!(loaded.password, "");
        assert_eq!(
            loaded,
            Settings {
                password: String::new(),
                ..settings
            }
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn connection_needs_a_url_and_trims() {
        assert!(Settings::default().connection().is_none());
        let settings = Settings {
            server_url: "  http://restreamer.example ".into(),
            username: " admin ".into(),
            password: " keep spaces ".into(),
            ..Settings::default()
        };
        let connection = settings.connection().unwrap();
        assert_eq!(connection.url, "http://restreamer.example");
        assert_eq!(connection.credentials.username, "admin");
        assert_eq!(connection.credentials.password, " keep spaces ");
    }

    #[test]
    fn legacy_password_in_the_file_is_still_read_for_migration() {
        let legacy: Settings =
            serde_json::from_str(r#"{"server_url":"http://h","username":"u","password":"old"}"#)
                .unwrap();
        assert_eq!(legacy.password, "old");
    }

    #[test]
    fn debug_hides_the_password() {
        let settings = Settings {
            password: "hunter2".into(),
            ..Settings::default()
        };
        assert!(!format!("{settings:?}").contains("hunter2"));
    }
}
