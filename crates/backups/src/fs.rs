//! Files and folders only the server's account can read, as the data
//! folder's are ([ops.md](../../../specs/ops.md#security)): 0600 and 0700 on
//! Unix. On Windows the data folder's permissions, inherited, keep what's
//! in it private, and a backup, which may go to any folder, has an access
//! list of its own ([`acl`]).

#[cfg(windows)]
pub mod acl;

use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;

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
pub fn private_file(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    let _ = std::fs::remove_file(path);
    OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
}

#[cfg(not(unix))]
pub fn private_file(path: &Path) -> io::Result<File> {
    let _ = std::fs::remove_file(path);
    OpenOptions::new().write(true).create_new(true).open(path)
}

/// A new backup file, replacing a partial one left by a crash: as
/// [`private_file`], and on Windows, where it may be in a folder others
/// read (a share, or a disk's own), the server's account's alone (and the
/// folder owner's: [`acl`]). No one else can open it until it is, so no
/// one holds it open to read it as it's written.
#[cfg(windows)]
pub fn backup_file(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    let _ = std::fs::remove_file(path);
    let file = OpenOptions::new().write(true).create_new(true).access_mode(acl::ACCESS).share_mode(0).open(path)?;
    let folder = path.parent().unwrap_or_else(|| Path::new("."));
    // A share that can't keep an access list still takes the backup, as one
    // that ignores 0600 does on Unix, and the log says so.
    if let Err(err) = acl::owner_only(&file, folder) {
        tracing::warn!("the backup {} can't be made the server's account's alone: {err}", path.display());
    }
    Ok(file)
}

#[cfg(not(windows))]
pub fn backup_file(path: &Path) -> io::Result<File> {
    private_file(path)
}

/// A file to lock, made private if it isn't there; one already there
/// (another run's) is opened as it is, never replaced.
#[cfg(unix)]
pub fn lock_file(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new().write(true).create(true).truncate(false).mode(0o600).open(path)
}

#[cfg(not(unix))]
pub fn lock_file(path: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create(true).truncate(false).open(path)
}

#[cfg(unix)]
pub fn make_private(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}

#[cfg(not(unix))]
pub fn make_private(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// Saves the folder holding `path`, so a rename into it survives a power
/// cut. Windows has no such call for folders; NTFS journals the rename.
#[cfg(unix)]
pub fn sync_dir(path: &Path) -> io::Result<()> {
    match path.parent() {
        Some(dir) => File::open(dir)?.sync_all(),
        None => Ok(()),
    }
}

#[cfg(not(unix))]
pub fn sync_dir(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// Writes `bytes` to `to` whole or not at all: to a new private file
/// beside it, then renamed.
pub fn write_private(to: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let mut partial = to.as_os_str().to_owned();
    partial.push(".new");
    let partial = std::path::PathBuf::from(partial);
    let mut file = private_file(&partial)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&partial, to)?;
    sync_dir(to)
}
