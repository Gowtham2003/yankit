//! The key of an encrypted history in the desktop's password store: KWallet,
//! GNOME Keyring or anything else with the Secret Service interface.

use std::collections::HashMap;

use yankit_store::Key;
use secret_service::{EncryptionType, Error, SecretService};

const APPLICATION: &str = "io.github.gowtham2003.yankit";
const NOT_RUNNING: &str = "no password store (KWallet or GNOME Keyring) is running";

pub enum Found {
    Key(Key),
    /// Locked, or its owner declined to unlock it.
    Locked,
    /// It is open, and the key is not there.
    Missing,
    Unavailable(String),
}

fn attributes(check: &str) -> HashMap<&str, &str> {
    HashMap::from([("application", APPLICATION), ("key", check)])
}

fn explain(e: Error) -> String {
    match e {
        Error::Unavailable => NOT_RUNNING.into(),
        Error::Zbus(zbus::Error::MethodError(name, ..)) if name.ends_with(".ServiceUnknown") => NOT_RUNNING.into(),
        Error::ZbusFdo(zbus::fdo::Error::ServiceUnknown(_)) => NOT_RUNNING.into(),
        Error::Locked => "the password store is locked".into(),
        Error::Prompt => "the password store was not unlocked".into(),
        Error::NoResult => "the password store has no default keyring".into(),
        e => format!("password store: {e}"),
    }
}

/// Look for the key whose [`Key::check`] is `check`. With `ask`, the password
/// store may show its dialog.
pub async fn load(check: &str, ask: bool) -> Found {
    let found = async {
        let service = SecretService::connect(EncryptionType::Dh).await?;
        let items = service.search_items(attributes(check)).await?;
        if let Some(item) = items.unlocked.first() {
            return Ok(from_secret(item.get_secret().await?, check));
        }
        if let Some(item) = items.locked.first() {
            if !ask {
                return Ok(Found::Locked);
            }
            item.unlock().await?;
            return Ok(from_secret(item.get_secret().await?, check));
        }
        // KWallet does not search a closed wallet.
        let keyring = service.get_default_collection().await?;
        if !keyring.is_locked().await? {
            return Ok(Found::Missing);
        }
        if !ask {
            return Ok(Found::Locked);
        }
        keyring.unlock().await?;
        match keyring.search_items(attributes(check)).await?.first() {
            Some(item) => Ok(from_secret(item.get_secret().await?, check)),
            None => Ok(Found::Missing),
        }
    };
    match found.await {
        Ok(f) => f,
        Err(Error::Locked | Error::Prompt) => Found::Locked,
        Err(e) => Found::Unavailable(explain(e)),
    }
}

fn from_secret(secret: Vec<u8>, check: &str) -> Found {
    let secret = zeroize::Zeroizing::new(secret);
    let key = std::str::from_utf8(&secret).ok().and_then(|t| Key::from_recovery(t).ok());
    key.filter(|k| k.check() == check).map_or(Found::Missing, Found::Key)
}

/// Store the key and read it back. The password store may ask to be unlocked.
pub async fn save(key: &Key) -> Result<(), String> {
    let check = key.check();
    async {
        let service = SecretService::connect(EncryptionType::Dh).await?;
        let keyring = match service.get_default_collection().await {
            // Never used before: it asks for a password for the new one.
            Err(Error::NoResult) => service.create_collection("Default", "default").await?,
            r => r?,
        };
        if keyring.is_locked().await? {
            keyring.unlock().await?;
        }
        // As text, so password managers can show it as the recovery key.
        let text = key.recovery();
        keyring.create_item("yankit clipboard history", attributes(&check), text.as_bytes(), true, "text/plain").await?;
        Ok(())
    }
    .await
    .map_err(explain)?;
    match load(&check, false).await {
        Found::Key(_) => Ok(()),
        _ => Err("the password store did not keep the key".into()),
    }
}
