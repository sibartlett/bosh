//! Ids as Jellyfin writes them (jellyfin.md#ids): 32 lowercase hexadecimal
//! characters, read with dashes or capitals too.
//!
//! Works, libraries and profiles are the catalog's and the accounts' own
//! UUIDs. Media sources are made per sign-in and keyed with the server's
//! key: players open streams with them alone, so one stands for the token
//! it was given to.

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use uuid::Uuid;

/// What the ids' key is derived for, from the server's secret key.
const PURPOSE: &[u8] = b"bosh jellyfin ids";

/// Makes the keyed ids.
pub(crate) struct Keys {
    key: [u8; 32],
}

impl Keys {
    pub(crate) fn new(secret_key: &[u8; 32]) -> Self {
        Self { key: mac(secret_key, &[PURPOSE]) }
    }

    /// The first 128 bits of the key's MAC of `parts`, as an id.
    fn id(&self, parts: &[&[u8]]) -> Uuid {
        let mac = mac(&self.key, parts);
        let mut bytes = [0u8; 16];
        bytes.copy_from_slice(mac.get(..16).unwrap_or(&[0; 16]));
        Uuid::from_bytes(bytes)
    }

    /// The server's id: the same across restarts, different on every
    /// server.
    pub(crate) fn server_id(&self) -> String {
        hex(self.id(&[b"server"]))
    }

    /// The id of `copy` as a media source given to the token `token`.
    pub(crate) fn media_source(&self, token: Uuid, copy: Uuid) -> String {
        hex(self.id(&[b"media source", token.as_bytes(), copy.as_bytes()]))
    }

    /// The id of the app signed in with `token`, of `account`, as a
    /// target: the same each time it connects, and never another
    /// account's or another target's.
    pub(crate) fn app_target(&self, account: Uuid, token: Uuid) -> Uuid {
        self.id(&[b"jellyfin app", account.as_bytes(), token.as_bytes()])
    }

    /// Independent of a group's name, members and current playback.
    pub(crate) fn group_player(&self, account: Uuid, group: Uuid) -> Uuid {
        self.id(&[b"saved group", account.as_bytes(), group.as_bytes()])
    }

    /// The id of `channel` as a media source given to the token `token`.
    pub(crate) fn live_source(&self, token: Uuid, channel: Uuid) -> String {
        hex(self.id(&[b"live source", token.as_bytes(), channel.as_bytes()]))
    }

    /// The id of the program starting on `channel` at `start` (ms since
    /// 1970): the same each time it's listed.
    pub(crate) fn program(&self, channel: Uuid, start: i64) -> Uuid {
        self.id(&[b"program", channel.as_bytes(), &start.to_be_bytes()])
    }

    /// The id of a genre or a studio (`kind`) named `name`, in lower case:
    /// the same each time, as their names are.
    pub(crate) fn name_id(&self, kind: &str, name: &str) -> Uuid {
        self.id(&[b"name", kind.as_bytes(), name.as_bytes()])
    }

    /// The tag of `profile`'s picture set at `updated`, as given to the
    /// Jellyfin token `token`: keyed, so only who was given it can load the
    /// picture without a token, and only while that token holds.
    pub(crate) fn picture_tag(&self, profile: Uuid, updated: i64, token: Uuid) -> Uuid {
        self.id(&[b"profile picture", profile.as_bytes(), &updated.to_be_bytes(), token.as_bytes()])
    }

    /// The tag of a cover composed as `key` for `owner` (a collection, a
    /// box set or a playlist): its key, and the key's MAC with the owner's id, so it
    /// opens that cover without a token for that owner alone and can't be
    /// worked out from posters one has, nor replayed on another's id.
    pub(crate) fn cover_tag(&self, owner: Uuid, key: &str) -> String {
        format!("{key}{}", hex(self.id(&[b"cover", owner.as_bytes(), key.as_bytes()])))
    }

