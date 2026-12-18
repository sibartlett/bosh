//! Profiles' limits ([accounts.md](../../../specs/accounts.md#limits)): the
//! libraries a profile sees, its age limit (a rating, a plain age or a
//! birthday), the labels hidden and shown, and how it plays (streams,
//! conversion, subtitles, downloads, Live TV), stored per profile and
//! turned into the catalog's [`Access`] for every request.
//!
//! Limits narrow, never widen: a profile sees a work only when its own
//! limits allow it and, for an account's other profiles, its main
//! profile's do too. Administrators have none.
//!
//! The accounts part reaches them through its `ProfileLimitsSink`, which
//! the `bosh` crate gives it: [`ProfileLimits::give_invitation_in`] as an
//! invitation is accepted, [`Seer::start_profile_in`] as a profile is
//! added, and [`Seer::sees_more`] as a switch asks whether to want a PIN.
//! A deleted profile's limits go with its row.

mod store;
mod words;

use catalog::ratings::{AGE_AT_MOST, limit_age};
use catalog::{Access, Rule};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

/// Labels as limits keep them: each list at most [`LABELS_AT_MOST`], each
/// label at most [`LABEL_AT_MOST`] characters.
pub use catalog::{LABEL_AT_MOST, LABELS_AT_MOST};
pub use store::{Household, LimitsError, MainProfile, NoHousehold, ProfileLimits, Seer, Who};
pub use words::{Line, LineKind, Reason, Verdict, check, summary};

/// Streams at once, unless a limit says (accounts.md#limits).
pub const STREAMS: u32 = 3;
/// The most streams a limit allows.
pub const STREAMS_AT_MOST: u32 = 20;
/// Libraries a limit names.
pub const LIBRARIES_AT_MOST: usize = 1000;
/// The most Live TV groups a limit names: a lineup's most.
pub const LIVE_GROUPS_AT_MOST: usize = 5000;
/// The earliest birth year a birthday limit takes.
pub const BORN_SINCE: u16 = 1900;
/// The offline limits a profile's downloads may have, in days.
pub const OFFLINE_DAYS: [u32; 5] = [1, 3, 7, 14, 30];
/// The most devices "only on chosen devices" names: an account's devices
/// at most.
pub const CHOSEN_DEVICES_AT_MOST: usize = 64;

/// A profile's limits, as an administrator or its account's main profile
/// set them. The default is none: every library, any rating, no labels,
/// and playing as anyone may.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct Limits {
    /// The libraries it sees; null for every library, and new ones as
    /// they're added.
    pub libraries: Option<Vec<Uuid>>,
    /// Its age limit; null for none.
    pub age: Option<AgeLimit>,
    /// With an age limit, whether works with no rating show.
    pub unrated: bool,
    /// Works with any of these labels never show, whatever else says.
    pub hidden: Vec<String>,
    /// Works with these labels: with an age limit, shown past it
    /// (`as_well`) or shown alone (`instead`); with none, shown alone when
    /// `show` is `instead` ("only show works with these labels"), and
    /// otherwise left over from an age limit since removed, doing nothing.
    pub shown: Vec<String>,
    pub show: ShowMode,
    /// Live TV: whether it watches and records.
    pub live_tv: LiveTv,
    /// The Live TV groups it sees; null for every group, and new ones as
    /// they come (live.md#the-lineup).
    pub live_groups: Option<Vec<Uuid>>,
    /// Streams at once, 1 to 20.
    pub streams: u32,
    /// Whether it plays away from home: stored until remote access tells
    /// home from away (phase 1d).
    pub away: bool,
    /// Whether its playback may be converted: off, only copies that play
    /// as they are start.
    pub conversion: bool,
    /// Its best quality away from home: stored until remote access (phase
    /// 1d).
    pub away_quality: AwayQuality,
    /// Whether it may add subtitles to copies: stored until subtitles can
    /// be added (playback.md#subtitles).
    pub subtitles: bool,
    /// Whether it may download copies' files to the device it's on: as
    /// they are, in the Jellyfin-compatible API, or converted, with
    /// conversion allowed too (playback.md#converted-downloads). On by
    /// default.
    pub downloads: bool,
    /// Where it downloads, with `downloads` on: null on any of the
    /// account's devices that keep downloads, ones added later too; else
    /// only these.
    pub download_devices: Option<Vec<Uuid>>,
    /// Whether it sends downloads to the account's other devices: only to
    /// those `download_devices` allows.
    pub send_downloads: bool,
    /// Whether it manages the account's downloads and devices: sees and
    /// removes every profile's downloads, renames and removes devices, and
    /// says whether they remove downloads once watched. Never with a limit
    /// on what it sees ([`Limits::limits_seeing`]), its own or its main
    /// profile's.
    pub manage_downloads: bool,
    /// For a profile with an age limit or a PIN: how many days its
    /// downloads play without their device reaching the server, one of
    /// [`OFFLINE_DAYS`]; null for as long as they're kept
    /// (playback.md#converted-downloads).
    pub offline_days: Option<u32>,
    /// Whether it may request titles, sent straight to Radarr or Sonarr
    /// (automation.md#phase-7-requests-through-radarr-and-sonarr): off for
    /// a new profile, and set only by an administrator. An
    /// administrator's main profile always may, its other profiles never
    /// ([`may_request`]).
    pub wanting: bool,
}

