//! Where the household meets profiles' limits
//! ([accounts.md](../../../specs/accounts.md#limits)). The limits are the
//! catalog's to keep and apply; the accounts give a new profile its
//! starting limits, and ask whether switching to a profile widens what's
//! seen, through [`ProfileLimitsSink`]. Until the limits' part gives one
//! ([`crate::Accounts::with_limits`]), [`NoLimits`] stands in.

use std::future::Future;
use std::pin::Pin;

use db::DbError;
use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::Refused;

/// The most labels in each of an invitation's lists: as many as a
/// profile's limits keep, so what's accepted is always within them.
pub const LABELS_AT_MOST: usize = ::limits::LABELS_AT_MOST;
/// The most characters in a label, as a profile's limits keep it.
pub const LABEL_AT_MOST: usize = ::limits::LABEL_AT_MOST;
/// The oldest age a limit can be: past it, there's no limit.
pub const AGE_AT_MOST: u8 = 21;

/// What [`ProfileLimitsSink`]'s calls give back.
pub type LimitsFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, DbError>> + Send + 'a>>;

/// The limits' part, as the accounts reach it.
pub trait ProfileLimitsSink: Send + Sync + 'static {
    /// Gives `profile`, the main profile of an account an invitation just
    /// made, the limits the invitation carried, in the transaction that
    /// makes it (`conn`). Called only for a member's invitation.
    fn apply_invitation<'a>(
        &'a self,
        conn: &'a mut SqliteConnection,
        profile: Uuid,
        limits: &'a InvitationLimits,
    ) -> LimitsFuture<'a, ()>;

    /// Gives `to`, a profile just added to an account, the limits of
    /// `from`, the account's main profile, in the transaction that adds it
    /// (accounts.md#limits: a new profile starts at its main profile's).
    fn copy<'a>(&'a self, conn: &'a mut SqliteConnection, from: Uuid, to: Uuid) -> LimitsFuture<'a, ()>;

    /// Whether `to` sees or does more than `from` (other libraries, a
    /// higher age limit, fewer hidden labels, Live TV or downloads where
    /// `from` has none; accounts.md#switching-profile), so switching from
    /// `from` asks for `to`'s PIN. Roles are the accounts' own to compare.
    /// `true` when it can't be told. It reads on its own: no connection is
    /// held while it does.
    fn sees_more<'a>(&'a self, from: Uuid, to: Uuid) -> LimitsFuture<'a, bool>;

    /// `profile`'s PIN was removed, in the transaction that removes it
    /// (`conn`): its offline limit goes unless an age limit still holds it
    /// (accounts.md#limits).
    fn pin_removed<'a>(&'a self, conn: &'a mut SqliteConnection, profile: Uuid) -> LimitsFuture<'a, ()>;
}

/// No limits' part: new profiles start with none, and every switch to a
/// profile with a PIN asks for it.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoLimits;

impl ProfileLimitsSink for NoLimits {
    fn apply_invitation<'a>(
        &'a self,
        _: &'a mut SqliteConnection,
        _: Uuid,
        _: &'a InvitationLimits,
    ) -> LimitsFuture<'a, ()> {
        Box::pin(std::future::ready(Ok(())))
    }

    fn copy<'a>(&'a self, _: &'a mut SqliteConnection, _: Uuid, _: Uuid) -> LimitsFuture<'a, ()> {
        Box::pin(std::future::ready(Ok(())))
    }

    fn sees_more<'a>(&'a self, _: Uuid, _: Uuid) -> LimitsFuture<'a, bool> {
        Box::pin(std::future::ready(Ok(true)))
    }

    fn pin_removed<'a>(&'a self, _: &'a mut SqliteConnection, _: Uuid) -> LimitsFuture<'a, ()> {
        Box::pin(std::future::ready(Ok(())))
    }
}

