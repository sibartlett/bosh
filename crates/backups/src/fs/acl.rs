//! Owner-only backups on Windows, as 0600 is on Unix: each backup on a
//! local disk is made with an access list of its own (taking nothing from
//! the folder it's in) that lets the server's account, the system and
//! administrators (who, like root, can take any file anyway) do everything,
//! and no one else anything. It's on the file from the moment it exists, so
//! no one opens it first. A share's server doesn't know this computer's
//! accounts, so a backup on one takes the share's permissions.
//!
//! `unsafe` here is calls into Windows' security and file API, which have
//! no safe wrapper among the crates the project takes (deny.toml); each
//! block says why it's sound.
#![allow(unsafe_code)]

use std::fs::File;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::FromRawHandle;
use std::path::Path;

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_SUCCESS, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE, LocalFree, WIN32_ERROR,
};
use windows_sys::Win32::Security::Authorization::{
    EXPLICIT_ACCESS_W, NO_MULTIPLE_TRUSTEE, SET_ACCESS, SetEntriesInAclW, TRUSTEE_IS_SID, TRUSTEE_IS_UNKNOWN, TRUSTEE_W,
};
use windows_sys::Win32::Security::{
    ACL, CreateWellKnownSid, GetTokenInformation, InitializeSecurityDescriptor, NO_INHERITANCE, PSID,
    SE_DACL_PROTECTED, SECURITY_ATTRIBUTES, SECURITY_DESCRIPTOR, SECURITY_MAX_SID_SIZE, SetSecurityDescriptorControl,
    SetSecurityDescriptorDacl, TOKEN_QUERY, TOKEN_USER, TokenUser, WELL_KNOWN_SID_TYPE, WinBuiltinAdministratorsSid,
    WinLocalSystemSid,
};
use windows_sys::Win32::Storage::FileSystem::{
    CREATE_NEW, CreateFileW, FILE_ALL_ACCESS, FILE_ATTRIBUTE_NORMAL, GetDriveTypeW, GetVolumePathNameW,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// `SECURITY_DESCRIPTOR_REVISION`.
const REVISION: u32 = 1;
/// `GetDriveTypeW`'s answer for a network drive.
const DRIVE_REMOTE: u32 = 4;

fn error(code: WIN32_ERROR) -> io::Error {
    io::Error::from_raw_os_error(i32::try_from(code).unwrap_or(i32::MAX))
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

/// Whether `folder` is on a share: a UNC path, or a drive that's one.
pub fn remote(folder: &Path) -> bool {
    let text = folder.as_os_str().to_string_lossy();
    let unc = match text.strip_prefix(r"\\?\") {
        Some(rest) => rest.get(..4).is_some_and(|unc| unc.eq_ignore_ascii_case(r"UNC\")),
        None => text.starts_with(r"\\") && !text.starts_with(r"\\.\"),
    };
    if unc {
        return true;
    }
    let name = wide(folder);
    let mut root = vec![0_u16; name.len().max(260) + 1];
    let length = u32::try_from(root.len()).unwrap_or(u32::MAX);
    // SAFETY: `name` ends in a NUL; `root` holds `length` characters, and
    // the call writes no more than that, ending in a NUL.
    if unsafe { GetVolumePathNameW(name.as_ptr(), root.as_mut_ptr(), length) } == 0 {
        return false;
    }
    // SAFETY: `root` holds the NUL-ended volume path just written.
    unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_REMOTE }
}

/// The process's own account, as the `TOKEN_USER` Windows answers, in a
/// buffer of `u64`s so it's aligned as the structure needs.
fn token_user() -> io::Result<Vec<u64>> {
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: the current process's pseudo-handle needs no closing, and
    // `token` is a local the call writes the opened handle to.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut length = 0_u32;
    // SAFETY: with no buffer, the call only writes the length it needs to
    // `length`, a local (and fails, as expected, for the buffer's size).
    unsafe { GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut length) };
    let mut buffer = vec![0_u64; usize::try_from(length).unwrap_or(0).div_ceil(8)];
    let read = length > 0
        // SAFETY: `buffer` holds at least `length` bytes, aligned to 8,
        // which `TOKEN_USER` needs; the call writes no more than `length`.
        && unsafe { GetTokenInformation(token, TokenUser, buffer.as_mut_ptr().cast(), length, &mut length) } != 0;
    let result = if read { Ok(buffer) } else { Err(io::Error::last_os_error()) };
    // SAFETY: `token` was opened above and is closed once, here.
    unsafe { CloseHandle(token) };
    result
}

/// A well-known group's SID, in a buffer aligned and large enough for any.
fn well_known(kind: WELL_KNOWN_SID_TYPE) -> io::Result<Vec<u64>> {
    let mut buffer = vec![0_u64; usize::try_from(SECURITY_MAX_SID_SIZE).unwrap_or(68).div_ceil(8)];
    let mut size = SECURITY_MAX_SID_SIZE;
    // SAFETY: `buffer` holds `size` bytes, the most any SID needs, and the
    // call writes no more; these SIDs need no domain.
    let made = unsafe { CreateWellKnownSid(kind, std::ptr::null_mut(), buffer.as_mut_ptr().cast(), &mut size) };
    if made == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(buffer)
}

/// An access list Windows allocated, freed when this goes.
struct Acl(*mut ACL);

impl Drop for Acl {
    fn drop(&mut self) {
        // SAFETY: allocated by `SetEntriesInAclW`, freed once, here.
        unsafe { LocalFree(self.0.cast()) };
    }
}

fn full_control(sid: PSID) -> EXPLICIT_ACCESS_W {
    EXPLICIT_ACCESS_W {
        grfAccessPermissions: FILE_ALL_ACCESS,
        grfAccessMode: SET_ACCESS,
        grfInheritance: NO_INHERITANCE,
        Trustee: TRUSTEE_W {
            pMultipleTrustee: std::ptr::null_mut(),
            MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_UNKNOWN,
            ptstrName: sid.cast(),
        },
    }
}

/// The list: full control for this process's account, the system and
/// administrators, and nothing for anyone else.
fn account_alone() -> io::Result<Acl> {
    let user = token_user()?;
    let mut system = well_known(WinLocalSystemSid)?;
    let mut administrators = well_known(WinBuiltinAdministratorsSid)?;
    // SAFETY: `user` holds the `TOKEN_USER` Windows wrote, aligned; its SID
    // points into the same buffer, which lives to the end of this function.
    let sid = unsafe { (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    let entries =
        [full_control(sid), full_control(system.as_mut_ptr().cast()), full_control(administrators.as_mut_ptr().cast())];
    let mut acl: *mut ACL = std::ptr::null_mut();
    // SAFETY: the entries are read during the call (their SIDs kept alive
    // by `user`, `system` and `administrators`), with no list to add to;
    // the list Windows allocates holds copies of the SIDs, and is written
    // to `acl`, freed by `Acl`.
    let made = unsafe { SetEntriesInAclW(3, entries.as_ptr(), std::ptr::null(), &mut acl) };
    if made != ERROR_SUCCESS {
        return Err(error(made));
    }
    Ok(Acl(acl))
}

/// Makes the new file `path`, to write, with [`account_alone`]'s list from
/// the start, and opened by no one else while this has it. A file system
/// with no access lists (FAT) makes it as any.
pub fn create(path: &Path) -> io::Result<File> {
    let acl = account_alone()?;
    let mut descriptor = SECURITY_DESCRIPTOR::default();
    let pointer: *mut SECURITY_DESCRIPTOR = &mut descriptor;
    // SAFETY: `descriptor` is a local, large enough, that lives (as do
    // `acl` and `name`) until `CreateFileW` has returned; it's set up as an
    // absolute descriptor pointing at `acl`, which isn't freed before then.
    let ready = unsafe {
        InitializeSecurityDescriptor(pointer.cast(), REVISION) != 0
            && SetSecurityDescriptorDacl(pointer.cast(), 1, acl.0, 0) != 0
            && SetSecurityDescriptorControl(pointer.cast(), SE_DACL_PROTECTED, SE_DACL_PROTECTED) != 0
    };
    if !ready {
        return Err(io::Error::last_os_error());
    }
    let attributes = SECURITY_ATTRIBUTES {
        nLength: u32::try_from(size_of::<SECURITY_ATTRIBUTES>()).unwrap_or(0),
        lpSecurityDescriptor: pointer.cast(),
        bInheritHandle: 0,
    };
    let name = wide(path);
    // SAFETY: `name` ends in a NUL; `attributes` and what it points to are
    // alive for the call; no template file. Sharing 0: no one else opens
    // it while the handle's open.
    let handle = unsafe {
        CreateFileW(
            name.as_ptr(),
            GENERIC_WRITE,
            0,
            &attributes,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `handle` is a file handle just opened, owned by nothing else;
    // the `File` takes it, and closes it once.
    Ok(unsafe { File::from_raw_handle(handle) })
}

#[cfg(test)]
mod tests {
    use std::fs::OpenOptions;
    use std::io::Write;
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::Path;

    #[test]
    fn a_backup_is_the_accounts_alone_from_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bosh-a.backup.partial");
        let mut file = crate::fs::backup_file(&path).unwrap();
        file.write_all(b"written by the account").unwrap();
        assert!(OpenOptions::new().read(true).share_mode(7).open(&path).is_err(), "no one else opens it meanwhile");
        drop(file);
        let out = std::process::Command::new("icacls").arg(&path).output().unwrap();
        assert!(out.status.success());
        let acl = String::from_utf8_lossy(&out.stdout);
        // The account, the system and administrators (two when the account
        // is one of those), full control, nothing taken from the folder.
        let entries = acl.matches(":(").count();
        assert!((2..=3).contains(&entries), "{acl}");
        assert_eq!(acl.matches(":(F)").count(), entries, "{acl}");
        assert!(!acl.contains("(I)"), "{acl}");
        assert_eq!(std::fs::read(&path).unwrap(), b"written by the account");
        assert!(crate::fs::backup_file(&path).is_ok(), "a partial left by a crash is replaced");
    }

    #[test]
    fn shares_are_told_from_local_disks() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!super::remote(dir.path()));
        assert!(super::remote(Path::new(r"\\nas.invalid\backups")));
        assert!(super::remote(Path::new(r"\\?\UNC\nas.invalid\backups")));
        assert!(!super::remote(Path::new(r"\\?\C:\backups")));
    }
}