/// Whether a profile may request titles: an administrator's main profile
/// always; an administrator's other profiles, whose limits can't be set,
/// never; anyone else as its Wanting limit (`own`, its own limits) says
/// (accounts.md#limits).
pub fn may_request(who: &Who, own: &Limits) -> bool {
    if who.admin { who.main.is_none_or(|m| m.id == who.profile) } else { own.wanting }
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            libraries: None,
            age: None,
            unrated: false,
            hidden: Vec::new(),
            shown: Vec::new(),
            show: ShowMode::AsWell,
            live_tv: LiveTv::default(),
            live_groups: None,
            streams: STREAMS,
            away: true,
            conversion: true,
            away_quality: AwayQuality::Original,
            subtitles: true,
            downloads: true,
            download_devices: None,
            send_downloads: false,
            manage_downloads: false,
            offline_days: None,
            wanting: false,
        }
    }
}

/// An age limit, picked one of three ways; always an age underneath
/// (accounts.md#age-limits).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "how", rename_all = "snake_case")]
pub enum AgeLimit {
    /// A rating in a country's system: "12A" in `GB`.
    Rating { country: String, rating: String },
    /// A plain age, 0 to 21.
    Age { age: u8 },
    /// The month (1 to 12) and year of birth, never the day: the
    /// profile's age, going up on the first of that month, until 21.
    Birthday { month: u8, year: u16 },
}

/// How shown labels show.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ShowMode {
    /// As well as the rest: past the age limit, or unrated.
    #[default]
    AsWell,
    /// Instead of the rest: only works with one of the labels.
    Instead,
}

/// Live TV's limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct LiveTv {
    pub watch: bool,
    pub record: bool,
}

impl Default for LiveTv {
    fn default() -> Self {
        Self { watch: true, record: true }
    }
}

/// The best quality away from home.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AwayQuality {
    #[default]
    Original,
    /// 1080p, 8 Mbps.
    P1080,
    /// 720p, 4 Mbps.
    P720,
    /// 480p, 2 Mbps.
    P480,
}

impl AwayQuality {
    fn rank(self) -> u8 {
        match self {
            Self::Original => 3,
            Self::P1080 => 2,
            Self::P720 => 1,
            Self::P480 => 0,
        }
    }
}

/// A month: the year, and 1 to 12.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, ToSchema)]
pub struct Month {
    pub year: i64,
    #[schema(minimum = 1, maximum = 12)]
    pub month: u8,
}

