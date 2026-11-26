//! The data folder ([ops.md](../../../specs/ops.md#the-data-folder)): its
//! lock, so one server runs per folder, and the server's two keys
//! ([ops.md](../../../specs/ops.md#keys)).

use std::fmt;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use context::Random;

/// Held while the server runs.
pub const LOCK_FILE: &str = "bosh.lock";
/// The server's Ed25519 private key: its server id and iroh identity.
pub const IDENTITY_KEY: &str = "identity.key";
/// Encrypts the secrets kept in the database.
pub const SECRET_KEY: &str = "secret.key";
/// Both keys are 32 bytes, kept as they are.
const KEY_LEN: usize = 32;

#[derive(Debug, thiserror::Error)]
pub enum DataError {
    #[error("can't make the data folder {0}: {1}")]
    Create(PathBuf, #[source] io::Error),
    #[error("can't open {0}: {1}")]
    Open(PathBuf, #[source] io::Error),
    #[error("another Bosh{} uses the data folder {}", pid.map(|pid| format!(" (process {pid})")).unwrap_or_default(), folder.display())]
    Locked { folder: PathBuf, pid: Option<u32> },
    #[error("can't write {0}: {1}")]
    Write(PathBuf, #[source] io::Error),
    #[error(
        "{0} can be read by other accounts, and holds a key: let only the server's account read it \
         (`chmod 600 {0}`), then start again"
    )]
    Exposed(PathBuf),
    #[error(
        "{0} isn't a key ({1} bytes, not 32): restore it from a backup, or move it away to make a new one \
         (see the Keys section of the docs for what a new one loses)"
    )]
    NotAKey(PathBuf, usize),
}

/// The data folder, locked for this process until it's dropped. The
/// system lets go of the lock when the process ends, however it ends.
#[derive(Debug)]
pub struct DataFolder {
    path: PathBuf,
    _lock: File,
}

impl DataFolder {
    /// Make the folder if it's missing, keep it to the server's account
    /// (0700 on Unix, an existing folder too: the database and backups rely
    /// on it), and lock it, or say which process holds it.
    pub fn lock(path: &Path) -> Result<Self, DataError> {
        create_private_dir(path).map_err(|err| DataError::Create(path.to_owned(), err))?;
        make_dir_private(path).map_err(|err| DataError::Create(path.to_owned(), err))?;
        let lock_path = path.join(LOCK_FILE);
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(|err| DataError::Open(lock_path.clone(), err))?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                let mut holder = String::new();
                let pid = file.read_to_string(&mut holder).ok().and_then(|_| holder.trim().parse().ok());
                return Err(DataError::Locked { folder: path.to_owned(), pid });
            }
            Err(TryLockError::Error(err)) => return Err(DataError::Open(lock_path, err)),
        }
        // Who holds it, for the message above; only informative. Windows
        // locks the whole file, so there no other process can read it.
        let _ = file.set_len(0).and_then(|()| write!(file, "{}", std::process::id()));
        Ok(Self { path: path.to_owned(), _lock: file })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The server's keys if both are there, never making them: for a
    /// command beside the server.
    pub fn existing_keys(path: &Path) -> Result<Option<Keys>, DataError> {
        let (identity, secret) = (path.join(IDENTITY_KEY), path.join(SECRET_KEY));
        if !identity.exists() || !secret.exists() {
            return Ok(None);
        }
        let read = |path: &Path| {
            File::open(path).map_err(|err| DataError::Open(path.to_owned(), err)).and_then(|f| read_key(path, f))
        };
        Ok(Some(Keys { identity: read(&identity)?, secret: read(&secret)? }))
    }

    /// The server's keys, made at the first start.
    pub fn keys(&self, random: &dyn Random) -> Result<Keys, DataError> {
        Ok(Keys {
            identity: load_or_make_key(&self.path.join(IDENTITY_KEY), random)?,
            secret: load_or_make_key(&self.path.join(SECRET_KEY), random)?,
        })
    }
}

/// The server's two keys, kept apart so a new identity never touches the
/// secrets.
#[derive(Debug)]
pub struct Keys {
    pub identity: Key,
    pub secret: Key,
}

impl Keys {
    /// Both, for backups to seal with the passphrase.
    pub fn pair(&self) -> backups::KeyPair {
        backups::KeyPair::new(self.identity.0, self.secret.0)
    }
}

/// 32 secret bytes. Never printed: `Debug` shows only that it's a key.
#[derive(Clone, PartialEq, Eq)]
pub struct Key([u8; KEY_LEN]);

impl Key {
    /// The key's bytes, for what's derived from it.
    pub fn bytes(&self) -> &[u8; KEY_LEN] {
        &self.0
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key(…)")
    }
}

fn load_or_make_key(path: &Path, random: &dyn Random) -> Result<Key, DataError> {
    match File::open(path) {
        Ok(file) => read_key(path, file),
        Err(err) if err.kind() == io::ErrorKind::NotFound => make_key(path, random),
        Err(err) => Err(DataError::Open(path.to_owned(), err)),
    }
}

fn read_key(path: &Path, mut file: File) -> Result<Key, DataError> {
    if exposed(&file).map_err(|err| DataError::Open(path.to_owned(), err))? {
        return Err(DataError::Exposed(path.to_owned()));
    }
    let mut bytes = Vec::with_capacity(KEY_LEN);
    // One byte more than a key, to tell a longer file from a key.
    (&mut file)
        .take(KEY_LEN as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| DataError::Open(path.to_owned(), err))?;
    let len = bytes.len();
    bytes.try_into().map(Key).map_err(|_| DataError::NotAKey(path.to_owned(), len))
}

