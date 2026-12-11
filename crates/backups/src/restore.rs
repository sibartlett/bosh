//! Restoring ([ops.md](../../../specs/ops.md#restoring)).
//!
//! A restore is prepared while the server runs (or by `bosh restore`, with
//! it stopped) and put in place at the next start, before the database
//! opens:
//!
//! 1. the backup is checked: whole, from this version or an older one, and
//!    its passphrase right when it holds keys ([`check_passphrase`]);
//! 2. it's copied into `restore.pending/` in the data folder, with its
//!    uploads beside it, its own tables and every session taken out (the
//!    running server's are noted in it as ended by the restore, so their
//!    sign-in pages can say why), and the keys it holds written beside it
//!    when they were unlocked; nothing of the running server's is touched;
//! 3. on a running server, the present state is backed up (after the copy,
//!    so the rotation that follows can't remove the backup being
//!    restored);
//! 4. `restore.pending/` is renamed `restore.ready/`: from here it's
//!    certain to happen, and a crash only delays it;
//! 5. at the next start, [`finish_pending`] moves the database (dropping
//!    the old one's `-wal` and `-shm`), the uploads and the keys into
//!    place.
//!
//! A backup copied to `bosh.db` by hand is taken up at start by [`adopt`]:
//! its uploads are put in place, and when the key files are missing and
//! the backup holds keys, the server waits for the passphrase (or the
//! choice to go on without) in the web client, with a setup code from its
//! log, before anything else.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use context::Random;

use crate::file::{self, Checked, FileError};
use crate::keys::{self, Bundle, KeyPair, Passphrase, WrongPassphrase};
use crate::{BackupError, Backups, Kind, RestoreStage, Restoring};

/// The database's file in the data folder.
pub const DATABASE: &str = "bosh.db";
pub const IDENTITY_KEY: &str = "identity.key";
pub const SECRET_KEY: &str = "secret.key";
/// A restore being prepared: removed at start if it's found unfinished.
pub const PENDING: &str = "restore.pending";
/// A restore prepared: put in place at the next start.
pub const READY: &str = "restore.ready";
/// A restore prepared before, put aside while the next takes its place.
const READY_BEFORE: &str = "restore.ready.before";
/// A restore replaced by a newer one that couldn't be removed: never taken
/// up, removed at a later start.
const DROPPED: &str = "restore.dropped";
/// Backups uploaded to restore from, until the restore or the next start.
pub const UPLOADS: &str = "restore-uploads";
/// The backup's uploads, in a prepared restore, as the data folder holds
/// them.
const FILES: &str = "files";

