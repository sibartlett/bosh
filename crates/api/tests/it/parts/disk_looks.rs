use std::path::PathBuf;

use api::testing::disk_looks::{DISKS_FRESH, DiskLooks, Look};
use futures_util::FutureExt;
use playback::machine::Kept;

#[tokio::test(start_paused = true)]
async fn a_share_that_hangs_hides_no_other_disks_room() {
    let here = std::env::temp_dir();
    let share = PathBuf::from("/share");
    let folders = || vec![(Kept::Data, None, here.clone()), (Kept::Library, None, share.clone())];
    let looks = DiskLooks::default();
    let hung = Look { began: 0, room: std::future::pending().boxed().shared() };
    looks.looks().insert(share.clone(), hung.clone());

    for _ in 0..2 {
        let (disks, all) = looks.disks(folders(), 0).await;
        assert_eq!(disks.iter().map(|d| d.holds.len()).collect::<Vec<_>>(), [1], "the data folder's alone");
        assert!(!all, "the share hasn't answered");
        assert!(looks.looks()[&share].room.ptr_eq(&hung.room), "still the one look");
        assert_eq!(looks.looks().len(), 1, "the other is done");
    }

    // What the share said hours ago is no news; it's looked at again.
    let late = std::future::ready(playback::machine::room(&here)).boxed().shared();
    looks.looks().insert(share.clone(), Look { began: 0, room: late });
    let (disks, all) = looks.disks(folders(), DISKS_FRESH * 9).await;
    assert_eq!((disks[0].holds.len(), all), (1, false));
    assert!(looks.looks().is_empty());
}
