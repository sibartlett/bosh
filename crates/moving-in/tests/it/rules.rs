//! Recording rules, and what they wait for (moving-in.md#recording-rules).

#![allow(clippy::unwrap_used)]

use moving_in::MoveStateName;
use moving_in::fake::FakePlex;

use crate::plex::{care, plex, server, without_sam};

/// A move before Live TV's guide is read leaves its rules waiting, not as
/// ones whose channel or program isn't here.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rules_wait_for_live_tv_until_its_guide_has_programs() {
    let fake = FakePlex::start().await;
    plex(&fake);
    care(&fake);
    let s = server(&fake).await;
    s.channel().await;
    s.execute("DELETE FROM live_programs").await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until(MoveStateName::Finished).await;
    let report = s.moving_in.report().await.unwrap().unwrap();
    let rules = report["care"]["recording_rules"].as_array().unwrap();
    assert!(!rules.is_empty());
    assert!(rules.iter().all(|r| r["why"] == "live_tv_not_set_up"), "{rules:?}");
}