/// The limits an invitation gives the account it makes
/// (accounts.md#invitations), kept with it as JSON until it's accepted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InvitationLimits {
    /// The libraries it sees; none for every library, and new ones as
    /// they're added.
    #[serde(default)]
    pub libraries: Option<Vec<Uuid>>,
    /// None for no age limit.
    #[serde(default)]
    pub age_limit: Option<AgeLimit>,
    /// Works with these labels are hidden, whatever else applies.
    #[serde(default)]
    pub labels_hidden: Vec<String>,
    /// Works with these labels are shown: past the age limit as well as
    /// the rest, or, with no age limit, instead of the rest.
    #[serde(default)]
    pub labels_shown: Vec<String>,
    #[serde(default)]
    pub show_mode: ShowMode,
}

/// An age limit, picked as a rating, an age, or a birthday.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum AgeLimit {
    /// A rating in a country's system ("12A" in GB): its ISO 3166-1
    /// alpha-2 country, and the rating as that system writes it.
    Rating { country: String, rating: String },
    /// A plain age, 0 to 21.
    Age { age: u8 },
    /// The month (1 to 12) and year of birth, never the day: the limit
    /// grows with them, going up on the first of that month, until 21.
    Birthday { month: u8, year: u16 },
}

/// What shown labels do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShowMode {
    /// Works with the labels shown as well as the rest (past the age
    /// limit).
    #[default]
    AsWell,
    /// Only works with the labels shown.
    Instead,
}

impl InvitationLimits {
    /// The limits, tidied (labels trimmed, each once), if they can be kept
    /// as of `now` (a birthday can't be in the future); otherwise the field
    /// that can't, and why.
    pub fn checked(mut self, now: ::limits::Month) -> Result<Self, (&'static str, Refused)> {
        if let Some(libraries) = &mut self.libraries {
            libraries.sort_unstable();
            libraries.dedup();
        }
        match &mut self.age_limit {
            Some(AgeLimit::Age { age }) if *age > AGE_AT_MOST => return Err(("age_limit", Refused::Age)),
            Some(AgeLimit::Rating { country, rating }) => {
                let c = country.trim().to_ascii_uppercase();
                let r = rating.trim().to_owned();
                let country_ok = c.len() == 2 && c.bytes().all(|b| b.is_ascii_uppercase());
                let rating_ok = !r.is_empty() && r.chars().count() <= 16 && !r.chars().any(char::is_control);
                if !country_ok || !rating_ok {
                    return Err(("age_limit", Refused::Rating));
                }
                (*country, *rating) = (c, r);
            }
            Some(AgeLimit::Birthday { month, year }) => {
                let born = ::limits::Month { year: i64::from(*year), month: *month };
                if !(1..=12).contains(month) || *year < ::limits::BORN_SINCE || born > now {
                    return Err(("age_limit", Refused::Birthday));
                }
            }
            _ => {}
        }
        self.labels_hidden = labels(self.labels_hidden).map_err(|why| ("labels_hidden", why))?;
        self.labels_shown = labels(self.labels_shown).map_err(|why| ("labels_shown", why))?;
        Ok(self)
    }
}