    /// The cover's key a tag names for `owner`, if it's one this server
    /// gave for it.
    pub(crate) fn cover_of_tag<'a>(&self, owner: Uuid, tag: &'a str) -> Option<&'a str> {
        let (key, mac) = tag.split_at_checked(64)?;
        let wanted = hex(self.id(&[b"cover", owner.as_bytes(), key.as_bytes()]));
        (key.bytes().all(|b| b.is_ascii_hexdigit()) && same(mac, &wanted)).then_some(key)
    }

    /// The Live TV view's id.
    pub(crate) fn live_view(&self) -> Uuid {
        self.id(&[b"live tv view"])
    }

    /// The Collections view's id: every box set the profile sees.
    pub(crate) fn collections_view(&self) -> Uuid {
        self.id(&[b"collections view"])
    }

    /// The Box sets view's id: TMDB's film series the profile sees
    /// (jellyfin.md#box-sets), kept apart from Collections.
    pub(crate) fn box_sets_view(&self) -> Uuid {
        self.id(&[b"box sets view"])
    }

    /// The Playlists view's id: the profile's playlists.
    pub(crate) fn playlists_view(&self) -> Uuid {
        self.id(&[b"playlists view"])
    }

    /// A tag naming `version` of a channel's logo, never the version itself
    /// (it can be the logo's address).
    pub(crate) fn logo_tag(&self, channel: Uuid, version: &str) -> String {
        hex(self.id(&[b"logo", channel.as_bytes(), version.as_bytes()]))
    }

    /// An app's device among `account`'s devices, which a profile's
    /// downloads may be limited to (jellyfin.md#downloads): the same for
    /// every sign-in of the app there.
    pub(crate) fn app_device(&self, account: Uuid, device_id: &str) -> Uuid {
        self.id(&[b"app device", account.as_bytes(), device_id.as_bytes()])
    }

    /// The device an app on `token` plays on, for playback's sessions: a
    /// device plays one session at a time.
    pub(crate) fn device(&self, token: Uuid, device_id: &str) -> Uuid {
        self.id(&[b"device", token.as_bytes(), device_id.as_bytes()])
    }
}

fn mac(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    // HMAC takes a key of any length.
    let Ok(mut mac) = <Hmac<Sha256> as KeyInit>::new_from_slice(key) else { return [0; 32] };
    for part in parts {
        // Each part's length first, so parts can't run into each other.
        mac.update(&u64::try_from(part.len()).unwrap_or(u64::MAX).to_be_bytes());
        mac.update(part);
    }
    mac.finalize().into_bytes().into()
}

/// An id as Jellyfin writes it.
pub(crate) fn hex(id: Uuid) -> String {
    id.simple().to_string()
}

/// An id as apps send it: 32 hexadecimal characters, with or without
/// dashes, in either case.
pub(crate) fn parse(text: &str) -> Option<Uuid> {
    let hex: String = text.trim().chars().filter(|c| *c != '-').collect();
    if hex.len() != 32 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Uuid::try_parse(&hex).ok()
}

/// Whether two ids are the same, compared in the same time whatever
/// matches, as a media source's id is a secret.
pub(crate) fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.to_ascii_lowercase(), b.to_ascii_lowercase());
    subtle::ConstantTimeEq::ct_eq(a.as_bytes(), b.as_bytes()).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_read_as_apps_send_them() {
        let id = Uuid::from_u128(0x0193_a1b2_c3d4_7e5f_8a9b_0c1d_2e3f_4a5b);
        let written = hex(id);
        assert_eq!(written, "0193a1b2c3d47e5f8a9b0c1d2e3f4a5b");
        assert_eq!(parse(&written), Some(id));
        assert_eq!(parse(&written.to_ascii_uppercase()), Some(id));
        assert_eq!(parse(&id.hyphenated().to_string()), Some(id));
        for bad in ["", "abc", &"g".repeat(32), &"0".repeat(33)] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn keyed_ids_are_the_servers_own() {
        let keys = Keys::new(&[7; 32]);
        let (token, copy) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let source = keys.media_source(token, copy);
        assert_eq!(source.len(), 32);
        assert_eq!(source, keys.media_source(token, copy), "the same each time");
        assert_ne!(source, keys.media_source(Uuid::from_u128(3), copy), "another sign-in's");
        assert_ne!(source, Keys::new(&[8; 32]).media_source(token, copy), "another server's");
        assert_ne!(keys.server_id(), Keys::new(&[8; 32]).server_id());
        assert!(same(&source, &source.to_ascii_uppercase()));
        assert!(!same(&source, &keys.media_source(token, Uuid::from_u128(4))));
    }
}
