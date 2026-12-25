//! The household ([accounts.md](../../../specs/accounts.md)): accounts and
//! their profiles, roles, home, disabling and deleting, handing over
//! ownership, sessions' lists and passwords.
//!
//! Every call takes who asks (a [`SessionViewer`], read afresh for the
//! request) and checks the rules itself, so no route can forget one:
//!
//! - **administrators**, with administration confirmed, manage every
//!   account but those holding an administrator, which only the owner
//!   manages; nobody disables or deletes the owner's;
//! - **only the owner** makes and unmakes administrators and hands
//!   ownership over;
//! - **an account's main profile** looks after its account (sessions,
//!   password) and its other profiles (adding, naming, removing, their
//!   PINs);
//! - **a profile** looks after itself (name, picture, languages, PIN).
//!
//! What another account holds answers as not there; what another profile
//! of the same account holds answers as not allowed.

use uuid::Uuid;

use crate::{
    Accounts, AccountsError, Clash, Device, Forbid, PROFILES_AT_MOST, Refused, Role, SessionViewer, TokenViewer,
    check_name, check_password, ms,
};

/// The most bytes a profile's picture has.
pub const PICTURE_AT_MOST: usize = 1024 * 1024;

/// A profile, as the household lists it. Never its limits: those are the
/// limits' part's, and only administrators and its main profile read them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub id: Uuid,
    pub account: Uuid,
    pub name: String,
    pub role: Role,
    pub main: bool,
    pub has_pin: bool,
    /// When its picture was set; none without one.
    pub picture: Option<i64>,
    /// The profile's own language: titles and summaries', and audio's and
    /// subtitles' unless they're chosen; none for the server's.
    pub language: Option<String>,
    /// The language Bosh's own words are shown in when Bosh has no
    /// translation for the profile's own (web.md#languages); none for the
    /// browser's.
    pub interface_language: Option<String>,
    /// Audio's language (playback.md#audio): a language tag,
    /// [`ORIGINAL_LANGUAGE`] for each work's own, or none for the
    /// profile's own.
    pub audio_language: Option<String>,
    pub subtitles: Subtitles,
    /// Subtitles' language; none for the profile's own.
    pub subtitle_language: Option<String>,
    /// Its theme, font set and text size: its own, set only by itself.
    pub appearance: Appearance,
    /// How it plays: its own, set only by itself.
    pub playing: Playing,
    pub created: i64,
}

/// How a profile plays (playback.md#the-queue): its own, set only by
/// itself, and kept on the server so it follows the profile to every
/// screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Playing {
    /// What's next in the queue plays after a 10-second count at the
    /// credits; on by default.
    pub autoplay: bool,
}

impl Default for Playing {
    fn default() -> Self {
        Self { autoplay: true }
    }
}

/// A fixed list of names, the first the default: what a profile's
/// appearance is chosen from. The lists are the server's, fixed for a
/// version (accounts.md#appearance); a name kept by a newer version reads
/// as the default.
macro_rules! names {
    ($(#[$doc:meta])* $kind:ident { $first:ident = $first_name:literal $(, $more:ident = $name:literal)* $(,)? }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
        pub enum $kind {
            #[default]
            $first,
            $($more,)*
        }

        impl $kind {
            /// Every one, the default first.
            pub const ALL: &'static [Self] = &[Self::$first, $(Self::$more,)*];

            pub fn name(self) -> &'static str {
                match self {
                    Self::$first => $first_name,
                    $(Self::$more => $name,)*
                }
            }

            pub fn from_name(name: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|v| v.name() == name)
            }
        }
    };
}

names! {
    /// A profile's theme: Bosh's greens, or one of four others.
    Theme { Bosh = "bosh", Tide = "tide", Plum = "plum", Cocoa = "cocoa", Slate = "slate" }
}

names! {
    /// A profile's font set.
    FontSet { Bosh = "bosh", Plain = "plain", Clear = "clear", Marquee = "marquee" }
}

names! {
    /// A profile's text size: Larger is the interface's text 15% larger.
    TextSize { Standard = "standard", Larger = "larger" }
}

/// How Bosh looks for a profile (accounts.md#appearance): its own, set
/// only by itself, and kept on the server so it follows the profile to
/// every screen. Light or dark is each screen's, never kept here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Appearance {
    pub theme: Theme,
    pub fonts: FontSet,
    pub size: TextSize,
}

impl Appearance {
    /// As kept: a name this version doesn't know reads as the default.
    pub(crate) fn kept(theme: &str, fonts: &str, size: &str) -> Self {
        Self {
            theme: Theme::from_name(theme).unwrap_or_default(),
            fonts: FontSet::from_name(fonts).unwrap_or_default(),
            size: TextSize::from_name(size).unwrap_or_default(),
        }
    }
}

/// A change to a profile's appearance, by name: only what changes. A name
/// not in its list is refused, naming the field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppearanceChange {
    pub theme: Option<String>,
    pub fonts: Option<String>,
    pub size: Option<String>,
}

impl AppearanceChange {
    pub fn is_empty(&self) -> bool {
        self.theme.is_none() && self.fonts.is_none() && self.size.is_none()
    }
}

/// When subtitles show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Subtitles {
    Off,
    /// When the audio isn't in the profile's language.
    #[default]
    Foreign,
    Always,
}

impl Subtitles {
    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Foreign => "foreign",
            Self::Always => "always",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "off" => Some(Self::Off),
            "foreign" => Some(Self::Foreign),
            "always" => Some(Self::Always),
            _ => None,
        }
    }
}

/// Who sees a profile's sessions in Activity
/// ([`Accounts::activity_audience`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActivityAudience {
    /// The profile's account, whose administrators always see it.
    pub account: Uuid,
    /// For an account holding an administrator, the owner's profile: only
    /// it and the profile's own account see it (as `sessions_seen` lists
    /// them). `None`: every administrator does.
    pub guarded: Option<Uuid>,
}

/// An account, as administrators list it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: Uuid,
    /// The sign-in name.
    pub name: String,
    pub home: bool,
    /// When it was disabled; none while it isn't.
    pub disabled: Option<i64>,
    pub password_change_needed: bool,
    /// It has a password: one linked through single sign-on may have none,
    /// and signs in only through its links (accounts.md#accounts-without-a-password).
    pub password: bool,
    pub created: i64,
    /// When a session or token of it was last used.
    pub last_seen: Option<i64>,
    /// Who asks sees its sessions' use: when it was last seen, and whether
    /// it's watching now. The owner's and administrators' accounts' are
    /// the owner's alone to see, and each account's own.
    pub sessions_seen: bool,
    /// A provider's group makes its main profile an administrator now,
    /// though its stored role may be less (accounts.md#single-sign-on).
    pub granted_admin: bool,
    /// Its two-step sign-in is on (accounts.md#two-step-sign-in).
    pub two_step: bool,
    /// With an authenticator app.
    pub two_step_app: bool,
    /// Its passkeys that work (accounts.md#passkeys).
    pub passkeys: i64,
    /// The server requires two-step sign-in of it: of everyone, and it has
    /// a password.
    pub two_step_required: bool,
    /// Its profiles, the main profile first, then by when they were added.
    pub profiles: Vec<Profile>,
}

impl Account {
    pub fn main(&self) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.main)
    }

    fn has_owner(&self) -> bool {
        self.profiles.iter().any(|p| p.role == Role::Owner)
    }

    fn has_administrator(&self) -> bool {
        self.granted_admin || self.profiles.iter().any(|p| p.role.is_admin())
    }
}