#[derive(Debug, thiserror::Error)]
pub enum RestoreError {
    #[error(transparent)]
    File(#[from] FileError),
    #[error("this backup holds the server's keys: give its passphrase, or choose to restore without them")]
    PassphraseNeeded,
    #[error(transparent)]
    WrongPassphrase(#[from] WrongPassphrase),
    #[error("the server couldn't back itself up first, so nothing was changed: {0}")]
    BackupFirst(#[source] BackupError),
    #[error(transparent)]
    Backup(#[from] BackupError),
    #[error("can't prepare the restore in {0}: {1}")]
    Write(PathBuf, #[source] io::Error),
}

/// What happens to the keys.
#[derive(Debug)]
pub enum KeysChoice {
    /// The backup's, unlocked: written in place of the server's.
    Unlock(KeyPair),
    /// The server's own stay (or, on a new server, new ones are made).
    Keep,
}

/// Opens a checked backup's keys with `passphrase`, or says the server's
/// own stay when it holds none or `without_keys` was chosen. Slow when it
/// opens them (Argon2id), off the async threads.
pub async fn check_passphrase(
    checked: &Checked,
    passphrase: Option<Passphrase>,
    without_keys: bool,
) -> Result<KeysChoice, RestoreError> {
    let Some(bundle) = checked.bundle.clone() else { return Ok(KeysChoice::Keep) };
    match passphrase {
        Some(passphrase) => Ok(KeysChoice::Unlock(open_bundle(bundle, passphrase).await?)),
        None if without_keys => Ok(KeysChoice::Keep),
        None => Err(RestoreError::PassphraseNeeded),
    }
}

async fn open_bundle(bundle: Bundle, passphrase: Passphrase) -> Result<KeyPair, WrongPassphrase> {
    tokio::task::spawn_blocking(move || keys::open(&bundle, &passphrase)).await.unwrap_or(Err(WrongPassphrase))
}

impl Backups {
    /// Prepares a restore from the backup at `from`, already checked, for
    /// the next start: backing up the present state first when `back_up_first`
    /// (a running server's). No backup runs meanwhile.
    pub async fn prepare_restore(
        &self,
        from: &Path,
        checked: &Checked,
        keys: KeysChoice,
        back_up_first: bool,
    ) -> Result<Option<PathBuf>, RestoreError> {
        let running = self.try_lock()?;
        let before = self.restoring();
        let result = self.prepare_locked(running, from, checked, keys, back_up_first).await;
        if result.is_err() {
            self.restore_failed(before);
        }
        result
    }

    /// Checks the backup at `from` thoroughly and opens its keys, then
    /// prepares the restore as [`Backups::prepare_restore`] does, with no
    /// backup running from the start: its rotation can't remove the file
    /// between the check and the copy. Answers what it was, and the backup
    /// made first. Each stage is told as it's reached
    /// ([`Backups::restore_stage`]), and `Failed` when it stops part-way.
    pub async fn check_and_prepare_restore(
        &self,
        from: &Path,
        passphrase: Option<Passphrase>,
        without_keys: bool,
        back_up_first: bool,
    ) -> Result<(Checked, Option<PathBuf>), RestoreError> {
        let running = self.try_lock()?;
        let before = self.restoring();
        let result = async {
            self.set_restoring(Restoring { stage: RestoreStage::Checking, keys: None });
            let checked = file::check(from, true).await?;
            if checked.bundle.is_some() && passphrase.is_some() {
                self.set_restoring(Restoring { stage: RestoreStage::Unlocking, keys: Some(true) });
            }
            let keys = check_passphrase(&checked, passphrase, without_keys).await?;
            let before = self.prepare_locked(running, from, &checked, keys, back_up_first).await?;
            Ok((checked, before))
        }
        .await;
        if result.is_err() {
            self.restore_failed(before);
        }
        result
    }

    async fn prepare_locked(
        &self,
        _running: tokio::sync::MutexGuard<'_, ()>,
        from: &Path,
        checked: &Checked,
        keys: KeysChoice,
        back_up_first: bool,
    ) -> Result<Option<PathBuf>, RestoreError> {
        let data = self.data();
        let unlocks = Some(matches!(keys, KeysChoice::Unlock(_)));
        self.set_restoring(Restoring { stage: RestoreStage::Copying, keys: unlocks });
        let staged = stage_pending(data, from, keys).await;
        if staged.is_ok() && back_up_first {
            self.set_restoring(Restoring { stage: RestoreStage::BackingUp, keys: unlocks });
        }
        let before = match staged {
            Ok(()) if back_up_first => match self.back_up_locked(Kind::BeforeRestore).await {
                Ok(before) => Ok(Some(before)),
                Err(err) => Err(RestoreError::BackupFirst(err)),
            },
            Ok(()) => Ok(None),
            Err(err) => Err(err),
        };
        let before = match before {
            Ok(before) => before,
            Err(err) => {
                let _ = tokio::fs::remove_dir_all(data.join(PENDING)).await;
                return Err(err);
            }
        };
        make_ready(data).await?;
        self.set_restoring(Restoring { stage: RestoreStage::Ready, keys: unlocks });
        tracing::info!(
            made = checked.info.made,
            version = checked.info.version.as_deref().unwrap_or("unknown"),
            "a restore is ready, for the next start"
        );
        Ok(before)
    }
}

/// Copies the backup at `from` into `restore.pending/` with its uploads
/// and the unlocked keys beside it, then renames it `restore.ready/`.
pub async fn stage(data: &Path, from: &Path, keys: KeysChoice) -> Result<(), RestoreError> {
    if let Err(err) = stage_pending(data, from, keys).await {
        let _ = tokio::fs::remove_dir_all(data.join(PENDING)).await;
        return Err(err);
    }
    make_ready(data).await
}

async fn stage_pending(data: &Path, from: &Path, keys: KeysChoice) -> Result<(), RestoreError> {
    let pending = data.join(PENDING);
    let fail = |err| RestoreError::Write(pending.clone(), err);
    let _ = tokio::fs::remove_dir_all(&pending).await;
    crate::fs::create_private_dir(&pending).map_err(fail)?;
    let db = pending.join(DATABASE);
    tokio::fs::copy(from, &db).await.map_err(fail)?;
    crate::fs::make_private(&db).map_err(fail)?;
    file::extract(&db, &pending.join(FILES)).await?;
    file::strip(&db).await?;
    if let KeysChoice::Unlock(keys) = &keys {
        crate::fs::write_private(&pending.join(IDENTITY_KEY), keys.identity.as_ref()).map_err(fail)?;
        crate::fs::write_private(&pending.join(SECRET_KEY), keys.secret.as_ref()).map_err(fail)?;
    }
    Ok(())
}

impl Backups {
    /// A restore stopped part-way: `failed` is told, then `ready` again (with
    /// its keys) when a restore prepared before it is still there, as it
    /// still happens (put aside, it's still what the next start finds).
    pub(crate) fn restore_failed(&self, before: Option<Restoring>) {
        self.set_restoring(Restoring { stage: RestoreStage::Failed, keys: None });
        let data = self.data();
        if let Some(ready) = before.filter(|b| b.stage == RestoreStage::Ready)
            && (data.join(READY).is_dir() || data.join(READY_BEFORE).is_dir())
        {
            self.set_restoring(ready);
        }
    }
}

async fn make_ready(data: &Path) -> Result<(), RestoreError> {
    let (pending, ready, aside) = (data.join(PENDING), data.join(READY), data.join(READY_BEFORE));
    // Noted last, after the backup made first, so a session begun or used
    // meanwhile is noted as it is. Signed out by the restore all the same;
    // a sign-in page that can't say why is no reason to stop.
    if let Err(err) = file::carry_ended_sessions(&data.join(DATABASE), &pending.join(DATABASE)).await {
        tracing::warn!("the sessions the restore ends couldn't be noted: {err}");
    }
    let fail = |err| RestoreError::Write(pending.clone(), err);
    // A restore prepared before (whose restart hasn't come) is put aside,
    // not removed, until this one is in place: should this one fail to
    // take its place, the earlier one stands.
    let _ = tokio::fs::remove_dir_all(&aside).await;
    let earlier = match tokio::fs::rename(&ready, &aside).await {
        Ok(()) => true,
        Err(err) if err.kind() == io::ErrorKind::NotFound => false,
        Err(err) => return Err(RestoreError::Write(ready.clone(), err)),
    };
    if let Err(err) = tokio::fs::rename(&pending, &ready).await {
        if earlier && let Err(back) = tokio::fs::rename(&aside, &ready).await {
            tracing::error!("the restore prepared before couldn't be put back: {back}");
        }
        return Err(fail(err));
    }
    if earlier && let Err(err) = tokio::fs::remove_dir_all(&aside).await {
        tracing::warn!("the restore prepared before couldn't be removed; the next start removes it: {err}");
    }
    // Renamed, the restore is certain: the folder not saved yet only puts
    // that at risk in a power cut, so it's no failure.
    if let Err(err) = crate::fs::sync_dir(&ready) {
        tracing::warn!("the data folder couldn't be saved after a restore was prepared: {err}");
    }
    Ok(())
}

/// Moves a prepared restore's uploads into the data folder:
/// `files/blobs/ab/<hash>` and `files/subtitles/<file id>/<name>`, each
/// path checked again as a backup's would be.
fn move_files(files: &Path, data: &Path) -> io::Result<()> {
    if !files.is_dir() {
        return Ok(());
    }
    for top in ["blobs", "subtitles"] {
        let Ok(folders) = std::fs::read_dir(files.join(top)) else { continue };
        for folder in folders.flatten() {
            let Ok(names) = std::fs::read_dir(folder.path()) else { continue };
            for file in names.flatten() {
                let relative =
                    format!("{top}/{}/{}", folder.file_name().to_string_lossy(), file.file_name().to_string_lossy());
                let Some(safe) = file::safe_relative(&relative) else { continue };
                if !file.file_type().is_ok_and(|t| t.is_file()) {
                    continue;
                }
                let to = data.join(&safe);
                if let Some(parent) = to.parent() {
                    crate::fs::create_private_dir(parent)?;
                }
                std::fs::rename(file.path(), &to)?;
            }
        }
    }
    Ok(())
}

/// Puts a prepared restore in place, at start, before the database opens
/// and the keys are read. Answers whether there was one. A restore found
/// half-prepared is dropped; one prepared is finished, however far a
/// crash let it get.
pub fn finish_pending(data: &Path) -> io::Result<bool> {
    let pending = data.join(PENDING);
    if pending.exists() {
        tracing::warn!("a restore was being prepared when the server stopped, so it's dropped");
        std::fs::remove_dir_all(&pending)?;
    }
    let ready = data.join(READY);
    // Put aside while another took its place: the newer one stands when
    // it got there, the earlier one when the server stopped before.
    let aside = data.join(READY_BEFORE);
    let dropped = data.join(DROPPED);
    if aside.is_dir() {
        if ready.is_dir() {
            // Replaced, and never to be taken up: removed, or moved where no
            // start looks for a restore. Should both fail, the start stops,
            // since a later one would take it up over the newer.
            if let Err(err) = std::fs::remove_dir_all(&aside) {
                tracing::warn!(
                    "a restore replaced by a newer one couldn't be removed ({err}): it's set aside to remove"
                );
                // A folder of its own inside, so one stuck there from before never blocks this.
                std::fs::create_dir_all(&dropped)?;
                let free = (1..u32::MAX).map(|n| dropped.join(n.to_string())).find(|p| !p.exists());
                std::fs::rename(&aside, free.ok_or_else(|| io::Error::other("no name left in restore.dropped"))?)?;
            }
        } else {
            std::fs::rename(&aside, &ready)?;
        }
    }
    match std::fs::remove_dir_all(&dropped) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => {
            tracing::warn!("a replaced restore couldn't be removed; the next start tries again: {err}");
        }
        _ => {}
    }
    if !ready.is_dir() {
        return Ok(false);
    }
    let db = ready.join(DATABASE);
    if db.exists() {
        for log in ["-wal", "-shm", "-journal"] {
            match std::fs::remove_file(data.join(format!("{DATABASE}{log}"))) {
                Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
                _ => {}
            }
        }
        std::fs::rename(&db, data.join(DATABASE))?;
    }
    move_files(&ready.join(FILES), data)?;
    for key in [IDENTITY_KEY, SECRET_KEY] {
        let from = ready.join(key);
        if from.exists() {
            std::fs::rename(&from, data.join(key))?;
        }
    }
    crate::fs::sync_dir(&data.join(DATABASE))?;
    std::fs::remove_dir_all(&ready)?;
    tracing::info!("Restored from a backup: everyone signs in again");
    Ok(true)
}

/// Uploaded backups are kept until the next start.
pub fn clear_uploads(data: &Path) {
    let _ = std::fs::remove_dir_all(data.join(UPLOADS));
}

/// What [`adopt`] found.
#[derive(Debug)]
pub enum Adopted {
    /// `bosh.db` isn't a backup put in place by hand (or there's none).
    No,
    /// It was, and it's taken up: its uploads in place, its own tables out.
    Done,
    /// It was, it holds keys and the key files are missing: waiting for the
    /// passphrase, or the choice to go on without.
    NeedsKeys(Box<Checked>),
}

/// Takes up a backup copied to `bosh.db` by hand, at start, before the key
/// files are read or made.
pub async fn adopt(data: &Path) -> Result<Adopted, RestoreError> {
    let db = data.join(DATABASE);
    if !db.exists() || !file::is_backup(&db).await? {
        return Ok(Adopted::No);
    }
    tracing::info!("bosh.db is a backup copied into place: taking it up");
    let checked = file::check(&db, false).await?;
    file::extract(&db, data).await?;
    let keys_missing = !data.join(IDENTITY_KEY).exists() || !data.join(SECRET_KEY).exists();
    if keys_missing && checked.bundle.is_some() {
        return Ok(Adopted::NeedsKeys(Box::new(checked)));
    }
    file::strip(&db).await?;
    Ok(Adopted::Done)
}

/// Ends the wait [`adopt`] began: with the passphrase, the backup's keys
/// are written in place; without (`None`), new ones are made at start.
pub async fn unlock(data: &Path, checked: &Checked, passphrase: Option<Passphrase>) -> Result<(), RestoreError> {
    if let (Some(passphrase), Some(bundle)) = (passphrase, checked.bundle.clone()) {
        let keys = open_bundle(bundle, passphrase).await?;
        let fail = |err| RestoreError::Write(data.to_owned(), err);
        crate::fs::write_private(&data.join(IDENTITY_KEY), keys.identity.as_ref()).map_err(fail)?;
        crate::fs::write_private(&data.join(SECRET_KEY), keys.secret.as_ref()).map_err(fail)?;
    }
    file::strip(&data.join(DATABASE)).await?;
    Ok(())
}

/// The setup code that opens a new server's restore, or the keys of a
/// backup copied by hand: printed in the log, as at first start. Ten wrong
/// ones lock it until a restart.
pub struct Gate {
    code: String,
    wrong: Mutex<u32>,
}

/// Wrong codes before the gate locks.
const WRONG_AT_MOST: u32 = 10;
/// Codes are 12 of these: no 0, 1, I or O, which are read wrongly.
const CODE_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum GateError {
    #[error("the setup code is wrong: it's in the server's log")]
    Wrong,
    #[error("too many wrong setup codes: restart the server for a new one")]
    Locked,
}

impl Gate {
    pub fn new(random: &dyn Random) -> Self {
        let mut bytes = [0_u8; 12];
        random.fill(&mut bytes);
        let code = bytes.iter().map(|b| char::from(CODE_ALPHABET[usize::from(b % 32)])).collect();
        Self { code, wrong: Mutex::new(0) }
    }

    /// The code as the log shows it: `ABCD-EFGH-JKLM`.
    pub fn code(&self) -> String {
        format!("{}-{}-{}", &self.code[..4], &self.code[4..8], &self.code[8..])
    }

    /// Checks a code as typed: any case, with or without dashes and spaces.
    pub fn check(&self, code: &str) -> Result<(), GateError> {
        let mut wrong = self.wrong.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if *wrong >= WRONG_AT_MOST {
            return Err(GateError::Locked);
        }
        let typed: String = code.chars().filter(|c| !matches!(c, '-' | ' ')).flat_map(char::to_uppercase).collect();
        let (a, b) = (typed.as_bytes(), self.code.as_bytes());
        // The same time whatever matches.
        let same = a.len() == b.len() && a.iter().zip(b).fold(0, |acc, (x, y)| acc | (x ^ y)) == 0;
        if same {
            Ok(())
        } else {
            *wrong += 1;
            Err(GateError::Wrong)
        }
    }
}

#[cfg(test)]
mod tests {
    use context::SeededRandom;

    use super::*;

    #[test]
    fn the_gate_takes_its_code_and_locks_after_ten_wrong() {
        let gate = Gate::new(&SeededRandom::new(3));
        let code = gate.code();
        assert_eq!(code.len(), 14);
        assert_eq!(gate.check(&code.to_lowercase().replace('-', " ")), Ok(()));
        for _ in 0..10 {
            assert_eq!(gate.check("AAAA-AAAA-AAAA"), Err(GateError::Wrong));
        }
        assert_eq!(gate.check(&code), Err(GateError::Locked));
    }

    #[test]
    fn a_half_prepared_restore_is_dropped_and_a_prepared_one_finished() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        std::fs::write(data.join(DATABASE), "old").unwrap();
        std::fs::write(data.join("bosh.db-wal"), "old's log").unwrap();
        std::fs::create_dir(data.join(PENDING)).unwrap();
        std::fs::write(data.join(PENDING).join(DATABASE), "half").unwrap();
        assert!(!finish_pending(data).unwrap());
        assert!(!data.join(PENDING).exists());
        assert_eq!(std::fs::read_to_string(data.join(DATABASE)).unwrap(), "old");

        std::fs::create_dir(data.join(READY)).unwrap();
        std::fs::write(data.join(READY).join(DATABASE), "restored").unwrap();
        std::fs::write(data.join(READY).join(SECRET_KEY), [9; 32]).unwrap();
        assert!(finish_pending(data).unwrap());
        assert_eq!(std::fs::read_to_string(data.join(DATABASE)).unwrap(), "restored");
        assert_eq!(std::fs::read(data.join(SECRET_KEY)).unwrap(), [9; 32]);
        assert!(!data.join("bosh.db-wal").exists(), "the old database's log goes with it");
        assert!(!data.join(READY).exists());

        // A crash after the database moved: the rest still happens, and the
        // restored database's own files stay.
        std::fs::create_dir(data.join(READY)).unwrap();
        std::fs::write(data.join(READY).join(IDENTITY_KEY), [7; 32]).unwrap();
        std::fs::write(data.join("bosh.db-wal"), "restored's log").unwrap();
        assert!(finish_pending(data).unwrap());
        assert_eq!(std::fs::read(data.join(IDENTITY_KEY)).unwrap(), [7; 32]);
        assert!(data.join("bosh.db-wal").exists());
    }
    #[tokio::test]
    async fn a_restore_prepared_before_stands_until_the_next_takes_its_place() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        let prepare = |what: &str| {
            std::fs::create_dir(data.join(PENDING)).unwrap();
            std::fs::write(data.join(PENDING).join(DATABASE), what).unwrap();
        };
        prepare("first");
        make_ready(data).await.unwrap();
        prepare("second");
        make_ready(data).await.unwrap();
        assert_eq!(std::fs::read_to_string(data.join(READY).join(DATABASE)).unwrap(), "second");
        assert!(!data.join(READY_BEFORE).exists(), "the earlier one goes once the next is in place");

        // Nothing to put in place: the earlier one stays.
        assert!(make_ready(data).await.is_err());
        assert_eq!(std::fs::read_to_string(data.join(READY).join(DATABASE)).unwrap(), "second");
    }

    #[test]
    fn a_start_finds_the_restore_that_stands() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        // Stopped with the earlier one put aside, the next not yet in place.
        std::fs::create_dir(data.join(READY_BEFORE)).unwrap();
        std::fs::write(data.join(READY_BEFORE).join(DATABASE), "earlier").unwrap();
        assert!(finish_pending(data).unwrap());
        assert_eq!(std::fs::read_to_string(data.join(DATABASE)).unwrap(), "earlier");
        // Stopped with the next in place, the earlier not yet removed.
        for (folder, what) in [(READY_BEFORE, "earlier"), (READY, "next")] {
            std::fs::create_dir(data.join(folder)).unwrap();
            std::fs::write(data.join(folder).join(DATABASE), what).unwrap();
        }
        assert!(finish_pending(data).unwrap());
        assert_eq!(std::fs::read_to_string(data.join(DATABASE)).unwrap(), "next");
        assert!(!data.join(READY_BEFORE).exists());
    }
    #[test]
    fn a_replaced_restore_is_never_taken_up_later() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        // One stuck from before, and both restores there at start.
        std::fs::create_dir_all(data.join(DROPPED).join("1")).unwrap();
        for (folder, what) in [(READY_BEFORE, "earlier"), (READY, "next")] {
            std::fs::create_dir(data.join(folder)).unwrap();
            std::fs::write(data.join(folder).join(DATABASE), what).unwrap();
        }
        assert!(finish_pending(data).unwrap());
        assert_eq!(std::fs::read_to_string(data.join(DATABASE)).unwrap(), "next");
        assert!(!data.join(READY_BEFORE).exists() && !data.join(DROPPED).exists());
        // A later start finds nothing to restore.
        assert!(!finish_pending(data).unwrap());
        assert_eq!(std::fs::read_to_string(data.join(DATABASE)).unwrap(), "next");
    }
}