impl Month {
    /// This month, as limits read it: in the server's time zone, so a
    /// birthday's limit goes up as its month begins at home.
    pub fn now(context: &context::Context) -> Self {
        let today = context.zone().date_at(context.now_ms());
        Self { year: i64::from(today.year()), month: u8::try_from(today.month()).unwrap_or(1) }
    }

    /// The month `ms` milliseconds since 1970 falls in, in UTC (limits read
    /// this month in the server's time zone: `ProfileLimits::now`).
    pub fn of_ms(ms: i64) -> Self {
        let date = context::time::date_of(ms.div_euclid(86_400_000));
        Self { year: i64::from(date.year()), month: u8::try_from(date.month()).unwrap_or(1) }
    }

    /// The month after this one.
    pub fn next(self) -> Self {
        if self.month >= 12 { Self { year: self.year + 1, month: 1 } } else { Self { month: self.month + 1, ..self } }
    }
}

/// A field of [`Limits`] that can't be used, and the key of why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Invalid {
    pub field: &'static str,
    pub why: &'static str,
}

fn invalid(field: &'static str, why: &'static str) -> Invalid {
    Invalid { field, why }
}

impl AgeLimit {
    /// The age the limit holds a profile to in `now`; `None` once a
    /// birthday's limit has ended at 21. A rating its system no longer has
    /// (the table changed since it was set) holds to all ages only: a
    /// limit that can't be read is the tightest, never none.
    pub fn age_in(&self, now: Month) -> Option<u8> {
        match self {
            Self::Rating { country, rating } => Some(limit_age(country, rating).unwrap_or(0)),
            Self::Age { age } => Some(*age),
            Self::Birthday { month, year } => {
                let age = now.year - i64::from(*year) - i64::from(now.month < *month);
                let age = age.max(0);
                (age < i64::from(AGE_AT_MOST)).then(|| u8::try_from(age).unwrap_or(AGE_AT_MOST))
            }
        }
    }

    /// Whether it's a rating its system no longer has (the table changed
    /// since it was set): it holds to works for all ages until it's
    /// chosen again.
    pub fn is_unknown_rating(&self) -> bool {
        matches!(self, Self::Rating { country, rating } if limit_age(country, rating).is_none())
    }

    /// When a birthday's limit next goes up, and to what: the first of the
    /// birth month. `None` for other limits, and once it has ended.
    pub fn next_birthday(&self, now: Month) -> Option<(Month, Option<u8>)> {
        let Self::Birthday { month, .. } = self else { return None };
        let age = self.age_in(now)?;
        let year = if now.month < *month { now.year } else { now.year + 1 };
        let next = age.saturating_add(1);
        Some((Month { year, month: *month }, (next < AGE_AT_MOST).then_some(next)))
    }
}

impl Limits {
    /// These limits with an account's main profile's download permissions
    /// (accounts.md#limits): all of them while the account downloads at
    /// all (`downloads`, the account's setting, an administrator's to
    /// turn off), none while it doesn't; and never managing with a limit
    /// on what it sees.
    pub fn with_main_downloads(self) -> Self {
        let on = self.downloads;
        Self { download_devices: None, send_downloads: on, manage_downloads: on && !self.limits_seeing(), ..self }
    }

    /// Whether these limit what the profile sees: an age limit, libraries,
    /// or labels hidden or shown. Such a profile never manages the
    /// account's downloads (accounts.md#limits).
    pub fn limits_seeing(&self) -> bool {
        self.age.is_some() || self.libraries.is_some() || !self.hidden.is_empty() || !self.shown.is_empty()
    }

