//! Passwords live in the system keychain: Windows Credential Manager, macOS Keychain or Linux Secret Service.
//!
//! With a master password they are also encrypted before they go in there. A random key encrypts the passwords and the
//! master password only encrypts that key, so changing the master password rewrites one small file.
use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::{Aead, KeyInit, Payload},
};
use base64::{Engine, prelude::BASE64_STANDARD as B64};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

type Key = [u8; 32];
const MARK: &str = "dqt1:";

#[derive(Default)]
struct State {
    path: PathBuf,
    enabled: bool,
    key: Option<Key>,
}
static STATE: Mutex<State> = Mutex::new(State { path: PathBuf::new(), enabled: false, key: None });

#[derive(Serialize, Deserialize)]
struct Master {
    salt: String,
    /// The random key, encrypted with the master password.
    key: String,
}

fn seal(key: &Key, id: &str, text: &[u8]) -> String {
    let nonce: [u8; 12] = rand::random();
    let c = Aes256Gcm::new(key.into());
    let sealed =
        c.encrypt(&Nonce::from(nonce), Payload { msg: text, aad: id.as_bytes() }).expect("in-memory encryption");
    format!("{MARK}{}", B64.encode([&nonce[..], &sealed].concat()))
}
/// `id` is part of the check, so an entry cannot be swapped for the one of another session.
fn unseal(key: &Key, id: &str, sealed: &str) -> Option<Vec<u8>> {
    let b = B64.decode(sealed.strip_prefix(MARK)?).ok()?;
    let (nonce, msg) = b.split_first_chunk::<12>()?;
    Aes256Gcm::new(key.into()).decrypt(&Nonce::from(*nonce), Payload { msg, aad: id.as_bytes() }).ok()
}
fn derive(password: &str, salt: &[u8]) -> Key {
    let mut k = Key::default();
    // Argon2id with the crate's defaults, which follow the OWASP advice (19 MiB, 2 passes)
    argon2::Argon2::default().hash_password_into(password.as_bytes(), salt, &mut k).expect("valid lengths");
    k
}
fn wrap(password: &str, key: &Key) -> Master {
    let salt: [u8; 16] = rand::random();
    Master { salt: B64.encode(salt), key: seal(&derive(password, &salt), "master", key) }
}
fn unwrap(password: &str, m: &Master) -> Option<Key> {
    let salt = B64.decode(&m.salt).ok().filter(|s| s.len() >= 8)?;
    unseal(&derive(password, &salt), "master", &m.key)?.try_into().ok()
}
fn write(path: &Path, m: &Master) -> Result<(), String> {
    crate::store::write_atomic(path, &serde_json::to_vec_pretty(m).unwrap()).map_err(|e| e.to_string())
}
fn read(path: &Path) -> Result<Master, String> {
    let b = std::fs::read(path).map_err(|e| e.to_string())?;
    serde_json::from_slice(&b).map_err(|e| t!("Cannot read {0}", format!("{}: {e}", path.display())))
}

/// Call once at start.
pub fn setup(dir: &Path) {
    let path = dir.join("master.json");
    *STATE.lock().unwrap() = State { enabled: path.exists(), path, key: None };
}
#[derive(Serialize)]
pub struct Status {
    enabled: bool,
    locked: bool,
}
pub fn status() -> Status {
    let s = STATE.lock().unwrap();
    Status { enabled: s.enabled, locked: s.enabled && s.key.is_none() }
}
/// False if the password is wrong.
pub fn unlock(password: &str) -> Result<bool, String> {
    let path = STATE.lock().unwrap().path.clone();
    let key = unwrap(password, &read(&path)?);
    let ok = key.is_some();
    if ok {
        STATE.lock().unwrap().key = key
    }
    Ok(ok)
}
pub fn lock() {
    STATE.lock().unwrap().key = None
}
fn key() -> Result<Option<Key>, String> {
    let s = STATE.lock().unwrap();
    match (s.enabled, s.key) {
        (true, None) => Err(t!("The passwords are locked. Enter the master password first.")),
        (_, k) => Ok(k),
    }
}

/// Sets, changes or (when empty) removes the master password. `ids` are all sessions that may have a password.
pub fn set_master(password: &str, ids: &[String]) -> Result<(), String> {
    let old = key()?;
    let path = STATE.lock().unwrap().path.clone();
    match (old, password.is_empty()) {
        (None, true) => Ok(()),
        (Some(k), false) => write(&path, &wrap(password, &k)),
        (None, false) => {
            let k: Key = rand::random();
            // The file comes first: if anything stops halfway, both kinds of entries can still be read
            write(&path, &wrap(password, &k))?;
            {
                let mut s = STATE.lock().unwrap();
                (s.enabled, s.key) = (true, Some(k));
            }
            ids.iter().filter_map(|i| Some((i, get(i)?))).try_for_each(|(i, p)| set(i, &p))
        }
        (Some(_), true) => {
            for (i, p) in ids.iter().filter_map(|i| Some((i, get(i)?))) {
                store(i, &p)?
            }
            std::fs::remove_file(&path).map_err(|e| e.to_string())?;
            let mut s = STATE.lock().unwrap();
            (s.enabled, s.key) = (false, None);
            Ok(())
        }
    }
}

fn entry(id: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new("DevQN Term", id).map_err(|e| e.to_string())
}
fn store(id: &str, text: &str) -> Result<(), String> {
    entry(id)?.set_password(text).map_err(|e| t!("Could not save the password in the system keychain: {0}", e))
}

/// Whether a password is saved, even while locked.
pub fn has(id: &str) -> bool {
    entry(id).is_ok_and(|e| e.get_password().is_ok())
}
pub fn get(id: &str) -> Option<String> {
    let p = entry(id).ok()?.get_password().ok()?;
    if !p.starts_with(MARK) {
        return Some(p);
    }
    String::from_utf8(unseal(&key().ok()??, id, &p)?).ok()
}
pub fn set(id: &str, secret: &str) -> Result<(), String> {
    match key()? {
        Some(k) => store(id, &seal(&k, id, secret.as_bytes())),
        None => store(id, secret),
    }
}
/// The key for the contents in the history. It is made once. None without a keychain.
pub fn history_key() -> Option<Key> {
    let e = entry("history-key").ok()?;
    match e.get_password() {
        Ok(k) => B64.decode(k).ok()?.try_into().ok(),
        // Only if there is none: a new key would make the old contents unreadable
        Err(keyring::Error::NoEntry) => {
            let k: Key = rand::random();
            e.set_password(&B64.encode(k)).ok().map(|_| k)
        }
        Err(_) => None,
    }
}
pub fn delete(id: &str) -> Result<(), String> {
    match entry(id)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

#[test]
fn master_password_protects_the_key() {
    let k: Key = rand::random();
    let m = wrap("đúng mật khẩu", &k);
    assert_eq!(unwrap("đúng mật khẩu", &m), Some(k));
    assert_eq!(unwrap("sai", &m), None);
    let s = seal(&k, "a", "bí mật".as_bytes());
    assert_eq!(unseal(&k, "a", &s).unwrap(), "bí mật".as_bytes());
    assert_ne!(s, seal(&k, "a", "bí mật".as_bytes()));
    assert!(unseal(&k, "b", &s).is_none());
    assert!(unseal(&rand::random(), "a", &s).is_none());
}
