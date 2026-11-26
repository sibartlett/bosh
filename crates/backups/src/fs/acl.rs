//! Owner-only files and folders on Windows, as 0600 and 0700 are on Unix:
//! a protected access list (taking nothing from the folder it's in) that
//! lets the server's own account do everything and no one else anything.
//! A folder's list is inherited by what's made in it.
//!
//! `unsafe` here is calls into Windows' security API, which has no safe
//! wrapper among the crates the project takes (deny.toml); each block says
//! why it's sound.
#![allow(unsafe_code)]

use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, LocalFree, WIN32_ERROR};
use windows_sys::Win32::Security::Authorization::{
    EXPLICIT_ACCESS_W, NO_MULTIPLE_TRUSTEE, SE_FILE_OBJECT, SET_ACCESS, SetEntriesInAclW, SetNamedSecurityInfoW,
    TRUSTEE_IS_SID, TRUSTEE_IS_UNKNOWN, TRUSTEE_W,
};
use windows_sys::Win32::Security::{
    ACL, DACL_SECURITY_INFORMATION, GetTokenInformation, NO_INHERITANCE, PROTECTED_DACL_SECURITY_INFORMATION,
    SUB_CONTAINERS_AND_OBJECTS_INHERIT, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::FILE_ALL_ACCESS;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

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

/// Makes `path` the server's account's alone: a folder's list is passed on
/// to the files and folders made in it.
pub fn owner_only(path: &Path, folder: bool) -> io::Result<()> {
    let user = token_user()?;
    // SAFETY: `user` holds the `TOKEN_USER` Windows wrote, aligned; its SID
    // points into the same buffer, which lives to the end of this function.
    let sid = unsafe { (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    let access = EXPLICIT_ACCESS_W {
        grfAccessPermissions: FILE_ALL_ACCESS,
        grfAccessMode: SET_ACCESS,
        grfInheritance: if folder { SUB_CONTAINERS_AND_OBJECTS_INHERIT } else { NO_INHERITANCE },
        Trustee: TRUSTEE_W {
            pMultipleTrustee: std::ptr::null_mut(),
            MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_UNKNOWN,
            ptstrName: sid.cast(),
        },
    };
    let mut acl: *mut ACL = std::ptr::null_mut();
    // SAFETY: one entry, read during the call, with no list to add to; the
    // new list Windows allocates is written to `acl` and freed below.
    let made = unsafe { SetEntriesInAclW(1, &access, std::ptr::null(), &mut acl) };
    if made != ERROR_SUCCESS {
        return Err(error(made));
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let what = DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION;
    let null = std::ptr::null_mut();
    // SAFETY: `wide` ends in a NUL and outlives the call; `acl` is the list
    // just made; no owner, group or audit list is given, so none changes.
    let set = unsafe { SetNamedSecurityInfoW(wide.as_ptr(), SE_FILE_OBJECT, what, null, null, acl, std::ptr::null()) };
    // SAFETY: `acl` was allocated by `SetEntriesInAclW`, and is freed once.
    unsafe { LocalFree(acl.cast()) };
    if set != ERROR_SUCCESS {
        return Err(error(set));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `icacls` says of `path`: each entry, and `(I)` for one inherited.
    fn listed(path: &Path) -> String {
        let out = std::process::Command::new("icacls").arg(path).output().unwrap();
        assert!(out.status.success());
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    #[test]
    fn files_and_folders_become_the_accounts_alone() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("private");
        std::fs::create_dir(&folder).unwrap();
        owner_only(&folder, true).unwrap();
        let file = folder.join("a.backup");
        std::fs::write(&file, b"made inside").unwrap();
        let other = dir.path().join("b.backup");
        std::fs::write(&other, b"made outside").unwrap();
        owner_only(&other, false).unwrap();
        for path in [&folder, &file, &other] {
            let acl = listed(path);
            // One entry, full control: the account's (inherited from the
            // folder, for the file made in it).
            assert_eq!(acl.matches(":(").count(), 1, "{acl}");
            assert!(acl.contains("(F)"), "{acl}");
        }
        assert!(!listed(&other).contains("(I)"), "nothing taken from the folder it's in");
        std::fs::remove_file(&other).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
