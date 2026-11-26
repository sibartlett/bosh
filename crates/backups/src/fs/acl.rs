//! Owner-only backups on Windows, as 0600 is on Unix: each backup is made
//! with an access list of its own (taking nothing from the folder it's in)
//! that lets the server's account do everything and no one else anything.
//! It's on the file from the moment it exists, so no one opens it first.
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
    ACL, GetTokenInformation, InitializeSecurityDescriptor, NO_INHERITANCE, SE_DACL_PROTECTED, SECURITY_ATTRIBUTES,
    SECURITY_DESCRIPTOR, SetSecurityDescriptorControl, SetSecurityDescriptorDacl, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{CREATE_NEW, CreateFileW, FILE_ALL_ACCESS, FILE_ATTRIBUTE_NORMAL};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// `SECURITY_DESCRIPTOR_REVISION`.
const REVISION: u32 = 1;

fn error(code: WIN32_ERROR) -> io::Error {
    io::Error::from_raw_os_error(i32::try_from(code).unwrap_or(i32::MAX))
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

/// An access list Windows allocated, freed when this goes.
struct Acl(*mut ACL);

impl Drop for Acl {
    fn drop(&mut self) {
        // SAFETY: allocated by `SetEntriesInAclW`, freed once, here.
        unsafe { LocalFree(self.0.cast()) };
    }
}

/// The list: full control for this process's account, and nothing else.
fn account_alone() -> io::Result<Acl> {
    let user = token_user()?;
    // SAFETY: `user` holds the `TOKEN_USER` Windows wrote, aligned; its SID
    // points into the same buffer, which lives to the end of this function.
    let sid = unsafe { (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    let access = EXPLICIT_ACCESS_W {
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
    };
    let mut acl: *mut ACL = std::ptr::null_mut();
    // SAFETY: one entry, read during the call (its SID kept alive by
    // `user`), with no list to add to; the new list Windows allocates is
    // written to `acl`, and copies the SID, so it outlives `user`.
    let made = unsafe { SetEntriesInAclW(1, &access, std::ptr::null(), &mut acl) };
    if made != ERROR_SUCCESS {
        return Err(error(made));
    }
    Ok(Acl(acl))
}

/// Makes the new file `path`, to write, the server's account's alone from
/// the start, and opened by no one else while this has it. A file system
/// with no access lists (FAT, a share that ignores them) makes it as any.
pub fn create(path: &Path) -> io::Result<File> {
    let acl = account_alone()?;
    let mut descriptor = SECURITY_DESCRIPTOR::default();
    let pointer: *mut SECURITY_DESCRIPTOR = &mut descriptor;
    // SAFETY: `descriptor` is a local, large enough, that lives (as do
    // `acl` and `wide`) until `CreateFileW` has returned; it's set up as an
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
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: `wide` ends in a NUL; `attributes` and what it points to are
    // alive for the call; no template file. Sharing 0: no one else opens
    // it while the handle's open.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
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
        // One entry, full control, nothing taken from the folder.
        assert_eq!(acl.matches(":(").count(), 1, "{acl}");
        assert!(acl.contains(":(F)"), "{acl}");
        assert!(!acl.contains("(I)"), "{acl}");
        assert_eq!(std::fs::read(&path).unwrap(), b"written by the account");
        assert!(crate::fs::backup_file(&path).is_ok(), "a partial left by a crash is replaced");
    }
}