/// Written whole or not at all: to a new file beside it, then renamed, so
/// a crash never leaves half a key.
fn make_key(path: &Path, random: &dyn Random) -> Result<Key, DataError> {
    let mut key = [0; KEY_LEN];
    random.fill(&mut key);
    let fail = |err| DataError::Write(path.to_owned(), err);
    let mut partial = path.as_os_str().to_owned();
    partial.push(".new");
    let partial = PathBuf::from(partial);
    let mut file = private_file(&partial).map_err(fail)?;
    file.write_all(&key).and_then(|()| file.sync_all()).map_err(fail)?;
    drop(file);
    std::fs::rename(&partial, path).map_err(fail)?;
    sync_dir(path).map_err(fail)?;
    Ok(Key(key))
}

/// Saves the folder holding `path`, so a rename into it survives a power
/// cut. Windows has no such call for folders; NTFS journals the rename.
#[cfg(unix)]
fn sync_dir(path: &Path) -> io::Result<()> {
    match path.parent() {
        Some(dir) => File::open(dir)?.sync_all(),
        None => Ok(()),
    }
}

#[cfg(not(unix))]
fn sync_dir(_path: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(unix)]
pub fn create_private_dir(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(path)
}

#[cfg(not(unix))]
pub fn create_private_dir(path: &Path) -> io::Result<()> {
    std::fs::create_dir_all(path)
}

/// A new file only this account can read (0600 on Unix), replacing a
/// partial one left by a crash.
#[cfg(unix)]
fn private_file(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    let _ = std::fs::remove_file(path);
    OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
}

/// On Windows the data folder's permissions, inherited, keep it private.
#[cfg(not(unix))]
fn private_file(path: &Path) -> io::Result<File> {
    let _ = std::fs::remove_file(path);
    OpenOptions::new().write(true).create_new(true).open(path)
}

/// Let only this account into the folder `path` (0700 on Unix).
#[cfg(unix)]
fn make_dir_private(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if std::fs::metadata(path)?.permissions().mode() & 0o077 != 0 {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn make_dir_private(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// Whether accounts other than its owner can read or write the file.
#[cfg(unix)]
fn exposed(file: &File) -> io::Result<bool> {
    use std::os::unix::fs::PermissionsExt;
    Ok(file.metadata()?.permissions().mode() & 0o077 != 0)
}

#[cfg(not(unix))]
fn exposed(_file: &File) -> io::Result<bool> {
    Ok(false)
}

#[cfg(test)]
mod tests {
    use context::SeededRandom;

    use super::*;

    #[test]
    fn one_server_per_data_folder() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let first = DataFolder::lock(&data).unwrap();
        let err = DataFolder::lock(&data).unwrap_err();
        assert_eq!(
            err.to_string(),
            if cfg!(windows) {
                format!("another Bosh uses the data folder {}", data.display())
            } else {
                format!("another Bosh (process {}) uses the data folder {}", std::process::id(), data.display())
            }
        );
        drop(first);
        DataFolder::lock(&data).expect("let go with its holder");
    }

    #[cfg(unix)]
    #[test]
    fn the_folder_and_keys_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("a").join("data");
        let folder = DataFolder::lock(&data).unwrap();
        folder.keys(&SeededRandom::new(1)).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&data), 0o700);
        drop(folder);
        std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o755)).unwrap();
        let _folder = DataFolder::lock(&data).unwrap();
        assert_eq!(mode(&data), 0o700, "an existing folder is made private too");
        assert_eq!(mode(&data.join(IDENTITY_KEY)), 0o600);
        assert_eq!(mode(&data.join(SECRET_KEY)), 0o600);
    }

    #[test]
    fn keys_are_made_once_then_kept() {
        let dir = tempfile::tempdir().unwrap();
        let folder = DataFolder::lock(dir.path()).unwrap();
        let first = folder.keys(&SeededRandom::new(1)).unwrap();
        assert_ne!(first.identity, first.secret);
        let again = folder.keys(&SeededRandom::new(2)).unwrap();
        assert_eq!((first.identity, first.secret), (again.identity, again.secret));
        assert!(!dir.path().join("identity.key.new").exists());
    }

    #[test]
    fn a_file_that_isnt_a_key_stops_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let folder = DataFolder::lock(dir.path()).unwrap();
        folder.keys(&SeededRandom::new(1)).unwrap();
        let path = dir.path().join(SECRET_KEY);
        std::fs::write(&path, [7; 33]).unwrap();
        let err = folder.keys(&SeededRandom::new(1)).unwrap_err();
        assert!(matches!(err, DataError::NotAKey(_, 33)), "{err}");
        std::fs::write(&path, []).unwrap();
        assert!(matches!(folder.keys(&SeededRandom::new(1)), Err(DataError::NotAKey(_, 0))));
    }

    #[cfg(unix)]
    #[test]
    fn a_key_others_can_read_stops_the_start() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let folder = DataFolder::lock(dir.path()).unwrap();
        folder.keys(&SeededRandom::new(1)).unwrap();
        let path = dir.path().join(IDENTITY_KEY);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let err = folder.keys(&SeededRandom::new(1)).unwrap_err();
        assert!(matches!(err, DataError::Exposed(_)), "{err}");
        assert!(err.to_string().contains("chmod 600"), "{err}");
    }

    #[test]
    fn a_key_is_never_printed() {
        let key = Key([0xab; KEY_LEN]);
        assert_eq!(format!("{key:?}"), "Key(…)");
    }
}
