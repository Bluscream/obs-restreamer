//! The plugin's settings, stored as JSON in its OBS config directory
//! (`obs_module_config_path("settings.json")`).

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
    /// Restreamer password, stored as plain text like OBS stores stream keys.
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

    /// Reads `path`; a missing file gives the defaults.
    pub fn load(path: &Path) -> io::Result<Self> {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(err),
        }
    }

    /// Writes `path` (creating its directory) via a temporary file, so a
    /// crash never leaves half a file behind.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        write_private(&tmp, &json)?;
        std::fs::rename(&tmp, path)
    }
}

/// Writes a file only the current user can read: it holds a password.
#[cfg(unix)]
fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(bytes)
}

/// On Windows the per-user profile directory already restricts access.
#[cfg(not(unix))]
fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    std::fs::write(path, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_defaults_when_missing() {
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
        assert_eq!(Settings::load(&path).unwrap(), settings);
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
    fn debug_hides_the_password() {
        let settings = Settings {
            password: "hunter2".into(),
            ..Settings::default()
        };
        assert!(!format!("{settings:?}").contains("hunter2"));
    }
}
