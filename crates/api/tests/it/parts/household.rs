use std::collections::HashSet;

use accounts::Role;
use accounts::household::{Account, Appearance, Playing, Profile, Subtitles};
use api::testing::household::{AccountView, on_home_network};
use uuid::Uuid;

/// Accounts writes the Subtitles setting's names and catalog reads
/// them for playback: each must read back as the setting it is.
#[test]
fn the_subtitles_setting_reads_back_as_it_was_stored() {
    use catalog::SubtitlesShow;
    for (setting, plays) in [
        (Subtitles::Off, SubtitlesShow::Off),
        (Subtitles::Foreign, SubtitlesShow::Foreign),
        (Subtitles::Always, SubtitlesShow::Always),
    ] {
        assert_eq!(SubtitlesShow::stored(setting.name()), plays, "{}", setting.name());
        assert_eq!(Subtitles::from_name(setting.name()), Some(setting));
    }
    assert_eq!(Subtitles::default().name(), "foreign");
    assert_eq!(SubtitlesShow::default(), SubtitlesShow::Foreign, "a new profile's, both ways");
}

#[test]
fn an_account_says_how_many_of_its_profiles_watch_never_what() {
    let profile = |id: u128| Profile {
        id: Uuid::from_u128(id),
        account: Uuid::from_u128(1),
        name: format!("profile {id}"),
        role: Role::Member,
        main: id == 2,
        has_pin: false,
        picture: None,
        language: None,
        interface_language: None,
        audio_language: None,
        subtitles: Subtitles::Foreign,
        subtitle_language: None,
        appearance: Appearance::default(),
        playing: Playing::default(),
        created: 0,
    };
    let account = Account {
        id: Uuid::from_u128(1),
        name: "jo".into(),
        home: false,
        disabled: None,
        password_change_needed: false,
        password: true,
        created: 0,
        last_seen: None,
        sessions_seen: true,
        granted_admin: false,
        two_step: false,
        two_step_app: false,
        passkeys: 0,
        two_step_required: false,
        profiles: vec![profile(2), profile(3), profile(4)],
    };
    let live: HashSet<Uuid> = [Uuid::from_u128(3), Uuid::from_u128(4), Uuid::from_u128(9)].into();
    let watching = |account: &Account, live| serde_json::to_value(AccountView::new(account.clone(), live)).unwrap();
    assert_eq!(watching(&account, Some(&live))["watching"], 2);
    assert!(watching(&account, None).get("watching").is_none(), "left out while playing can't be told");
    let hidden = Account { sessions_seen: false, ..account };
    assert!(watching(&hidden, Some(&live)).get("watching").is_none(), "nor where its use is hidden");
}

#[test]
fn a_session_from_a_local_address_is_on_the_home_network() {
    for local in [
        "192.168.1.20",
        "10.0.0.5",
        "172.16.4.1",
        "169.254.1.1",
        "127.0.0.1",
        "::1",
        "fd00::1",
        "fe80::1",
        "::ffff:192.168.1.20",
    ] {
        assert!(on_home_network(&places::Home::default(), local, None), "{local}");
    }
    for away in ["8.8.8.8", "2001:db8::1", "::ffff:8.8.8.8", "", "not an address"] {
        assert!(!on_home_network(&places::Home::default(), away, None), "{away}");
    }
}
