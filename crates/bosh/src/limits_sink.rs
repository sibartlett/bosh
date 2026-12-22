//! Where the accounts meet profiles' limits (accounts.md#limits): the
//! accounts part's [`ProfileLimitsSink`], answered by the `limits` part.
//! Neither part knows the other's types; this is the one place that does.

use accounts::{InvitationLimits, LimitsFuture, ProfileLimitsSink};
use db::DbError;
use limits::{AgeLimit, Limits, LimitsError, Seer, ShowMode};
use sqlx::SqliteConnection;
use uuid::Uuid;

/// The limits' part, for the accounts.
pub struct LimitsSink(pub Seer);

impl ProfileLimitsSink for LimitsSink {
    fn apply_invitation<'a>(
        &'a self,
        conn: &'a mut SqliteConnection,
        profile: Uuid,
        limits: &'a InvitationLimits,
    ) -> LimitsFuture<'a, ()> {
        Box::pin(async move {
            self.0.limits().give_invitation_in(conn, profile, from_invitation(limits)).await.map_err(db_error)
        })
    }

    fn copy<'a>(&'a self, conn: &'a mut SqliteConnection, from: Uuid, to: Uuid) -> LimitsFuture<'a, ()> {
        Box::pin(async move { self.0.start_profile_in(conn, from, to).await.map_err(db_error) })
    }

    fn sees_more<'a>(&'a self, from: Uuid, to: Uuid) -> LimitsFuture<'a, bool> {
        Box::pin(async move { Ok(self.0.sees_more(from, to).await) })
    }

    fn pin_removed<'a>(&'a self, conn: &'a mut SqliteConnection, profile: Uuid) -> LimitsFuture<'a, ()> {
        Box::pin(async move { self.0.limits().pin_removed_in(conn, profile).await.map_err(db_error) })
    }
}

/// An invitation's limits as a profile's: the rest as a new profile's
/// are (one person's streams, conversion, no downloads).
fn from_invitation(invitation: &InvitationLimits) -> Limits {
    let age = invitation.age_limit.as_ref().map(|age| match age {
        accounts::AgeLimit::Rating { country, rating } => {
            AgeLimit::Rating { country: country.clone(), rating: rating.clone() }
        }
        accounts::AgeLimit::Age { age } => AgeLimit::Age { age: *age },
        accounts::AgeLimit::Birthday { month, year } => AgeLimit::Birthday { month: *month, year: *year },
    });
    Limits {
        libraries: invitation.libraries.clone(),
        age,
        hidden: invitation.labels_hidden.clone(),
        shown: invitation.labels_shown.clone(),
        show: match invitation.show_mode {
            accounts::ShowMode::AsWell => ShowMode::AsWell,
            accounts::ShowMode::Instead => ShowMode::Instead,
        },
        ..Limits::default()
    }
}

fn db_error(err: LimitsError) -> DbError {
    match err {
        LimitsError::Db(err) => DbError::Sql(err),
        LimitsError::Open(err) => err,
        other => DbError::Sql(sqlx::Error::Protocol(other.to_string())),
    }
}

/// What each profile sees, for the ranking of background work's Next up
/// (scanning.md#the-order) and its shows' kept watch states
/// (catalog.md#a-shows-watch-state): its limits within its main profile's,
/// as its own requests see.
pub struct RankAccess(pub Seer);

