//! The crate's own tests' way in to what it keeps to itself, compiled only
//! with the `test-util` feature
//! ([practices.md](../../../specs/practices.md#testing)). What's named here
//! is `pub` in a private module, so nothing else outside the crate reaches
//! it. A type the crate exports keeps its own methods to the crate, and has
//! functions here instead.

pub mod activity {
    pub use crate::activity::{ActivityTotals, totals};
}

pub mod address {
    pub use crate::address::jellyfin_device;
}

pub mod auth {
    pub use crate::auth::{
        Unchecked, as_asked, asked_as, asked_over_https, find, has_bearer, session_cookie, session_token,
        still_as_asked, with_found,
    };
}

pub mod background {
    pub use crate::background::BackgroundKindName;
}

pub mod backups {
    pub use crate::backups::{change_data, hh_mm, parse_hh_mm, upload_path};
}

pub mod casting {
    pub use crate::casting::{cast_error, didnt_play, not_made, off_air};
}

pub mod choice_orders {
    pub use crate::choice_orders::ChoiceOrders;
}

pub mod compress {
    pub use crate::compress::{Coding, Fixed, Gzips, chosen, json, may_compress, vary};
}

pub mod connections {
    pub use crate::connections::{HealthView, worded};
}

pub mod disk_looks {
    pub use crate::disk_looks::{DISKS_FRESH, DiskLooks, Look};
}

pub mod downloads {
    pub use crate::downloads::percent;
}

pub mod error {
    pub fn body(error: &crate::ApiError, language: &str) -> serde_json::Value {
        error.body(language)
    }
}

pub mod events {
    use tokio::sync::watch;
    use uuid::Uuid;

    pub use crate::events::{
        CHECK_EVERY, EDITS_TOLD_EVERY, HOME_CHANGED_EVERY, KEPT_FOR, Kept, Seen, SignIn, Since, events_within,
    };
    use crate::{Audience, Event, Hub};

    pub fn audience(event: &Event) -> &Audience {
        &event.audience
    }

    pub fn profile_changed(profile: Uuid) -> Event {
        Event::profile_changed(profile, None, Some(None))
    }

    pub fn languages_changed(profile: Uuid) -> Event {
        Event::languages_changed(profile)
    }

    pub fn limits_changed(profile: Uuid) -> Event {
        Event::limits_changed(profile)
    }

    pub fn since(hub: &Hub, last: u64) -> Since {
        hub.since(last)
    }

    pub fn languages_changes(hub: &Hub) -> watch::Receiver<()> {
        hub.languages_changes()
    }

    pub fn works_edited(hub: &Hub, libraries: &[Uuid]) {
        hub.works_edited(libraries);
    }

    pub fn works_settled(hub: &Hub, libraries: &[Uuid]) {
        hub.works_settled(libraries);
    }
}

pub mod formats {
    pub use crate::formats::{AudioFormatInfo, FormatsInfo, PictureFormatInfo};
}

pub mod history {
    pub use crate::history::{browser_and_system, keep_code, keep_of};
}

pub mod household {
    pub use crate::household::{AccountView, on_home_network};
}

pub mod language {
    pub use crate::language::{Lang, localized};
}

pub mod layers {
    pub use crate::layers::{KeyedRoutes, in_the_error_shape};

    /// The operations of the API's routes that a key opens.
    pub fn keyed_routes() -> KeyedRoutes {
        KeyedRoutes::of(&crate::routes().split_for_parts().1)
    }
}

pub mod live_watch {
    pub use crate::live_watch::is_file_name;
}

pub mod manage {
    pub use crate::manage::poster_address;
}

pub mod needs_match {
    pub use crate::needs_match::{path_in, show_path, whole_path};
}

pub mod notices {
    pub use crate::notices::{NAME_AT_MOST, short_name};

    pub mod episodes {
        pub use crate::notices::episodes::{ids, run};
    }

    pub mod worker {
        pub use crate::notices::worker::{TRANSCODER_STARTS_WITHIN, Watch};
    }
}

pub mod paging {
    pub use crate::paging::{AFTER_AT_MOST, PAGE, limit, read, read_keys, write, write_keys};
}

pub mod play {
    pub use crate::play::{OutputAnswer, PlayBody, ProfileBody, Ranged, range};
}

pub mod profile_limits {
    pub use crate::profile_limits::fingerprint;
}

pub mod queue {
    pub use crate::queue::queue_error;
}

pub mod remote {
    pub use crate::remote::{RemoteOut, SENT_WITHIN, TargetInfo, player_id, same_origin, send_within};

    pub mod pace {
        pub use crate::remote::pace::{BURST, Pace, Refusals, peek_command_id};
    }

    pub mod player {
        pub use crate::remote::player::{ANSWER_ON_ITS_WAY_PART, ANSWER_WITHIN, COMMANDS_QUEUED, Owned, SocketPlayer};
    }
}

pub mod requests {
    pub use crate::requests::{going, seasons_waiting, who_asked};
}

pub mod scan_status {
    pub use crate::scan_status::{seen_only, status_of};
}

pub mod serving {
    pub use crate::serving::{CAPS, Caps, HEADER_TIMEOUT, Open, Peer, serve_with};
}

pub mod show_marks {
    pub use crate::show_marks::from_token;
}

pub mod sso {
    pub use crate::sso::{
        at_saved_address, flow_binding, flow_cookie, followed_as_a_page, from_saved_address, with_outcome,
    };
}

pub mod tailscale {
    pub use crate::tailscale::{Connection, Indirect, at_this_server, before_asking, host_of, tailnet_address};
}

pub mod trusted_proxies {
    pub use crate::trusted_proxies::{ProxyPlace, home_networks, place_of_network};
}

pub mod watched {
    pub use crate::watched::{from_undo, undo};
}

pub mod web {
    pub use crate::web::{Asset, Files, POLICY, ROBOTS, WORKER, answer, is_file};
}
