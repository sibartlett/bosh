//! Files and folders only the server's account can read, as the data
//! folder's are ([ops.md](../../../specs/ops.md#security)): 0600 and 0700 on
//! Unix, and on Windows an access list for the account alone ([`acl`]).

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

/// On Windows, the folder made is the account's alone; one already there
/// keeps its own, as on Unix.
#[cfg(windows)]
pub fn create_private_dir(path: &Path) -> io::Result<()> {
    let there = path.is_dir();
    std::fs::create_dir_all(path)?;
    if !there {
        owner_only(path, true);
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
pub fn create_private_dir(path: &Path) -> io::Result<()> {
    std::fs::create_dir_all(path)
}

/// Makes `path` the account's alone on Windows, before anything's written
/// to it. A folder that can't keep an access list (a share from a NAS that
/// ignores them) still takes the file, as a share that ignores 0600 does on
/// Unix, and the log says so.
#[cfg(windows)]
fn owner_only(path: &Path, folder: bool) {
    if let Err(err) = acl::owner_only(path, folder) {
        tracing::warn!("{} can't be made readable by the server's account alone: {err}", path.display());
    }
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
    let file = OpenOptions::new().write(true).create_new(true).open(path)?;
    #[cfg(windows)]
    owner_only(path, false);
    Ok(file)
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
    let there = path.exists();
    let file = OpenOptions::new().write(true).create(true).truncate(false).open(path)?;
    #[cfg(windows)]
    if !there {
        owner_only(path, false);
    }
    #[cfg(not(windows))]
    let _ = there;
    Ok(file)
}

#[cfg(unix)]
pub fn make_private(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}

#[cfg(windows)]
pub fn make_private(path: &Path) -> io::Result<()> {
    owner_only(path, false);
    Ok(())
}

#[cfg(not(any(unix, windows)))]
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