impl catalog::ProfileAccess for RankAccess {
    fn access<'a>(&'a self, profile: Uuid) -> jobs::BoxFuture<'a, Result<catalog::Access, String>> {
        Box::pin(async move { self.0.effective(profile, false).await.map(|e| e.access).map_err(|err| err.to_string()) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_invitations_limits_become_a_profiles() {
        let library = Uuid::from_u128(1);
        let invitation = InvitationLimits {
            libraries: Some(vec![library]),
            age_limit: Some(accounts::AgeLimit::Rating { country: "GB".into(), rating: "12A".into() }),
            labels_hidden: vec!["Scary".into()],
            labels_shown: vec!["School".into()],
            show_mode: accounts::ShowMode::Instead,
        };
        let limits = from_invitation(&invitation);
        assert_eq!(limits.libraries, Some(vec![library]));
        assert_eq!(limits.age, Some(AgeLimit::Rating { country: "GB".into(), rating: "12A".into() }));
        assert_eq!(
            (limits.hidden, limits.shown, limits.show),
            (vec!["Scary".into()], vec!["School".into()], ShowMode::Instead)
        );
        assert_eq!(limits.streams, Limits::default().streams);
        assert_eq!(from_invitation(&InvitationLimits::default()), Limits::default());
        let born = InvitationLimits {
            age_limit: Some(accounts::AgeLimit::Birthday { month: 3, year: 2016 }),
            ..InvitationLimits::default()
        };
        assert_eq!(from_invitation(&born).age, Some(AgeLimit::Birthday { month: 3, year: 2016 }));
    }

    /// The accounts and the limits together, as the server runs them.
    #[tokio::test]
    async fn the_household_gives_and_compares_limits() {
        use std::sync::Arc;

        use accounts::invitations::NewInvitation;
        use accounts::{Accounts, Device, Role};
        use context::{Context, ManualClock, SeededRandom};
        use limits::ProfileLimits;

        let dir = tempfile::tempdir().unwrap();
        let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
        db.migrate().await.unwrap();
        let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(5)));
        let accounts = Accounts::new(context.clone(), db.clone());
        let seer = Seer::new(ProfileLimits::new(context, db.clone()), Arc::new(accounts.clone()));
        let accounts = accounts.with_limits(Arc::new(LimitsSink(seer.clone())));
        let device = Device { user_agent: "Firefox".into(), address: None, path_home: None, address_outside: false };
        let password = "correct horse battery";

        let code = accounts.setup_code().await.unwrap().unwrap();
        let sam = accounts.setup(&code, "Sam", password, None, &device).await.unwrap();
        let sam = accounts.session(sam.token.expose()).await.unwrap().unwrap();

        // An invitation's limits become the new main profile's.
        let invited = InvitationLimits {
            age_limit: Some(accounts::AgeLimit::Age { age: 12 }),
            labels_hidden: vec!["Scary".into()],
            ..InvitationLimits::default()
        };
        let new = NewInvitation { note: String::new(), role: Role::Member, home: false, limits: invited, days: 7 };
        let (_, code) = accounts.make_invitation(&sam, new).await.unwrap();
        let priya = accounts
            .accept_invitation(
                code.expose(),
                "priya",
                password,
                accounts::invitations::JoinProfile::default(),
                &device,
                None,
            )
            .await
            .unwrap();
        let priya = accounts.session(priya.token.expose()).await.unwrap().unwrap();
        let own = seer.limits().of(priya.profile).await.unwrap();
        assert_eq!((own.age.clone(), own.hidden.clone()), (Some(AgeLimit::Age { age: 12 }), vec!["Scary".to_owned()]));

        // A new profile starts at its main profile's; an administrator's
        // at none.
        let kid = accounts.add_profile(&priya, priya.account, "Kid").await.unwrap();
        assert_eq!(seer.limits().of(kid.id).await.unwrap(), own);
        let guest = accounts.add_profile(&sam, sam.account, "Guest").await.unwrap();
        assert_eq!(seer.limits().get(guest.id).await.unwrap(), None);

        // Narrowed, the kid sees less than its main profile; the main
        // profile, more than the kid.
        seer.limits().set(kid.id, Limits { age: Some(AgeLimit::Age { age: 8 }), ..own.clone() }).await.unwrap();
        assert!(!seer.sees_more(priya.profile, kid.id).await);
        assert!(seer.sees_more(kid.id, priya.profile).await);
        assert!(seer.sees_more(kid.id, sam.profile).await, "an administrator's profile sees everything");

        // So switching from the kid to another of the account's profiles
        // that sees more asks for its PIN; back the other way, it doesn't.
        let teen = accounts.add_profile(&priya, priya.account, "Teen").await.unwrap();
        accounts.set_pin(&priya, teen.id, "5678").await.unwrap();
        accounts.set_pin(&priya, kid.id, "1234").await.unwrap();
        let as_kid = accounts::SessionViewer { profile: kid.id, main: false, ..priya };
        let refused = accounts.switch_profile(&as_kid, teen.id, None).await;
        assert!(matches!(refused, Err(accounts::AccountsError::PinNeeded)), "{refused:?}");
        let as_teen = accounts::SessionViewer { profile: teen.id, main: false, ..priya };
        accounts.switch_profile(&as_teen, kid.id, None).await.unwrap();

        // Doing more counts as seeing more: Live TV where the kid has none.
        let no_tv = Limits { live_tv: limits::LiveTv { watch: false, record: false }, ..own.clone() };
        seer.limits().set(kid.id, Limits { age: Some(AgeLimit::Age { age: 12 }), ..no_tv }).await.unwrap();
        assert!(seer.sees_more(kid.id, teen.id).await, "the teen watches Live TV");
        assert!(!seer.sees_more(teen.id, kid.id).await);

        // A deleted profile's limits go with it.
        accounts.delete_profile(&priya, kid.id).await.unwrap();
        assert_eq!(seer.limits().get(kid.id).await.unwrap(), None);
    }
}
