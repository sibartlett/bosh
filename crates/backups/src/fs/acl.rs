//! Owner-only backups on Windows, as 0600 is on Unix: an access list of the
//! backup's own (taking nothing from the folder it's in) that lets the
//! server's account do everything, and the folder's owner too (so a backup
//! made by `bosh backup` from an administrator's console, or one the server
//! made in a folder an administrator set up, stays readable by both), and
//! no one else anything.
//!
//! `unsafe` here is calls into Windows' security API, which has no safe
//! wrapper among the crates the project takes (deny.toml); each block says
//! why it's sound.
#![allow(unsafe_code)]

use std::fs::File;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, LocalFree, WIN32_ERROR};
use windows_sys::Win32::Security::Authorization::{
    EXPLICIT_ACCESS_W, GetNamedSecurityInfoW, NO_MULTIPLE_TRUSTEE, SE_FILE_OBJECT, SET_ACCESS, SetEntriesInAclW,
    SetSecurityInfo, TRUSTEE_IS_SID, TRUSTEE_IS_UNKNOWN, TRUSTEE_W,
};
use windows_sys::Win32::Security::{
    ACL, DACL_SECURITY_INFORMATION, GetTokenInformation, NO_INHERITANCE, OWNER_SECURITY_INFORMATION,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{FILE_ALL_ACCESS, FILE_GENERIC_WRITE, READ_CONTROL, WRITE_DAC};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// What a backup's handle is opened for: writing, and setting its list.
pub const ACCESS: u32 = FILE_GENERIC_WRITE | READ_CONTROL | WRITE_DAC;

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

/// A folder's owner: its SID, and the descriptor it points into, freed when
/// this goes.
struct Owner {
    sid: PSID,
    descriptor: PSECURITY_DESCRIPTOR,
}

impl Owner {
    fn of(folder: &Path) -> Option<Self> {
        let wide: Vec<u16> = folder.as_os_str().encode_wide().chain(Some(0)).collect();
        let (mut sid, mut descriptor): (PSID, PSECURITY_DESCRIPTOR) = (std::ptr::null_mut(), std::ptr::null_mut());
        // SAFETY: `wide` ends in a NUL and outlives the call; only the owner
        // is asked for, written to `sid`, pointing into the descriptor
        // Windows allocates and writes to `descriptor`, freed in `drop`.
        let read = unsafe {
            GetNamedSecurityInfoW(
                wide.as_ptr(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION,
                &mut sid,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut descriptor,
            )
        };
        (read == ERROR_SUCCESS && !sid.is_null()).then_some(Self { sid, descriptor })
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        // SAFETY: allocated by `GetNamedSecurityInfoW`, freed once, here.
        unsafe { LocalFree(self.descriptor) };
    }
}

fn full_access(sid: PSID) -> EXPLICIT_ACCESS_W {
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

/// Makes `file`, opened with [`ACCESS`], the server's account's and
/// `folder`'s owner's alone.
pub fn owner_only(file: &File, folder: &Path) -> io::Result<()> {
    let user = token_user()?;
    // SAFETY: `user` holds the `TOKEN_USER` Windows wrote, aligned; its SID
    // points into the same buffer, which lives to the end of this function.
    let sid = unsafe { (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    let owner = Owner::of(folder);
    let mut entries = vec![full_access(sid)];
    entries.extend(owner.as_ref().map(|owner| full_access(owner.sid)));
    let count = u32::try_from(entries.len()).unwrap_or(1);
    let mut acl: *mut ACL = std::ptr::null_mut();
    // SAFETY: `entries` (whose SIDs `user` and `owner` keep alive) is read
    // during the call, with no list to add to; the new list Windows
    // allocates is written to `acl` and freed below.
    let made = unsafe { SetEntriesInAclW(count, entries.as_ptr(), std::ptr::null(), &mut acl) };
    if made != ERROR_SUCCESS {
        return Err(error(made));
    }
    let what = DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION;
    let null = std::ptr::null_mut();
    let handle: HANDLE = file.as_raw_handle();
    // SAFETY: `handle` is `file`'s, open (with `WRITE_DAC`) for the call;
    // `acl` is the list just made; no owner, group or audit list is given,
    // so none changes.
    let set = unsafe { SetSecurityInfo(handle, SE_FILE_OBJECT, what, null, null, acl, std::ptr::null()) };
    // SAFETY: `acl` was allocated by `SetEntriesInAclW`, and is freed once.
    unsafe { LocalFree(acl.cast()) };
    if set != ERROR_SUCCESS {
        return Err(error(set));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs::OpenOptions;
    use std::os::windows::fs::OpenOptionsExt;

    #[test]
    fn a_backup_is_the_accounts_alone_and_no_one_opens_it_first() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bosh-a.backup.partial");
        let file = crate::fs::backup_file(&path).unwrap();
        // While it's being made private, no one else opens it.
        assert!(OpenOptions::new().read(true).open(&path).is_err());
        let shared = OpenOptions::new().read(true).share_mode(7).open(&path);
        assert!(shared.is_err(), "not even sharing it");
        drop(file);
        let out = std::process::Command::new("icacls").arg(&path).output().unwrap();
        assert!(out.status.success());
        let acl = String::from_utf8_lossy(&out.stdout);
        // The account's, and the folder's owner's when that's another: full
        // control, and nothing taken from the folder.
        let entries = acl.matches(":(").count();
        assert!((1..=2).contains(&entries), "{acl}");
        assert_eq!(acl.matches("(F)").count(), entries, "{acl}");
        assert!(!acl.contains("(I)"), "{acl}");
        std::fs::write(&path, b"still the account's to write").unwrap();
    }
}