/// A list of labels as a profile's limits check and keep them: trimmed,
/// each once without regard to case, at most [`LABELS_AT_MOST`].
fn labels(list: Vec<String>) -> Result<Vec<String>, Refused> {
    let mut out: Vec<String> = Vec::with_capacity(list.len());
    for label in list {
        let label = label.trim();
        let chars = label.chars().count();
        if chars == 0 || chars > LABEL_AT_MOST || label.chars().any(char::is_control) {
            return Err(Refused::Label);
        }
        if !out.iter().any(|seen| seen.eq_ignore_ascii_case(label)) {
            out.push(label.to_owned());
        }
    }
    if out.len() > LABELS_AT_MOST {
        return Err(Refused::TooManyLabels);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: ::limits::Month = ::limits::Month { year: 2026, month: 11 };

    #[test]
    fn a_birthday_is_a_month_and_year_not_in_the_future() {
        let born = |month, year| InvitationLimits {
            age_limit: Some(AgeLimit::Birthday { month, year }),
            ..Default::default()
        };
        assert!(born(3, 2016).checked(NOW).is_ok());
        assert!(born(11, 2026).checked(NOW).is_ok(), "born this month");
        for (month, year) in [(0, 2016), (13, 2016), (3, 1899), (12, 2026), (1, 2027)] {
            assert_eq!(born(month, year).checked(NOW), Err(("age_limit", Refused::Birthday)), "{month} {year}");
        }
        let json = serde_json::to_value(born(3, 2016)).unwrap();
        assert_eq!(json["age_limit"], serde_json::json!({ "kind": "birthday", "month": 3, "year": 2016 }));
    }

    #[test]
    fn limits_are_tidied_and_bounded() {
        let limits = InvitationLimits {
            libraries: Some(vec![Uuid::from_u128(2), Uuid::from_u128(1), Uuid::from_u128(2)]),
            age_limit: Some(AgeLimit::Rating { country: " gb".into(), rating: " 12A ".into() }),
            labels_hidden: vec![" Scary ".into(), "scary".into()],
            labels_shown: vec![],
            show_mode: ShowMode::AsWell,
        }
        .checked(NOW)
        .unwrap();
        assert_eq!(limits.libraries.as_deref(), Some(&[Uuid::from_u128(1), Uuid::from_u128(2)][..]));
        assert_eq!(limits.age_limit, Some(AgeLimit::Rating { country: "GB".into(), rating: "12A".into() }));
        assert_eq!(limits.labels_hidden, ["Scary"]);

        let old = InvitationLimits { age_limit: Some(AgeLimit::Age { age: 22 }), ..Default::default() };
        assert_eq!(old.checked(NOW), Err(("age_limit", Refused::Age)));
        let nowhere = AgeLimit::Rating { country: "Britain".into(), rating: "12".into() };
        assert_eq!(
            InvitationLimits { age_limit: Some(nowhere), ..Default::default() }.checked(NOW),
            Err(("age_limit", Refused::Rating))
        );
        let blank = InvitationLimits { labels_shown: vec!["  ".into()], ..Default::default() };
        assert_eq!(blank.checked(NOW), Err(("labels_shown", Refused::Label)));
        let long = InvitationLimits { labels_hidden: vec!["x".repeat(LABEL_AT_MOST + 1)], ..Default::default() };
        assert_eq!(long.checked(NOW), Err(("labels_hidden", Refused::Label)));
        let many: Vec<String> = (0..=LABELS_AT_MOST).map(|n| format!("label {n}")).collect();
        let many = InvitationLimits { labels_shown: many, ..Default::default() };
        assert_eq!(many.checked(NOW), Err(("labels_shown", Refused::TooManyLabels)));
        // Counted once each, as a profile's limits count them.
        let twice: Vec<String> = (0..40).flat_map(|n| [format!("label {n}"), format!("LABEL {n}")]).collect();
        let twice = InvitationLimits { labels_shown: twice, ..Default::default() }.checked(NOW).unwrap();
        assert_eq!(twice.labels_shown.len(), 40);
    }

    #[test]
    fn limits_are_kept_as_the_specs_name_them() {
        let limits = InvitationLimits {
            libraries: None,
            age_limit: Some(AgeLimit::Age { age: 12 }),
            labels_hidden: vec!["Scary".into()],
            labels_shown: vec!["School".into()],
            show_mode: ShowMode::Instead,
        };
        let json = serde_json::to_value(&limits).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "libraries": null,
                "age_limit": { "kind": "age", "age": 12 },
                "labels_hidden": ["Scary"],
                "labels_shown": ["School"],
                "show_mode": "instead",
            })
        );
        assert_eq!(serde_json::from_value::<InvitationLimits>(json).unwrap(), limits);
        assert_eq!(serde_json::from_str::<InvitationLimits>("{}").unwrap(), InvitationLimits::default());
    }
}