/// A session, as its account's list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub id: Uuid,
    /// The profile it's on now.
    pub profile: Uuid,
    pub profile_name: String,
    pub user_agent: String,
    /// Where it signed in from.
    pub address: String,
    pub path_home: Option<bool>,
    pub created: i64,
    pub last_used: i64,
}

/// A change to an account, by an administrator.
#[derive(Debug, Clone, Default)]
pub struct AccountChange {
    pub name: Option<String>,
    pub home: Option<bool>,
    pub disabled: Option<bool>,
}

/// A profile's languages (web.md#languages).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Languages {
    /// Its own language; none for the server's.
    pub own: Option<String>,
    /// The one Bosh's words are shown in when Bosh has no translation for
    /// its own; none for the browser's.
    pub interface: Option<String>,
}

/// A change to a profile's own settings. `Some(None)` clears a language.
#[derive(Debug, Clone, Default)]
pub struct ProfileChange {
    pub name: Option<String>,
    pub language: Option<Option<String>>,
    pub interface_language: Option<Option<String>>,
    pub audio_language: Option<Option<String>>,
    pub subtitles: Option<Subtitles>,
    pub subtitle_language: Option<Option<String>>,
    /// The profile's own alone: refused from any other profile's session.
    pub appearance: AppearanceChange,
    /// Its autoplay: the profile's own alone, as its appearance.
    pub autoplay: Option<bool>,
}

/// A change to those of a profile's settings a Jellyfin app has: how it
/// plays.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppSettingsChange {
    /// A language's tag, or [`ORIGINAL_LANGUAGE`].
    pub audio_language: Option<String>,
    pub subtitle_language: Option<String>,
    pub subtitles: Option<Subtitles>,
    pub autoplay: Option<bool>,
}

/// A picture to keep for a profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub bytes: Vec<u8>,
    pub content_type: &'static str,
    pub updated: i64,
}

/// What a picture is, by its first bytes: PNG, JPEG or WebP. SVG and the
/// rest aren't taken, whatever they say they are.
pub fn picture_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// The audio language that stands for each work's original language
/// (catalog keeps the same word, `catalog::ORIGINAL_LANGUAGE`): no
/// language tag is written so.
pub const ORIGINAL_LANGUAGE: &str = "original";

/// An audio language: [`ORIGINAL_LANGUAGE`], else a language tag as
/// [`check_language`] takes it.
fn check_audio_language(tag: Option<String>) -> Result<Option<String>, AccountsError> {
    match tag {
        Some(tag) if tag.trim() == ORIGINAL_LANGUAGE => Ok(Some(ORIGINAL_LANGUAGE.to_owned())),
        tag => check_language("audio_language", tag),
    }
}

/// A BCP 47 language tag as people pick them: `en`, `pt-BR`, `zh-Hant`;
/// refused as `field`, the one it was sent as.
fn check_language(field: &'static str, tag: Option<String>) -> Result<Option<String>, AccountsError> {
    let Some(tag) = tag else { return Ok(None) };
    let tag = tag.trim();
    let mut parts = tag.split('-');
    let first = parts.next().unwrap_or_default();
    let first_ok = (2..=3).contains(&first.len()) && first.bytes().all(|b| b.is_ascii_alphabetic());
    let rest_ok = parts.all(|p| (1..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()));
    if !first_ok || !rest_ok || tag.len() > 35 {
        return Err(AccountsError::Invalid { field, why: Refused::Language });
    }
    Ok(Some(tag.to_owned()))
}

/// Sets of a profile's audio and subtitle settings those there are, once
/// checked ([`check_audio_language`], [`check_language`]).
async fn set_tracks(
    tx: &mut Tx,
    id: Uuid,
    audio: Option<Option<String>>,
    subtitle: Option<Option<String>>,
    subtitles: Option<Subtitles>,
) -> Result<(), AccountsError> {
    if let Some(audio) = audio {
        sqlx::query!("UPDATE profiles SET audio_language = ?2 WHERE id = ?1", id, audio).execute(&mut **tx).await?;
    }
    if let Some(subtitle) = subtitle {
        sqlx::query!("UPDATE profiles SET subtitle_language = ?2 WHERE id = ?1", id, subtitle)
            .execute(&mut **tx)
            .await?;
    }
    if let Some(subtitles) = subtitles.map(Subtitles::name) {
        sqlx::query!("UPDATE profiles SET subtitles = ?2 WHERE id = ?1", id, subtitles).execute(&mut **tx).await?;
    }
    Ok(())
}

/// Sets a profile's autoplay, if there's one to set.
async fn set_autoplay(tx: &mut Tx, id: Uuid, autoplay: Option<bool>) -> Result<(), AccountsError> {
    if let Some(autoplay) = autoplay {
        sqlx::query!("UPDATE profiles SET autoplay = ?2 WHERE id = ?1", id, autoplay).execute(&mut **tx).await?;
    }
    Ok(())
}

/// A name from one of the appearance's lists, as kept; refused as `field`
/// when it isn't one.
fn checked_name<T>(
    field: &'static str,
    name: Option<&str>,
    from_name: fn(&str) -> Option<T>,
    to_name: fn(T) -> &'static str,
) -> Result<Option<&'static str>, AccountsError> {
    name.map(|n| from_name(n).map(to_name).ok_or(AccountsError::Invalid { field, why: Refused::Appearance }))
        .transpose()
}

type Tx = sqlx::Transaction<'static, sqlx::Sqlite>;

impl Accounts {
    // Reading -------------------------------------------------------------

    /// `profile`'s languages, for choosing the one Bosh is shown in; none
    /// once it's gone.
    pub async fn languages(&self, profile: Uuid) -> Result<Option<Languages>, AccountsError> {
        let row = sqlx::query!("SELECT language, interface_language FROM profiles WHERE id = ?1", profile)
            .fetch_optional(self.inner.db.read())
            .await?;
        Ok(row.map(|row| Languages { own: row.language, interface: row.interface_language }))
    }

    /// The profiles whose own language is the server's (none set): told
    /// when the server's changes, as their own has.
    pub async fn following_server_language(&self) -> Result<Vec<Uuid>, AccountsError> {
        Ok(sqlx::query_scalar!(r#"SELECT id AS "id!: Uuid" FROM profiles WHERE language IS NULL ORDER BY id"#)
            .fetch_all(self.inner.db.read())
            .await?)
    }

    /// The languages of the profile the session `token` opens, without
    /// counting as its use: for choosing the language a request is
    /// answered in, before the request is checked (a session that has
    /// ended is refused later, in that language). None for a token that
    /// opens no session.
    pub async fn session_languages(&self, token: &str) -> Result<Option<Languages>, AccountsError> {
        let Some(hash) = crate::session_hash(token) else { return Ok(None) };
        let row = sqlx::query!(
            "SELECT p.language, p.interface_language FROM sessions s JOIN profiles p ON p.id = s.profile_id
             WHERE s.token_hash = ?1",
            hash
        )
        .fetch_optional(self.inner.db.read())
        .await?;
        Ok(row.map(|row| Languages { own: row.language, interface: row.interface_language }))
    }

    pub(crate) async fn profiles_where(&self, account: Option<Uuid>) -> Result<Vec<Profile>, AccountsError> {
        let rows = sqlx::query!(
            r#"SELECT p.id AS "id: Uuid", p.account_id AS "account: Uuid", p.name, p.role, p.main AS "main: bool",
                      p.pin_hash IS NOT NULL AS "has_pin!: bool", pp.updated AS picture,
                      p.language, p.interface_language, p.audio_language, p.subtitles, p.subtitle_language, p.created,
                      p.theme, p.fonts, p.text_size, p.autoplay AS "autoplay: bool"
               FROM profiles p LEFT JOIN profile_pictures pp ON pp.profile_id = p.id
               WHERE ?1 IS NULL OR p.account_id = ?1
               ORDER BY p.main DESC, p.created, p.id"#,
            account
        )
        .fetch_all(self.inner.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| Profile {
                id: row.id,
                account: row.account,
                name: row.name,
                role: Role::from_number(row.role),
                main: row.main,
                has_pin: row.has_pin,
                picture: row.picture,
                language: row.language,
                interface_language: row.interface_language,
                audio_language: row.audio_language,
                subtitles: Subtitles::from_name(&row.subtitles).unwrap_or_default(),
                subtitle_language: row.subtitle_language,
                appearance: Appearance::kept(&row.theme, &row.fonts, &row.text_size),
                playing: Playing { autoplay: row.autoplay },
                created: row.created,
            })
            .collect())
    }