    /// Whether every field can be used, as of `now` (a birthday can't be
    /// in the future).
    pub fn check(&self, now: Month) -> Result<(), Invalid> {
        if self.libraries.as_ref().is_some_and(|l| l.len() > LIBRARIES_AT_MOST) {
            return Err(invalid("libraries", "limits.invalid.tooManyLibraries"));
        }
        if self.live_groups.as_ref().is_some_and(|g| g.len() > LIVE_GROUPS_AT_MOST) {
            return Err(invalid("live_groups", "limits.invalid.tooManyGroups"));
        }
        match &self.age {
            Some(AgeLimit::Rating { country, rating }) => {
                if limit_age(country, rating).is_none() {
                    return Err(invalid("age", "limits.invalid.noSuchRating"));
                }
            }
            Some(AgeLimit::Age { age }) if *age > AGE_AT_MOST => {
                return Err(invalid("age", "limits.invalid.ageTooHigh"));
            }
            Some(AgeLimit::Birthday { month, year }) => {
                let born = Month { year: i64::from(*year), month: *month };
                if !(1..=12).contains(month) || *year < BORN_SINCE || born > now {
                    return Err(invalid("age", "limits.invalid.birthday"));
                }
            }
            _ => {}
        }
        for (field, labels) in [("hidden", &self.hidden), ("shown", &self.shown)] {
            if let Err(err) = catalog::clean_labels(labels) {
                let too_many =
                    matches!(err, catalog::CatalogError::Invalid { why: "catalog.invalid.tooManyLabels", .. });
                let why = if too_many { "limits.invalid.tooManyLabels" } else { "limits.invalid.labels" };
                return Err(invalid(field, why));
            }
        }
        if !(1..=STREAMS_AT_MOST).contains(&self.streams) {
            return Err(invalid("streams", "limits.invalid.streams"));
        }
        if self.offline_days.is_some_and(|days| !OFFLINE_DAYS.contains(&days)) {
            return Err(invalid("offline_days", "limits.invalid.offlineDays"));
        }
        if self.download_devices.as_ref().is_some_and(|d| d.len() > CHOSEN_DEVICES_AT_MOST) {
            return Err(invalid("download_devices", "limits.invalid.downloadDevices"));
        }
        if self.manage_downloads && self.limits_seeing() {
            return Err(invalid("manage_downloads", "limits.invalid.manageWithLimits"));
        }
        Ok(())
    }

    /// As [`Limits::check`], for limits an invitation carries: the same
    /// checks, a birthday's included (the limit grows with them from the
    /// start).
    pub fn check_for_invitation(&self, now: Month) -> Result<(), Invalid> {
        self.check(now)
    }

    /// As [`Limits::cleaned`], but never losing a label: for limits kept
    /// though they don't pass [`Limits::check`], where cleaning would drop
    /// a list it can't keep whole, and so hide less, or show more.
    pub fn kept(mut self) -> Self {
        let keep = |labels: &[String]| {
            let mut out: Vec<String> = Vec::with_capacity(labels.len());
            for label in labels.iter().map(|l| l.trim()).filter(|l| !l.is_empty()) {
                if !out.iter().any(|seen| seen.eq_ignore_ascii_case(label)) {
                    out.push(label.to_owned());
                }
            }
            out
        };
        self.hidden = keep(&self.hidden);
        self.shown = keep(&self.shown);
        self.sort_ids();
        self
    }

    /// The limits with their labels trimmed and kept once each.
    pub fn cleaned(mut self) -> Self {
        self.hidden = catalog::clean_labels(&self.hidden).unwrap_or_default();
        self.shown = catalog::clean_labels(&self.shown).unwrap_or_default();
        self.sort_ids();
        self
    }

    fn sort_ids(&mut self) {
        for ids in [self.libraries.as_mut(), self.live_groups.as_mut()].into_iter().flatten() {
            ids.sort();
            ids.dedup();
        }
    }

    /// The age it holds the profile to in `now`, if any.
    pub fn age_in(&self, now: Month) -> Option<u8> {
        self.age.as_ref().and_then(|a| a.age_in(now))
    }

    /// Its rule of ages and labels in `now`, for the catalog.
    pub fn rule(&self, now: Month) -> Rule {
        Rule {
            age: self.age_in(now),
            unrated: self.unrated,
            hidden: self.hidden.clone(),
            shown: self.shown.clone(),
            only: self.show == ShowMode::Instead,
        }
    }

