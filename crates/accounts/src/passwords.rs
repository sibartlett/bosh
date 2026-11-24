//! Passwords ([accounts.md](../../../specs/accounts.md#passwords)): what
//! one may be, and hashing and checking them with Argon2id, a few at a
//! time, off the async threads.

use std::sync::Arc;
use std::time::Duration;

use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use argon2::{Algorithm, Argon2, Params, Version};
use tokio::sync::Semaphore;

/// The shortest password, in characters.
pub const PASSWORD_AT_LEAST: usize = 8;
/// The longest, so a check's work stays bounded.
pub const PASSWORD_AT_MOST: usize = 256;
/// Checks or hashes at once: each holds Argon2's memory.
const AT_ONCE: usize = 2;
/// How long a check waits for its turn before the server says it's busy.
const TURN_WAIT: Duration = Duration::from_secs(10);
/// Argon2id with OWASP's first choice: 19 MiB, two passes, one lane.
const MEMORY_KIB: u32 = 19 * 1024;
const PASSES: u32 = 2;
const LANES: u32 = 1;
const SALT_LEN: usize = 16;
/// A hash no password matches, checked for names with no account, so they
/// take as long as real ones. Made with the parameters above (a test
/// checks), and fixed, so even the first check after a start costs the
/// same.
const DECOY: &str = "$argon2id$v=19$m=19456,t=2,p=1$WlpaWlpaWlpaWlpaWlpaWg$URSXByywADKbRt7e3V3UuOO4LMv3rVcc/aPn1r+AjvU";

/// Passwords people choose most, at least 8 characters, compared ignoring
/// case.
const COMMON: &str = include_str!("common-passwords.txt");

/// Why a password can't be used. Never says what it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum WeakPassword {
    #[error("a password needs at least {PASSWORD_AT_LEAST} characters")]
    TooShort,
    #[error("a password can have at most {PASSWORD_AT_MOST} characters")]
    TooLong,
    #[error("a password can't be the sign-in name")]
    IsTheName,
    #[error("that password is one of the most common: choose another")]
    Common,
}

/// Checks that `password` may be used by the account called `name`.
pub fn check_password(password: &str, name: &str) -> Result<(), WeakPassword> {
    let chars = password.chars().count();
    if chars < PASSWORD_AT_LEAST {
        return Err(WeakPassword::TooShort);
    }
    if chars > PASSWORD_AT_MOST {
        return Err(WeakPassword::TooLong);
    }
    if password.trim().to_lowercase() == name.trim().to_lowercase() {
        return Err(WeakPassword::IsTheName);
    }
    let lower = password.trim().to_lowercase();
    if COMMON.lines().map(str::trim).any(|common| common == lower) {
        return Err(WeakPassword::Common);
    }
    Ok(())
}

/// Hashing couldn't happen now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum HashError {
    #[error("the server is checking too many passwords: try again in a moment")]
    Busy,
    #[error("the password couldn't be hashed")]
    Failed,
}

/// Hashes and checks passwords, a few at a time. Cheap to clone.
#[derive(Clone)]
pub struct Passwords {
    turns: Arc<Semaphore>,
}

impl Default for Passwords {
    fn default() -> Self {
        Self::new()
    }
}

fn argon2() -> Result<Argon2<'static>, HashError> {
    let params = Params::new(MEMORY_KIB, PASSES, LANES, None).map_err(|_| HashError::Failed)?;
    Ok(Argon2::new(Algorithm::Argon2id, Version::V0x13, params))
}

impl Passwords {
    pub fn new() -> Self {
        Self { turns: Arc::new(Semaphore::new(AT_ONCE)) }
    }

    /// Runs `work` on a blocking thread when a turn is free.
    async fn in_turn<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static) -> Result<T, HashError> {
        let turn = tokio::time::timeout(TURN_WAIT, self.turns.clone().acquire_owned())
            .await
            .map_err(|_| HashError::Busy)?
            .map_err(|_| HashError::Busy)?;
        let answer = tokio::task::spawn_blocking(move || {
            let answer = work();
            drop(turn);
            answer
        })
        .await;
        answer.map_err(|_| HashError::Failed)
    }

    /// `password`'s hash, as a PHC string, with `salt`.
    pub async fn hash(&self, password: &str, salt: [u8; SALT_LEN]) -> Result<String, HashError> {
        let password = password.to_owned();
        self.in_turn(move || {
            let hash = argon2()?.hash_password_with_salt(password.as_bytes(), &salt).map_err(|_| HashError::Failed)?;
            Ok(hash.to_string())
        })
        .await?
    }

    /// Whether `password` matches `hash`. With no hash (no such account,
    /// or none set), it's checked against the decoy and never matches.
    pub async fn verify(&self, password: &str, hash: Option<&str>) -> Result<bool, HashError> {
        let (hash, real) = match hash {
            Some(hash) => (hash.to_owned(), true),
            None => (DECOY.to_owned(), false),
        };
        let password = password.to_owned();
        let matches = self
            .in_turn(move || {
                argon2().is_ok_and(|a| PasswordVerifier::<str>::verify_password(&a, password.as_bytes(), &hash).is_ok())
            })
            .await?;
        Ok(real && matches)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_password_may_be() {
        assert_eq!(check_password("short", "sam"), Err(WeakPassword::TooShort));
        assert_eq!(check_password(&"x".repeat(257), "sam"), Err(WeakPassword::TooLong));
        assert_eq!(check_password("SamSmith1", "samsmith1"), Err(WeakPassword::IsTheName));
        assert_eq!(check_password("Password1", "sam"), Err(WeakPassword::Common));
        assert_eq!(check_password(" password1 ", "sam"), Err(WeakPassword::Common), "spaces around don't hide it");
        assert_eq!(check_password("correct horse battery", "sam"), Ok(()));
        assert_eq!(check_password("ééééééé", "sam"), Err(WeakPassword::TooShort), "characters, not bytes");
    }

    #[tokio::test]
    async fn the_decoy_is_made_with_the_same_parameters() {
        let made = Passwords::new().hash("no password is this one", [0x5a; SALT_LEN]).await.unwrap();
        assert_eq!(made, DECOY, "so it costs what a real check does");
    }

    #[tokio::test]
    async fn a_hash_matches_only_its_password() {
        let passwords = Passwords::new();
        let hash = passwords.hash("correct horse", [1; SALT_LEN]).await.unwrap();
        assert!(hash.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"), "{hash}");
        assert!(passwords.verify("correct horse", Some(&hash)).await.unwrap());
        assert!(!passwords.verify("Correct horse", Some(&hash)).await.unwrap());
        assert!(!passwords.verify("no password is this one", None).await.unwrap(), "the decoy never matches");
        assert!(!passwords.verify("x", Some("not a hash")).await.unwrap());
    }
}
