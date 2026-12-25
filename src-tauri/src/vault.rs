//! Passwords live in the system keychain: Windows Credential Manager, macOS Keychain or Linux Secret Service.
fn entry(id: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new("DevQN Term", id).map_err(|e| e.to_string())
}

pub fn get(id: &str) -> Option<String> {
    entry(id).ok()?.get_password().ok()
}
pub fn set(id: &str, secret: &str) -> Result<(), String> {
    entry(id)?.set_password(secret).map_err(|e| t!("Could not save the password in the system keychain: {0}", e))
}
pub fn delete(id: &str) -> Result<(), String> {
    match entry(id)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}