    /// Whether these limits stay within `ceiling`'s, the account's main
    /// profile's, in `now`: what the main profile may set for its other
    /// profiles. A label shown past an age limit is allowed, since the main
    /// profile's own limits still apply over it.
    pub fn within(&self, ceiling: &Self, now: Month) -> Result<(), Invalid> {
        if let Some(top) = &ceiling.libraries {
            match &self.libraries {
                None => return Err(invalid("libraries", "limits.invalid.pastMainLibraries")),
                Some(own) if own.iter().any(|l| !top.contains(l)) => {
                    return Err(invalid("libraries", "limits.invalid.pastMainLibraries"));
                }
                Some(_) => {}
            }
        }
        if let Some(top) = &ceiling.live_groups {
            match &self.live_groups {
                Some(own) if own.iter().all(|g| top.contains(g)) => {}
                _ => return Err(invalid("live_groups", "limits.invalid.pastMainGroups")),
            }
        }
        if let Some(top) = ceiling.age_in(now) {
            match self.age_in(now) {
                Some(own) if own <= top => {}
                _ => return Err(invalid("age", "limits.invalid.pastMainAge")),
            }
            if self.unrated && !ceiling.unrated {
                return Err(invalid("unrated", "limits.invalid.pastMainUnrated"));
            }
        }
        let wider = [
            ("streams", self.streams > ceiling.streams),
            ("away", self.away && !ceiling.away),
            ("conversion", self.conversion && !ceiling.conversion),
            ("away_quality", self.away_quality.rank() > ceiling.away_quality.rank()),
            ("subtitles", self.subtitles && !ceiling.subtitles),
            ("live_tv", self.live_tv.watch && !ceiling.live_tv.watch),
            ("live_tv", self.live_tv.record && !ceiling.live_tv.record),
        ];
        if let Some((field, _)) = wider.into_iter().find(|(_, wider)| *wider) {
            return Err(invalid(field, "limits.invalid.pastMain"));
        }
        Ok(())
    }
}

/// How a profile may play, its own limits within its main profile's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Playing {
    /// Streams at once.
    pub streams: u32,
    /// Whether playback may be converted.
    pub conversion: bool,
    /// Whether copies' files may be downloaded.
    pub downloads: bool,
    /// How many days its downloads play without their device reaching
    /// the server; `None` for as long as they're kept.
    pub offline_days: Option<u32>,
}

impl Default for Playing {
    fn default() -> Self {
        Self { streams: STREAMS, conversion: true, downloads: true, offline_days: None }
    }
}

impl Playing {
    /// Its streams at once, as sessions count them.
    pub fn streams_at_once(&self) -> usize {
        usize::try_from(self.streams).unwrap_or(usize::MAX)
    }
}

/// Whether an offline limit of `own` days plays longer than `top`'s
/// (`None`: as long as they're kept).
fn offline_past(own: Option<u32>, top: Option<u32>) -> bool {
    match (own, top) {
        (_, None) => false,
        (None, Some(_)) => true,
        (Some(own), Some(top)) => own > top,
    }
}

/// The tighter of two offline limits (`None`: as long as they're kept).
fn offline_within(own: Option<u32>, top: Option<u32>) -> Option<u32> {
    match (own, top) {
        (Some(own), Some(top)) => Some(own.min(top)),
        (own, top) => own.or(top),
    }
}

/// Everything a profile may do past seeing works, its own limits within
/// its main profile's: what a switch to it compares, with what it sees
/// (accounts.md#switching-profile).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Doing {
    pub streams: u32,
    pub conversion: bool,
    pub downloads: bool,
    pub send_downloads: bool,
    pub manage_downloads: bool,
    /// Days its downloads play offline; `None` for as long as they're kept.
    pub offline_days: Option<u32>,
    pub away: bool,
    away_quality: u8,
    pub subtitles: bool,
    pub live_tv: LiveTv,
}

