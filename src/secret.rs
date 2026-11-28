//! The Restreamer password in the operating system's credential store:
//! Windows Credential Manager, or the Secret Service (GNOME Keyring, the
//! KDE wallet) on Linux. Entries are keyed by `username@server URL`.

use keyring_core::{Entry, Error};

const SERVICE: &str = "obs-restreamer";

/// Selects the platform's credential store. Call once at load.
pub fn init() {
    match platform::store() {
        Ok(store) => {
            keyring_core::set_default_store(store);
            log::info!("[restreamer] password store: {}", platform::NAME);
        }
        Err(err) => log::warn!(
            "[restreamer] no password store ({}): {err}; the password is kept for this session only",
            platform::NAME
        ),
    }
}

fn entry(server_url: &str, username: &str) -> Result<Entry, Error> {
    Entry::new(SERVICE, &format!("{username}@{server_url}"))
}

/// The stored password, or `None` if there is none.
pub fn get(server_url: &str, username: &str) -> Result<Option<String>, Error> {
    match entry(server_url, username)?.get_password() {
        Ok(password) => Ok(Some(password)),
        Err(Error::NoEntry) => Ok(None),
        Err(err) => Err(err),
    }
}

/// Stores `password`; an empty one deletes the entry.
pub fn set(server_url: &str, username: &str, password: &str) -> Result<(), Error> {
    if password.is_empty() {
        return delete(server_url, username);
    }
    entry(server_url, username)?.set_password(password)
}

/// Removes the entry; a missing one is not an error.
pub fn delete(server_url: &str, username: &str) -> Result<(), Error> {
    match entry(server_url, username)?.delete_credential() {
        Ok(()) | Err(Error::NoEntry) => Ok(()),
        Err(err) => Err(err),
    }
}

#[cfg(windows)]
mod platform {
    pub const NAME: &str = "Windows Credential Manager";

    pub fn store() -> keyring_core::Result<std::sync::Arc<keyring_core::CredentialStore>> {
        Ok(windows_native_keyring_store::Store::new()?)
    }
}

#[cfg(target_os = "linux")]
mod platform {
    pub const NAME: &str = "Secret Service";

    pub fn store() -> keyring_core::Result<std::sync::Arc<keyring_core::CredentialStore>> {
        Ok(zbus_secret_service_keyring_store::Store::new()?)
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod platform {
    pub const NAME: &str = "none on this platform";

    pub fn store() -> keyring_core::Result<std::sync::Arc<keyring_core::CredentialStore>> {
        Err(keyring_core::Error::NoStorageAccess(
            "no credential store wired up for this platform".into(),
        ))
    }
}