    /// How the profile `id` plays: its own settings, the defaults for a
    /// profile that isn't there.
    pub async fn playing(&self, id: Uuid) -> Result<Playing, AccountsError> {
        let autoplay = sqlx::query_scalar!(r#"SELECT autoplay AS "autoplay: bool" FROM profiles WHERE id = ?1"#, id)
            .fetch_optional(self.inner.db.read())
            .await?;
        Ok(autoplay.map_or_else(Playing::default, |autoplay| Playing { autoplay }))
    }

    /// The profile `id`, if there is one.
    pub(crate) async fn profile_row(&self, id: Uuid) -> Result<Option<Profile>, AccountsError> {
        let account = sqlx::query_scalar!(r#"SELECT account_id AS "a: Uuid" FROM profiles WHERE id = ?1"#, id)
            .fetch_optional(self.inner.db.read())
            .await?;
        let Some(account) = account else { return Ok(None) };
        Ok(self.profiles_where(Some(account)).await?.into_iter().find(|p| p.id == id))
    }

    async fn accounts_where(&self, id: Option<Uuid>) -> Result<Vec<Account>, AccountsError> {
        let pending = self.uses_pending();
        let now = self.now();
        let rows = sqlx::query!(
            r#"SELECT a.id AS "id: Uuid", a.name, a.home AS "home: bool", a.disabled AS "disabled: bool",
                      a.disabled_at, a.password_change_needed AS "password_change_needed: bool", a.created,
                      a.password_hash IS NOT NULL AS "password!: bool",
                      MAX(COALESCE((SELECT MAX(last_used) FROM sessions WHERE account_id = a.id), 0),
                          COALESCE((SELECT MAX(last_used) FROM jellyfin_tokens WHERE account_id = a.id), 0))
                          AS "last_seen!: i64",
                      EXISTS (SELECT 1 FROM admin_grants g WHERE g.account_id = a.id AND g.admin_until > ?2)
                          AS "granted_admin!: bool",
                      EXISTS (SELECT 1 FROM two_step t WHERE t.account_id = a.id) AS "two_step!: bool",
                      EXISTS (SELECT 1 FROM two_step t WHERE t.account_id = a.id AND t.app_sealed IS NOT NULL)
                          AS "two_step_app!: bool",
                      (SELECT COUNT(*) FROM working_passkeys k WHERE k.account_id = a.id) AS "passkeys!: i64",
                      a.password_hash IS NOT NULL
                          AND EXISTS (SELECT 1 FROM sign_in_settings s WHERE s.id = 1 AND s.two_step_required = 1)
                          AS "two_step_required!: bool"
               FROM accounts a WHERE ?1 IS NULL OR a.id = ?1 ORDER BY a.created, a.id"#,
            id,
            now
        )
        .fetch_all(self.inner.db.read())
        .await?;
        let mut profiles = self.profiles_where(id).await?;
        Ok(rows
            .into_iter()
            .map(|row| {
                let (theirs, rest) = profiles.drain(..).partition(|p| p.account == row.id);
                profiles = rest;
                let last_seen = pending.last_used_by(row.id, row.last_seen);
                Account {
                    id: row.id,
                    name: row.name,
                    home: row.home,
                    disabled: row.disabled.then_some(row.disabled_at.unwrap_or_default()),
                    password_change_needed: row.password_change_needed,
                    password: row.password,
                    created: row.created,
                    last_seen: (last_seen > 0).then_some(last_seen),
                    sessions_seen: true,
                    granted_admin: row.granted_admin,
                    two_step: row.two_step,
                    two_step_app: row.two_step_app,
                    passkeys: row.passkeys,
                    two_step_required: row.two_step_required,
                    profiles: theirs,
                }
            })
            .collect())
    }

    pub(crate) async fn account_row(&self, id: Uuid) -> Result<Account, AccountsError> {
        self.accounts_where(Some(id)).await?.into_iter().next().ok_or(AccountsError::NotFound)
    }

    // Who may ---------------------------------------------------------------

    /// Checks `viewer` may manage `account` as an administrator: accounts
    /// holding an administrator are the owner's to manage.
    pub(crate) async fn manage(&self, viewer: &SessionViewer, account: &Account) -> Result<(), AccountsError> {
        self.administration(viewer).await?;
        if account.has_administrator() && viewer.role != Role::Owner {
            return Err(AccountsError::Forbidden(Forbid::OwnerOnly));
        }
        Ok(())
    }

    /// How `viewer` reaches `profile`: as itself, as its account's main
    /// profile, or as an administrator (which checks administration) for
    /// another account's. Another profile of its own account is its main
    /// profile's, whatever `viewer`'s role; another account's profile is
    /// not there for anyone but administrators.
    async fn reach(&self, viewer: &SessionViewer, profile: &Profile) -> Result<Reach, AccountsError> {
        if viewer.profile == profile.id {
            return Ok(Reach::Itself);
        }
        if viewer.account == profile.account {
            // The household first: another profile of the account is its
            // main profile's to look after, an administrator's profile
            // that isn't the main one included (accounts.md#roles).
            return if viewer.main { Ok(Reach::Main) } else { Err(AccountsError::Forbidden(Forbid::NotYours)) };
        }
        if viewer.role.is_admin() {
            self.administration(viewer).await?;
            return Ok(Reach::Administrator);
        }
        Err(AccountsError::NotFound)
    }

    /// The profile `id` and how `viewer` reaches it.
    pub(crate) async fn reached(&self, viewer: &SessionViewer, id: Uuid) -> Result<(Profile, Reach), AccountsError> {
        let profile = self.profile_row(id).await?.ok_or(AccountsError::NotFound)?;
        let reach = self.reach(viewer, &profile).await?;
        Ok((profile, reach))
    }

    /// [`Self::reached`], to change it: an administrator only where it may
    /// manage the profile's account (accounts holding an administrator are
    /// the owner's).
    pub(crate) async fn reached_to_change(
        &self,
        viewer: &SessionViewer,
        id: Uuid,
    ) -> Result<(Profile, Reach), AccountsError> {
        let (profile, reach) = self.reached(viewer, id).await?;
        // Administration was checked in reaching it; the owner's rule as
        // `manage`'s.
        if reach == Reach::Administrator
            && viewer.role != Role::Owner
            && self.account_row(profile.account).await?.has_administrator()
        {
            return Err(AccountsError::Forbidden(Forbid::OwnerOnly));
        }
        Ok((profile, reach))
    }

    // Accounts --------------------------------------------------------------

    /// Every account, for administrators. Asking doesn't count as using
    /// administration: Users asks again each time something plays.
    pub async fn accounts(&self, viewer: &SessionViewer) -> Result<Vec<Account>, AccountsError> {
        self.administration_held(viewer)?;
        let mut accounts = self.accounts_where(None).await?;
        for account in &mut accounts {
            hide_sessions_use(viewer, account);
        }
        Ok(accounts)
    }

    /// The profiles whose play sessions and plays `viewer` sees in Activity
    /// (web.md#activity, accounts.md#sessions): every one to the owner; to
    /// another administrator, members' accounts' and its own account's,
    /// never the owner's or other administrators' accounts'. For
    /// administrators with administration confirmed; read afresh each
    /// time, so a change of role applies at once.
    /// Only checks administration, never extending it: Activity asks
    /// again every few seconds, which isn't someone using it.
    pub async fn activity_profiles(&self, viewer: &SessionViewer) -> Result<Vec<Profile>, AccountsError> {
        self.administration_held(viewer)?;
        let accounts = self.accounts_where(None).await?;
        Ok(accounts
            .into_iter()
            .filter(|a| a.id == viewer.account || sessions_seen(viewer, a).is_ok())
            .flat_map(|a| a.profiles)
            .collect())
    }

    /// `account`'s profiles' ids and names, by name.
    pub async fn profile_names_in(&self, account: Uuid) -> Result<Vec<(Uuid, String)>, AccountsError> {
        let rows = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", name FROM profiles WHERE account_id = ?1 ORDER BY name, id"#,
            account
        )
        .fetch_all(self.inner.db.read())
        .await?;
        Ok(rows.into_iter().map(|r| (r.id, r.name)).collect())
    }

    /// The ids of `account`'s profiles.
    pub async fn profile_ids(&self, account: Uuid) -> Result<Vec<Uuid>, AccountsError> {
        Ok(sqlx::query_scalar!(r#"SELECT id AS "id!: Uuid" FROM profiles WHERE account_id = ?1"#, account)
            .fetch_all(self.inner.db.read())
            .await?)
    }

    /// Who sees `profile`'s sessions in Activity besides members' accounts'
    /// administrators: `None` when any administrator does (a member's
    /// account), else its own account and the owner's. `Err(NotFound)` for
    /// a profile that isn't there.
    pub async fn activity_audience(&self, profile: Uuid) -> Result<ActivityAudience, AccountsError> {
        // One small read: it's asked for at each session's and download's
        // change.
        let now = self.now();
        let row = sqlx::query!(
            r#"SELECT p.account_id AS "account!: Uuid",
                      (EXISTS (SELECT 1 FROM profiles a WHERE a.account_id = p.account_id AND a.role IN (1, 2))
                       OR EXISTS (SELECT 1 FROM admin_grants g WHERE g.account_id = p.account_id AND g.admin_until > ?2))
                          AS "guarded!: bool",
                      (SELECT o.id FROM profiles o WHERE o.role = 1 LIMIT 1) AS "owner?: Uuid"
               FROM profiles p WHERE p.id = ?1"#,
            profile,
            now
        )
        .fetch_optional(self.inner.db.read())
        .await?
        .ok_or(AccountsError::NotFound)?;
        Ok(ActivityAudience {
            account: row.account,
            // No owner (not set up yet): its own account alone.
            guarded: row.guarded.then(|| row.owner.unwrap_or(Uuid::nil())),
        })
    }

    /// Every profile's name, by id, for administrators with administration
    /// confirmed (who paused a kind in Tasks). Only checks administration,
    /// as [`Self::activity_profiles`] does.
    pub async fn profile_names(&self, viewer: &SessionViewer) -> Result<Vec<(Uuid, String)>, AccountsError> {
        self.administration_held(viewer)?;
        let accounts = self.accounts_where(None).await?;
        Ok(accounts.into_iter().flat_map(|a| a.profiles).map(|p| (p.id, p.name)).collect())
    }

    /// One account, for administrators, or its own main profile.
    pub async fn account(&self, viewer: &SessionViewer, id: Uuid) -> Result<Account, AccountsError> {
        self.own_or_administered(viewer, id).await?;
        let mut account = self.account_row(id).await?;
        hide_sessions_use(viewer, &mut account);
        Ok(account)
    }

    /// Checks `viewer` may read `account`: it's their own and they're its
    /// main profile, or they're an administrator.
    async fn own_or_administered(&self, viewer: &SessionViewer, account: Uuid) -> Result<(), AccountsError> {
        if viewer.account == account {
            return if viewer.main { Ok(()) } else { Err(AccountsError::Forbidden(Forbid::MainProfileOnly)) };
        }
        if !viewer.role.is_admin() {
            return Err(AccountsError::NotFound);
        }
        self.administration(viewer).await
    }

    /// Makes an account directly (accounts.md#invitations): a member with
    /// every library and no age limit, whose password the person changes
    /// when they first sign in.
    pub async fn make_account(
        &self,
        viewer: &SessionViewer,
        name: &str,
        password: &str,
        profile_name: Option<&str>,
    ) -> Result<Account, AccountsError> {
        self.make_account_with_email(viewer, name, password, profile_name, None).await
    }

    pub async fn make_account_with_email(
        &self,
        viewer: &SessionViewer,
        name: &str,
        password: &str,
        profile_name: Option<&str>,
        email: Option<&str>,
    ) -> Result<Account, AccountsError> {
        self.administration(viewer).await?;
        // Its password would sign it in: while password sign-in is off,
        // accounts join through the provider (accounts.md#password-sign-in).
        if !self.password_sign_in().await? {
            return Err(AccountsError::Forbidden(Forbid::PasswordSignInOff));
        }
        let name = check_name("name", name)?;
        let profile_name = check_name("profile_name", profile_name.unwrap_or(&name))?;
        check_password(password, &name)?;
        let hash = self.inner.passwords.hash(password, self.random()).await?;
        let mut tx = self.inner.db.write().await?;
        let (account, _) =
            self.insert_account(&mut tx, &name, Some(&hash), &profile_name, Role::Member, false, true).await?;
        crate::email::initial(&mut tx, account, email).await?;
        tx.commit().await?;
        tracing::info!(account = %account, by = %viewer.account, "an administrator made an account");
        self.account_row(account).await
    }

    /// Adds an account and its main profile in `tx`.
    #[expect(clippy::too_many_arguments, reason = "an account's columns")]
    pub(crate) async fn insert_account(
        &self,
        tx: &mut Tx,
        name: &str,
        hash: Option<&str>,
        profile_name: &str,
        role: Role,
        home: bool,
        password_change_needed: bool,
    ) -> Result<(Uuid, Uuid), AccountsError> {
        let taken =
            sqlx::query_scalar!(r#"SELECT EXISTS (SELECT 1 FROM accounts WHERE name = ?1) AS "taken: bool""#, name)
                .fetch_one(&mut **tx)
                .await?;
        if taken {
            return Err(AccountsError::Invalid { field: "name", why: Refused::Taken });
        }
        let (account, profile, now) = (self.inner.context.new_id(), self.inner.context.new_id(), self.now());
        let role = role.number();
        sqlx::query!(
            "INSERT INTO accounts (id, name, password_hash, created, home, password_change_needed)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            account,
            name,
            hash,
            now,
            home,
            password_change_needed
        )
        .execute(&mut **tx)
        .await?;
        sqlx::query!(
            "INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, ?3, ?4, 1, ?5)",
            profile,
            account,
            profile_name,
            role,
            now
        )
        .execute(&mut **tx)
        .await?;
        Ok((account, profile))
    }

    /// Changes an account's sign-in name, home or whether it's disabled.
    /// Disabling ends its sessions and tokens at once; the owner's account
    /// is never disabled, and is always home.
    pub async fn change_account(
        &self,
        viewer: &SessionViewer,
        id: Uuid,
        change: AccountChange,
    ) -> Result<Account, AccountsError> {
        let account = self.account_row(id).await?;
        self.manage(viewer, &account).await?;
        let name = change.name.as_deref().map(|n| check_name("name", n)).transpose()?;
        if account.has_owner() && (change.home == Some(false) || change.disabled == Some(true)) {
            return Err(AccountsError::Forbidden(Forbid::TheOwner));
        }
        if id == viewer.account && change.disabled == Some(true) {
            return Err(AccountsError::Forbidden(Forbid::Yourself));
        }
        let now = self.now();
        let mut tx = self.inner.db.write().await?;
        if let Some(name) = &name {
            let taken = sqlx::query_scalar!(
                r#"SELECT EXISTS (SELECT 1 FROM accounts WHERE name = ?1 AND id != ?2) AS "taken: bool""#,
                name,
                id
            )
            .fetch_one(&mut *tx)
            .await?;
            if taken {
                return Err(AccountsError::Invalid { field: "name", why: Refused::Taken });
            }
            sqlx::query!("UPDATE accounts SET name = ?2 WHERE id = ?1", id, name).execute(&mut *tx).await?;
        }
        if let Some(home) = change.home {
            sqlx::query!("UPDATE accounts SET home = ?2 WHERE id = ?1", id, home).execute(&mut *tx).await?;
        }
        match change.disabled {
            Some(true) if account.disabled.is_none() => {
                sqlx::query!("UPDATE accounts SET disabled = 1, disabled_at = ?2 WHERE id = ?1", id, now)
                    .execute(&mut *tx)
                    .await?;
                end_everything(&mut tx, id, None, None).await?;
                self.forget_waiting(id);
            }
            Some(false) => {
                sqlx::query!("UPDATE accounts SET disabled = 0, disabled_at = NULL WHERE id = ?1", id)
                    .execute(&mut *tx)
                    .await?;
            }
            _ => {}
        }
        tx.commit().await?;
        if change.disabled == Some(true) {
            self.sign_ins_may_have_ended();
        }
        if change.home.is_some() || change.disabled.is_some() {
            self.home_changed();
        }
        let mut account = self.account_row(id).await?;
        hide_sessions_use(viewer, &mut account);
        Ok(account)
    }

    /// Deletes an account, its profiles and their data
    /// (accounts.md#disabling-and-deleting). Never the owner's, nor the
    /// asker's own.
    pub async fn delete_account(&self, viewer: &SessionViewer, id: Uuid) -> Result<(), AccountsError> {
        let account = self.account_row(id).await?;
        self.manage(viewer, &account).await?;
        if account.has_owner() {
            return Err(AccountsError::Forbidden(Forbid::TheOwner));
        }
        if id == viewer.account {
            return Err(AccountsError::Forbidden(Forbid::Yourself));
        }
        let mut tx = self.inner.db.write().await?;
        // Its profiles, sessions, tokens and pictures go with it; their data
        // in the other parts goes by the database's trigger.
        sqlx::query!("DELETE FROM accounts WHERE id = ?1", id).execute(&mut *tx).await?;
        tx.commit().await?;
        self.sign_ins_may_have_ended();
        self.home_changed();
        tracing::info!(account = %id, by = %viewer.account, "an account was deleted");
        Ok(())
    }

    /// Sets a password for someone else's account (accounts.md#passwords):
    /// it signs the account out everywhere, and the person chooses their
    /// own at their next sign-in.
    pub async fn set_password(&self, viewer: &SessionViewer, id: Uuid, password: &str) -> Result<(), AccountsError> {
        let account = self.account_row(id).await?;
        self.manage(viewer, &account).await?;
        if id == viewer.account {
            return Err(AccountsError::Forbidden(Forbid::Yourself));
        }
        self.replace_password(id, &account.name, password, true).await?;
        tracing::info!(account = %id, by = %viewer.account, "an administrator set an account's password");
        Ok(())
    }

    /// Sets `id`'s password for someone other than the person using it (an
    /// administrator, `bosh reset-password`), `change_needed` or not: it
    /// signs the account out everywhere, since the person may have lost
    /// control of it.
    pub(crate) async fn replace_password(
        &self,
        id: Uuid,
        name: &str,
        password: &str,
        change_needed: bool,
    ) -> Result<(), AccountsError> {
        check_password(password, name)?;
        let hash = self.inner.passwords.hash(password, self.random()).await?;
        let mut tx = self.inner.db.write().await?;
        sqlx::query!(
            "UPDATE accounts SET password_hash = ?2, password_change_needed = ?3 WHERE id = ?1",
            id,
            hash,
            change_needed
        )
        .execute(&mut *tx)
        .await?;
        end_everything(&mut tx, id, None, None).await?;
        self.forget_waiting(id);
        tx.commit().await?;
        self.sign_ins_may_have_ended();
        Ok(())
    }

    /// Hands ownership from the owner to `to`, another account's main
    /// profile that's an administrator, with the owner's password (and
    /// second step, where their two-step is on). The old
    /// owner stays an administrator; the new owner's account is home.
    pub async fn hand_over(
        &self,
        viewer: &SessionViewer,
        to: Uuid,
        password: &str,
        given: Option<crate::passkeys::Given<'_>>,
        device: &Device,
    ) -> Result<(), AccountsError> {
        if viewer.role != Role::Owner {
            return Err(AccountsError::Forbidden(Forbid::OwnerOnly));
        }
        self.administration(viewer).await?;
        let target = self.profile_row(to).await?.ok_or(AccountsError::NotFound)?;
        if target.role != Role::Administrator || !target.main || target.account == viewer.account {
            return Err(AccountsError::Conflict(Clash::NotAnAdministrator));
        }
        let target_account = self.account_row(target.account).await?;
        if target_account.disabled.is_some() {
            return Err(AccountsError::Conflict(Clash::Disabled));
        }
        // The owner keeps a password whatever the providers do.
        if !target_account.password {
            return Err(AccountsError::Conflict(Clash::NoPassword));
        }
        self.prove(viewer.account, password, given, device).await?;
        let (owner, admin) = (Role::Owner.number(), Role::Administrator.number());
        let mut tx = self.inner.db.write().await?;
        sqlx::query!("UPDATE profiles SET role = ?2 WHERE id = ?1", viewer.profile, admin).execute(&mut *tx).await?;
        let moved =
            sqlx::query!("UPDATE profiles SET role = ?2 WHERE id = ?1 AND role = ?3 AND main = 1", to, owner, admin)
                .execute(&mut *tx)
                .await?;
        if moved.rows_affected() != 1 {
            return Err(AccountsError::Conflict(Clash::NotAnAdministrator));
        }
        sqlx::query!("UPDATE accounts SET home = 1 WHERE id = ?1", target.account).execute(&mut *tx).await?;
        // The old owner's account may now sign in only with a password.
        crate::two_step::password_sign_in_holds(&mut tx).await?;
        tx.commit().await?;
        self.home_changed();
        tracing::info!(from = %viewer.profile, to = %to, "ownership was handed over");
        Ok(())
    }

    // Profiles ----------------------------------------------------------------

    /// The profiles of `viewer`'s account, for "Who's watching?": with
    /// whether switching to each asks for its PIN.
    pub async fn profiles_to_switch_to(&self, viewer: &SessionViewer) -> Result<Vec<(Profile, bool)>, AccountsError> {
        let profiles = self.profiles_where(Some(viewer.account)).await?;
        let mut out = Vec::with_capacity(profiles.len());
        for profile in profiles {
            let asks = self.asks_pin(viewer, &profile).await?;
            out.push((profile, asks));
        }
        Ok(out)
    }

    /// One profile: for itself, its account's main profile, or an
    /// administrator.
    pub async fn profile(&self, viewer: &SessionViewer, id: Uuid) -> Result<Profile, AccountsError> {
        Ok(self.reached(viewer, id).await?.0)
    }

    /// Adds a profile to `account`, by its main profile or an
    /// administrator. It's a member, and starts at the main profile's
    /// limits.
    pub async fn add_profile(
        &self,
        viewer: &SessionViewer,
        account: Uuid,
        name: &str,
    ) -> Result<Profile, AccountsError> {
        if !(viewer.account == account && viewer.main) {
            if viewer.account == account {
                return Err(AccountsError::Forbidden(Forbid::MainProfileOnly));
            }
            if !viewer.role.is_admin() {
                return Err(AccountsError::NotFound);
            }
            let target = self.account_row(account).await?;
            self.manage(viewer, &target).await?;
        }
        let name = check_name("name", name)?;
        let (id, now, member) = (self.inner.context.new_id(), self.now(), Role::Member.number());
        let mut tx = self.inner.db.write().await?;
        let main =
            sqlx::query_scalar!(r#"SELECT id AS "id: Uuid" FROM profiles WHERE account_id = ?1 AND main = 1"#, account)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(AccountsError::NotFound)?;
        let count = sqlx::query_scalar!("SELECT COUNT(*) FROM profiles WHERE account_id = ?1", account)
            .fetch_one(&mut *tx)
            .await?;
        if count >= PROFILES_AT_MOST {
            return Err(AccountsError::Conflict(Clash::TooManyProfiles));
        }
        sqlx::query!(
            "INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, ?3, ?4, 0, ?5)",
            id,
            account,
            name,
            member,
            now
        )
        .execute(&mut *tx)
        .await?;
        self.limits().copy(&mut tx, main, id).await?;
        tx.commit().await?;
        self.profile_row(id).await?.ok_or(AccountsError::NotFound)
    }

    /// Changes a profile's own settings: by itself, its account's main
    /// profile, or an administrator.
    pub async fn change_profile(
        &self,
        viewer: &SessionViewer,
        id: Uuid,
        change: ProfileChange,
    ) -> Result<Profile, AccountsError> {
        self.reached_to_change(viewer, id).await?;
        // How Bosh looks is the profile's own: not its main profile's, nor
        // an administrator's, to set or lock (accounts.md#appearance).
        if !change.appearance.is_empty() && viewer.profile != id {
            return Err(AccountsError::Forbidden(Forbid::AppearanceNotYours));
        }
        // So is how it plays (playback.md#the-queue).
        if change.autoplay.is_some() && viewer.profile != id {
            return Err(AccountsError::Forbidden(Forbid::PlayingNotYours));
        }
        let theme =
            checked_name("appearance.theme", change.appearance.theme.as_deref(), Theme::from_name, Theme::name)?;
        let fonts =
            checked_name("appearance.fonts", change.appearance.fonts.as_deref(), FontSet::from_name, FontSet::name)?;
        let size =
            checked_name("appearance.size", change.appearance.size.as_deref(), TextSize::from_name, TextSize::name)?;
        let name = change.name.as_deref().map(|n| check_name("name", n)).transpose()?;
        let language = change.language.map(|l| check_language("language", l)).transpose()?;
        let interface = change.interface_language.map(|l| check_language("interface_language", l)).transpose()?;
        let audio = change.audio_language.map(check_audio_language).transpose()?;
        let subtitle = change.subtitle_language.map(|l| check_language("subtitle_language", l)).transpose()?;
        let mut tx = self.inner.db.write().await?;
        if let Some(name) = name {
            sqlx::query!("UPDATE profiles SET name = ?2 WHERE id = ?1", id, name).execute(&mut *tx).await?;
        }
        if let Some(language) = language {
            sqlx::query!("UPDATE profiles SET language = ?2 WHERE id = ?1", id, language).execute(&mut *tx).await?;
        }
        if let Some(interface) = interface {
            sqlx::query!("UPDATE profiles SET interface_language = ?2 WHERE id = ?1", id, interface)
                .execute(&mut *tx)
                .await?;
        }
        set_tracks(&mut tx, id, audio, subtitle, change.subtitles).await?;
        if let Some(theme) = theme {
            sqlx::query!("UPDATE profiles SET theme = ?2 WHERE id = ?1", id, theme).execute(&mut *tx).await?;
        }
        if let Some(fonts) = fonts {
            sqlx::query!("UPDATE profiles SET fonts = ?2 WHERE id = ?1", id, fonts).execute(&mut *tx).await?;
        }
        if let Some(size) = size {
            sqlx::query!("UPDATE profiles SET text_size = ?2 WHERE id = ?1", id, size).execute(&mut *tx).await?;
        }
        set_autoplay(&mut tx, id, change.autoplay).await?;
        tx.commit().await?;
        self.profile_row(id).await?.ok_or(AccountsError::NotFound)
    }

    /// Changes how a Jellyfin token's own profile plays, as
    /// [`Self::change_profile`] does for the profile itself.
    pub async fn jellyfin_change_settings(
        &self,
        token: &TokenViewer,
        change: AppSettingsChange,
    ) -> Result<(), AccountsError> {
        let audio = change.audio_language.map(|l| check_audio_language(Some(l))).transpose()?;
        let subtitle = change.subtitle_language.map(|l| check_language("subtitle_language", Some(l))).transpose()?;
        let mut tx = self.inner.db.write().await?;
        set_tracks(&mut tx, token.profile, audio, subtitle, change.subtitles).await?;
        set_autoplay(&mut tx, token.profile, change.autoplay).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Makes a profile an administrator or a member: the owner's alone
    /// (accounts.md#roles). A profile is an administrator only while its
    /// account's main profile is one; a main profile made a member takes
    /// its account's other administrators with it.
    pub async fn set_role(&self, viewer: &SessionViewer, id: Uuid, role: Role) -> Result<Profile, AccountsError> {
        if viewer.role != Role::Owner {
            return Err(if viewer.role.is_admin() {
                AccountsError::Forbidden(Forbid::OwnerOnly)
            } else {
                AccountsError::Forbidden(Forbid::AdminsOnly)
            });
        }
        self.administration(viewer).await?;
        let profile = self.profile_row(id).await?.ok_or(AccountsError::NotFound)?;
        if role == Role::Owner {
            return Err(AccountsError::Invalid { field: "role", why: Refused::Role });
        }
        if profile.role == Role::Owner {
            return Err(AccountsError::Forbidden(Forbid::OwnersRole));
        }
        let mut tx = self.inner.db.write().await?;
        if role == Role::Administrator && !profile.main {
            let main_role =
                sqlx::query_scalar!("SELECT role FROM profiles WHERE account_id = ?1 AND main = 1", profile.account)
                    .fetch_one(&mut *tx)
                    .await?;
            if !Role::from_number(main_role).is_admin() {
                return Err(AccountsError::Forbidden(Forbid::AdminUnderMember));
            }
        }
        let number = role.number();
        if role == Role::Member && profile.main {
            let (member, admin) = (Role::Member.number(), Role::Administrator.number());
            sqlx::query!(
                "UPDATE profiles SET role = ?2 WHERE account_id = ?1 AND role = ?3",
                profile.account,
                member,
                admin
            )
            .execute(&mut *tx)
            .await?;
        } else {
            sqlx::query!("UPDATE profiles SET role = ?2 WHERE id = ?1", id, number).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        tracing::info!(profile = %id, role = role.name(), "the owner changed a profile's role");
        self.profile_row(id).await?.ok_or(AccountsError::NotFound)
    }

    /// Deletes a profile and its data: by its account's main profile or an
    /// administrator (the owner, for an administrator's profile). The main
    /// profile goes only with its account. Its sessions end with it.
    pub async fn delete_profile(&self, viewer: &SessionViewer, id: Uuid) -> Result<(), AccountsError> {
        let (profile, reach) = self.reached_to_change(viewer, id).await?;
        if profile.main {
            return Err(AccountsError::Forbidden(Forbid::MainProfile));
        }
        // An administrator's profile is the owner's to delete: its account
        // holds an administrator, which `reached_to_change` saw to.
        if reach == Reach::Itself {
            return Err(AccountsError::Forbidden(Forbid::NotYours));
        }
        // Its sessions end with it: moved to another profile, a child's
        // device would be its parent's without the PIN.
        let mut tx = self.inner.db.write().await?;
        let mut devices =
            sqlx::query_scalar!("DELETE FROM sessions WHERE profile_id = ?1 RETURNING sign_in_device", id)
                .fetch_all(&mut *tx)
                .await?;
        devices.extend(
            sqlx::query_scalar!("DELETE FROM jellyfin_tokens WHERE profile_id = ?1 RETURNING sign_in_device", id)
                .fetch_all(&mut *tx)
                .await?,
        );
        crate::alerts::forget_devices(&mut tx, profile.account, devices).await?;
        sqlx::query!("DELETE FROM profiles WHERE id = ?1", id).execute(&mut *tx).await?;
        tx.commit().await?;
        self.sign_ins_may_have_ended();
        self.home_changed();
        Ok(())
    }

    /// Checks `viewer` may change `id`'s own settings that other parts keep
    /// (its order of the libraries): the profile itself or its account's
    /// main profile.
    pub async fn may_set_for(&self, viewer: &SessionViewer, id: Uuid) -> Result<Profile, AccountsError> {
        let profile = self.profile_row(id).await?.ok_or(AccountsError::NotFound)?;
        // Another account's: never administration's, so it isn't asked for.
        if profile.account != viewer.account {
            let known = viewer.role.is_admin();
            return Err(if known { AccountsError::Forbidden(Forbid::NotYours) } else { AccountsError::NotFound });
        }
        self.reach(viewer, &profile).await?;
        Ok(profile)
    }

    /// Sets a profile's picture: by itself or its account's main profile.
    pub async fn set_picture(&self, viewer: &SessionViewer, id: Uuid, bytes: Vec<u8>) -> Result<i64, AccountsError> {
        self.may_set_for(viewer, id).await?;
        let content_type = picture_type(&bytes)
            .filter(|_| bytes.len() <= PICTURE_AT_MOST)
            .ok_or(AccountsError::Invalid { field: "picture", why: Refused::Picture })?;
        let now = self.now();
        let mut tx = self.inner.db.write().await?;
        sqlx::query!(
            "INSERT INTO profile_pictures (profile_id, bytes, content_type, updated) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (profile_id) DO UPDATE SET bytes = ?2, content_type = ?3, updated = ?4",
            id,
            bytes,
            content_type,
            now
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(now)
    }

    /// Removes a profile's picture: by itself, its account's main profile
    /// or an administrator.
    pub async fn remove_picture(&self, viewer: &SessionViewer, id: Uuid) -> Result<(), AccountsError> {
        self.reached_to_change(viewer, id).await?;
        let mut tx = self.inner.db.write().await?;
        sqlx::query!("DELETE FROM profile_pictures WHERE profile_id = ?1", id).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    /// A profile's picture: for any profile of its account, and
    /// administrators.
    pub async fn picture(&self, viewer: &SessionViewer, id: Uuid) -> Result<Picture, AccountsError> {
        let profile = self.profile_row(id).await?.ok_or(AccountsError::NotFound)?;
        if profile.account != viewer.account {
            if !viewer.role.is_admin() {
                return Err(AccountsError::NotFound);
            }
            self.administration(viewer).await?;
        }
        let row = sqlx::query!("SELECT bytes, updated FROM profile_pictures WHERE profile_id = ?1", id)
            .fetch_optional(self.inner.db.read())
            .await?
            .ok_or(AccountsError::NotFound)?;
        // Known again from its bytes, which were checked as it was set.
        let content_type = picture_type(&row.bytes).ok_or(AccountsError::NotFound)?;
        Ok(Picture { bytes: row.bytes, content_type, updated: row.updated })
    }

    // Sessions and passwords --------------------------------------------------

    /// An account's sessions, most recently used first: for its main
    /// profile, or an administrator (the owner, for an account holding an
    /// administrator).
    pub async fn sessions(&self, viewer: &SessionViewer, account: Uuid) -> Result<Vec<Session>, AccountsError> {
        self.own_or_administered(viewer, account).await?;
        if viewer.account != account {
            sessions_seen(viewer, &self.account_row(account).await?)?;
        }
        let pending = self.uses_pending();
        let (idle_since, began_after) = (self.now() - ms(crate::SESSION_IDLE), self.now() - ms(crate::SESSION_AT_MOST));
        let rows = sqlx::query!(
            r#"SELECT s.id AS "id: Uuid", s.profile_id AS "profile: Uuid", p.name AS profile_name, s.user_agent,
                      s.path_home AS "path_home: bool", s.address, s.created, s.last_used
               FROM sessions s JOIN profiles p ON p.id = s.profile_id
               WHERE s.account_id = ?1 AND s.created >= ?2"#,
            account,
            began_after
        )
        .fetch_all(self.inner.db.read())
        .await?;
        let mut sessions: Vec<_> = rows
            .into_iter()
            .map(|row| Session {
                id: row.id,
                profile: row.profile,
                profile_name: row.profile_name,
                user_agent: row.user_agent,
                address: row.address,
                path_home: row.path_home,
                created: row.created,
                last_used: pending.last_used(row.id, row.last_used),
            })
            .filter(|s| s.last_used >= idle_since)
            .collect();
        sessions.sort_by(|a, b| b.last_used.cmp(&a.last_used).then(a.id.cmp(&b.id)));
        Ok(sessions)
    }

    /// Ends one of an account's sessions: by its main profile, or an
    /// administrator (the owner, for an account with an administrator,
    /// whose sessions others don't see: not found).
    pub async fn end_session(&self, viewer: &SessionViewer, account: Uuid, session: Uuid) -> Result<(), AccountsError> {
        self.may_sign_out(viewer, account).await?;
        let mut tx = self.inner.db.write().await?;
        let device = sqlx::query_scalar!(
            "DELETE FROM sessions WHERE id = ?1 AND account_id = ?2 RETURNING sign_in_device",
            session,
            account
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AccountsError::NotFound)?;
        crate::alerts::forget_devices(&mut tx, account, [device]).await?;
        tx.commit().await?;
        self.sign_ins_may_have_ended();
        Ok(())
    }

    /// Signs an account out everywhere (accounts.md#apps-and-tools): its
    /// sessions, Jellyfin tokens and app passwords, but `viewer`'s own
    /// session when it's the account's.
    pub async fn sign_out_everywhere(&self, viewer: &SessionViewer, account: Uuid) -> Result<(), AccountsError> {
        self.may_sign_out(viewer, account).await?;
        let keep = (viewer.account == account).then_some(viewer.session);
        let mut tx = self.inner.db.write().await?;
        end_everything(&mut tx, account, keep, None).await?;
        if keep.is_none() {
            sqlx::query!(
                "INSERT INTO notification_events(profile, kind, detail)
                          SELECT id, 'security', 'signed_out' FROM profiles WHERE main AND account_id = ?1",
                account
            )
            .execute(&mut *tx)
            .await?;
        }
        self.forget_waiting(account);
        tx.commit().await?;
        self.sign_ins_may_have_ended();
        Ok(())
    }

    async fn may_sign_out(&self, viewer: &SessionViewer, account: Uuid) -> Result<(), AccountsError> {
        if viewer.account == account {
            return self.own_or_administered(viewer, account).await;
        }
        let target = self.account_row(account).await?;
        if !viewer.role.is_admin() {
            return Err(AccountsError::NotFound);
        }
        self.administration(viewer).await?;
        // `manage`'s owner rule, as not found: the owner's and
        // administrators' sessions aren't seen by other administrators.
        sessions_seen(viewer, &target)
    }

    /// Changes the account's own password, with the current one, from its
    /// main profile (accounts.md#passwords). An account with no password
    /// (linked through single sign-on) sets one with its identity confirmed
    /// recently: through the provider
    /// again (accounts.md#accounts-without-a-password); `current` is then
    /// ignored. With `sign_out_elsewhere`, its
    /// other sessions, its Jellyfin tokens and its app passwords end; this session stays
    /// either way, and what was confirmed elsewhere ends.
    pub async fn change_password(
        &self,
        viewer: &SessionViewer,
        current: &str,
        given: Option<crate::passkeys::Given<'_>>,
        new: &str,
        sign_out_elsewhere: bool,
        device: &Device,
    ) -> Result<(), AccountsError> {
        if !viewer.main {
            return Err(AccountsError::Forbidden(Forbid::MainProfileOnly));
        }
        let row = sqlx::query!(
            r#"SELECT name, password_hash IS NOT NULL AS "password!: bool" FROM accounts WHERE id = ?1"#,
            viewer.account
        )
        .fetch_optional(self.inner.db.read())
        .await?
        .ok_or(AccountsError::NotFound)?;
        check_password(new, &row.name)?;
        if row.password {
            self.prove(viewer.account, current, given, device).await?;
        } else if !viewer.confirmed {
            return Err(AccountsError::ConfirmationRequired);
        }
        let hash = self.inner.passwords.hash(new, self.random()).await?;
        let mut tx = self.inner.db.write().await?;
        sqlx::query!(
            "UPDATE accounts SET password_hash = ?2, password_change_needed = 0 WHERE id = ?1",
            viewer.account,
            hash
        )
        .execute(&mut *tx)
        .await?;
        if sign_out_elsewhere {
            end_everything(&mut tx, viewer.account, Some(viewer.session), None).await?;
            self.forget_waiting(viewer.account);
        } else {
            sqlx::query!(
                "UPDATE sessions SET confirmed_until = 0, email_until = 0, email_second = 0
                 WHERE account_id = ?1 AND id != ?2",
                viewer.account,
                viewer.session
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        if sign_out_elsewhere {
            self.sign_ins_may_have_ended();
        }
        Ok(())
    }
}

/// Checks `viewer`, an administrator of another account, sees
/// `account`'s sessions: the owner's and administrators' are the
/// owner's alone to see and end (accounts.md#sessions), and answer as
/// not there to anyone else.
fn sessions_seen(viewer: &SessionViewer, account: &Account) -> Result<(), AccountsError> {
    if account.has_administrator() && viewer.role != Role::Owner {
        return Err(AccountsError::NotFound);
    }
    Ok(())
}

/// Leaves out when `account`'s sessions were last used where `viewer`
/// doesn't see them ([`sessions_seen`]); its own account's always shows.
fn hide_sessions_use(viewer: &SessionViewer, account: &mut Account) {
    if account.id != viewer.account && sessions_seen(viewer, account).is_err() {
        account.last_seen = None;
        account.sessions_seen = false;
    }
}

/// How who asks reaches a profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reach {
    Itself,
    /// As its account's main profile.
    Main,
    /// As an administrator, with administration confirmed.
    Administrator,
}

/// Ends `account`'s sessions (but `keep`), its Jellyfin tokens (but
/// `keep_token`) and its app passwords (accounts.md#apps-and-tools), and
/// forgets the devices they were on. Tool tokens, when they come, are
/// never ended here.
pub(crate) async fn end_everything(
    tx: &mut Tx,
    account: Uuid,
    keep: Option<Uuid>,
    keep_token: Option<Uuid>,
) -> Result<(), AccountsError> {
    sqlx::query!("DELETE FROM sessions WHERE account_id = ?1 AND (?2 IS NULL OR id != ?2)", account, keep)
        .execute(&mut **tx)
        .await?;
    sqlx::query!("DELETE FROM jellyfin_tokens WHERE account_id = ?1 AND (?2 IS NULL OR id != ?2)", account, keep_token)
        .execute(&mut **tx)
        .await?;
    sqlx::query!("DELETE FROM app_passwords WHERE account_id = ?1", account).execute(&mut **tx).await?;
    // An app approved but not signed in yet would sign in after it.
    sqlx::query!("DELETE FROM quick_connect_requests WHERE account_id = ?1", account).execute(&mut **tx).await?;
    crate::alerts::forget_ended_devices(tx, account).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_known_by_their_first_bytes() {
        assert_eq!(picture_type(b"\x89PNG\r\n\x1a\n...."), Some("image/png"));
        assert_eq!(picture_type(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(picture_type(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(picture_type(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"), None);
        assert_eq!(picture_type(b"RIFF"), None);
    }

    #[test]
    fn languages_are_tags() {
        let check = |tag: Option<&str>| check_language("language", tag.map(str::to_owned));
        assert_eq!(check(Some(" pt-BR ")).unwrap().as_deref(), Some("pt-BR"));
        assert_eq!(check(Some("zh-Hant")).unwrap().as_deref(), Some("zh-Hant"));
        assert_eq!(check(None).unwrap(), None);
        assert!(check(Some("english")).is_err());
        assert!(check(Some("en-")).is_err());
        assert!(check(Some("e")).is_err());
        assert!(matches!(
            check_language("audio_language", Some("e".into())),
            Err(AccountsError::Invalid { field: "audio_language", .. })
        ));
    }
}