impl Doing {
    /// An administrator's: everything.
    pub fn everything() -> Self {
        Self {
            streams: u32::MAX,
            conversion: true,
            downloads: true,
            send_downloads: true,
            manage_downloads: true,
            offline_days: None,
            away: true,
            away_quality: AwayQuality::Original.rank(),
            subtitles: true,
            live_tv: LiveTv { watch: true, record: true },
        }
    }

    /// `own` within `ceiling`.
    pub fn of(own: &Limits, ceiling: Option<&Limits>) -> Self {
        let both = |f: fn(&Limits) -> bool| f(own) && ceiling.is_none_or(f);
        Self {
            streams: ceiling.map_or(own.streams, |c| own.streams.min(c.streams)),
            conversion: both(|l| l.conversion),
            // The main profile's `downloads` is the account's: all of its
            // profiles' within it.
            downloads: both(|l| l.downloads),
            send_downloads: own.send_downloads && both(|l| l.downloads),
            manage_downloads: own.manage_downloads
                && both(|l| l.downloads)
                && !own.limits_seeing()
                && ceiling.is_none_or(|c| !c.limits_seeing()),
            offline_days: offline_within(own.offline_days, ceiling.and_then(|c| c.offline_days)),
            away: both(|l| l.away),
            away_quality: ceiling
                .map_or(own.away_quality.rank(), |c| own.away_quality.rank().min(c.away_quality.rank())),
            subtitles: both(|l| l.subtitles),
            live_tv: LiveTv { watch: both(|l| l.live_tv.watch), record: both(|l| l.live_tv.record) },
        }
    }

    /// As the account's main profile has it: downloading to any device,
    /// sending and managing are all its while the account downloads,
    /// managing unless a limit on what it sees holds it back.
    pub fn as_main(self, own: &Limits) -> Self {
        let main = own.clone().with_main_downloads();
        Self {
            downloads: main.downloads,
            send_downloads: main.send_downloads,
            manage_downloads: main.manage_downloads,
            ..self
        }
    }

    /// Whether this may do anything `than` may not.
    pub fn more_than(&self, than: &Self) -> bool {
        let gained = |own: bool, other: bool| own && !other;
        self.streams > than.streams
            || gained(self.conversion, than.conversion)
            || gained(self.downloads, than.downloads)
            || gained(self.send_downloads, than.send_downloads)
            || gained(self.manage_downloads, than.manage_downloads)
            || offline_past(self.offline_days, than.offline_days)
            || gained(self.away, than.away)
            || self.away_quality > than.away_quality
            || gained(self.subtitles, than.subtitles)
            || gained(self.live_tv.watch, than.live_tv.watch)
            || gained(self.live_tv.record, than.live_tv.record)
    }
}

/// What applies to a profile: its own limits, within `ceiling` (its main
/// profile's) where there's one; everything for an administrator.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Effective {
    pub access: Access,
    pub playing: Playing,
    pub live: LiveAccess,
    pub downloading: Downloading,
}

/// Where a profile downloads, and whether it sends downloads and manages
/// the account's (accounts.md#limits); whether it downloads at all is
/// [`Playing::downloads`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Downloading {
    /// The devices it downloads to; `None` for any of the account's.
    pub devices: Option<Vec<Uuid>>,
    /// It sends downloads to the account's other devices.
    pub send: bool,
    /// It manages the account's downloads and devices.
    pub manage: bool,
}

impl Default for Downloading {
    fn default() -> Self {
        Self { devices: None, send: true, manage: true }
    }
}

impl Downloading {
    /// Whether it downloads to `device`, given it downloads at all.
    pub fn to(&self, device: Uuid) -> bool {
        self.devices.as_ref().is_none_or(|devices| devices.contains(&device))
    }
}

/// What a profile sees of Live TV, its own limits within its main
/// profile's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveAccess {
    /// Whether it watches Live TV at all.
    pub watch: bool,
    /// The groups it sees; `None` for every group.
    pub groups: Option<Vec<Uuid>>,
    /// Whether it records: makes rules and sees its recordings
    /// (accounts.md#live-tv). Never without `watch`.
    pub record: bool,
}

impl Default for LiveAccess {
    fn default() -> Self {
        Self { watch: true, groups: None, record: true }
    }
}

impl LiveAccess {
    /// Whether it sees the group `group`.
    pub fn sees(&self, group: Uuid) -> bool {
        self.watch && self.groups.as_ref().is_none_or(|g| g.contains(&group))
    }
}

/// `own` within `top`: `None` is every one.
fn within_ids(own: Option<&Vec<Uuid>>, top: Option<&Vec<Uuid>>) -> Option<Vec<Uuid>> {
    match (own, top) {
        (None, None) => None,
        (Some(own), None) => Some(own.clone()),
        (None, Some(top)) => Some(top.clone()),
        (Some(own), Some(top)) => Some(own.iter().filter(|l| top.contains(l)).copied().collect()),
    }
}

impl Effective {
    /// No limits: an administrator's.
    pub fn none() -> Self {
        Self {
            access: Access::everything(),
            playing: Playing::default(),
            live: LiveAccess::default(),
            downloading: Downloading::default(),
        }
    }

    /// Nothing at all: what applies when a profile's limits can't be read,
    /// so it's shown nothing rather than everything.
    pub fn closed() -> Self {
        Self {
            access: Access::nothing(),
            playing: Playing { streams: 0, conversion: false, downloads: false, offline_days: None },
            live: LiveAccess { watch: false, groups: Some(Vec::new()), record: false },
            downloading: Downloading { devices: Some(Vec::new()), send: false, manage: false },
        }
    }

    /// `own` within `ceiling`, in `now`.
    pub fn of(own: &Limits, ceiling: Option<&Limits>, now: Month) -> Self {
        let libraries = within_ids(own.libraries.as_ref(), ceiling.and_then(|c| c.libraries.as_ref()));
        let watch = own.live_tv.watch && ceiling.is_none_or(|c| c.live_tv.watch);
        let live = LiveAccess {
            watch,
            groups: within_ids(own.live_groups.as_ref(), ceiling.and_then(|c| c.live_groups.as_ref())),
            record: watch && own.live_tv.record && ceiling.is_none_or(|c| c.live_tv.record),
        };
        let mut rules = vec![own.rule(now)];
        rules.extend(ceiling.map(|c| c.rule(now)));
        let playing = Playing {
            streams: ceiling.map_or(own.streams, |c| own.streams.min(c.streams)),
            conversion: own.conversion && ceiling.is_none_or(|c| c.conversion),
            // The main profile's is the account's: every profile's within it.
            downloads: own.downloads && ceiling.is_none_or(|c| c.downloads),
            offline_days: offline_within(own.offline_days, ceiling.and_then(|c| c.offline_days)),
        };
        let limited = own.limits_seeing() || ceiling.is_some_and(Limits::limits_seeing);
        let downloading = Downloading {
            devices: own.download_devices.clone(),
            send: own.send_downloads && playing.downloads,
            manage: own.manage_downloads && playing.downloads && !limited,
        };
        Self { access: Access::new(libraries, rules), playing, live, downloading }
    }

    /// As the account's main profile, `own` its limits, has it: it
    /// downloads to any device, sends, and manages while the account
    /// downloads at all, managing unless a limit on what it sees holds it
    /// back ([`Limits::with_main_downloads`]).
    pub fn as_main(mut self, own: &Limits) -> Self {
        let main = own.clone().with_main_downloads();
        self.playing.downloads = main.downloads;
        self.downloading = Downloading { devices: None, send: main.send_downloads, manage: main.manage_downloads };
        self
    }
}

#[cfg(test)]
mod tests;
