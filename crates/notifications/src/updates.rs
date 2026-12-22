//! The opt-in release check. Only a version is taken from the feed.
//! The server neither downloads software nor follows a release link.
use context::Context;
use db::{Db, DbError};
use integrations::{Budget, Call, Limits, OutsideClient, Reach, Redactor};
use semver::Version;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// A check that got no answer is made again after this.
const RETRY_AFTER: i64 = 60 * 60 * 1000;

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Updates {
    pub enabled: bool,
}

pub async fn settings(db: &Db) -> Result<Updates, DbError> {
    let row =
        sqlx::query!(r#"SELECT enabled AS "enabled!: bool" FROM notification_updates"#).fetch_one(db.read()).await?;
    Ok(Updates { enabled: row.enabled })
}

pub async fn save(db: &Db, settings: Updates) -> Result<(), DbError> {
    let mut tx = db.write().await?;
    sqlx::query!("UPDATE notification_updates SET enabled=?1", settings.enabled).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

fn newer(body: &[u8], current: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct Release {
        tag_name: String,
    }
    let release: Release = serde_json::from_slice(body).ok()?;
    let version = Version::parse(release.tag_name.strip_prefix('v').unwrap_or(&release.tag_name)).ok()?;
    (version.pre.is_empty() && version > Version::parse(current).ok()?).then(|| version.to_string())
}

pub async fn check(db: &Db, context: &Context) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let now = context.now_ms();
    let before = now - crate::inbox::DAY;
    let mut tx = db.write().await?;
    let due = sqlx::query!(
        "UPDATE notification_updates SET checked=?1 WHERE enabled AND (checked IS NULL OR checked<=?2)",
        now,
        before
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    if due.rows_affected() == 0 {
        return Ok(());
    }
    let asked = ask(db, context).await;
    if asked.is_err() {
        // Not a day's check: the network may just not be up yet.
        let again = before + RETRY_AFTER;
        let mut tx = db.write().await?;
        sqlx::query!("UPDATE notification_updates SET checked=?1 WHERE enabled", again).execute(&mut *tx).await?;
        tx.commit().await?;
    }
    asked
}

async fn ask(db: &Db, context: &Context) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let budget = Budget::new(context.clone(), Limits::default());
    let client = OutsideClient::new(context.clone(), Reach::Public, budget, Redactor::default())?;
    let call = Call::get("https://api.github.com/repos/sibartlett/bosh/releases/latest".parse()?).at_most(512 * 1024);
    let answer = client.send(call).await?;
    if answer.status.is_success()
        && let Some(version) = newer(&answer.body, env!("CARGO_PKG_VERSION"))
    {
        let mut tx = db.write().await?;
        let new =
            sqlx::query!("UPDATE notification_updates SET announced=?1 WHERE enabled AND announced IS NOT ?1", version)
                .execute(&mut *tx)
                .await?;
        if new.rows_affected() > 0 {
            sqlx::query!("INSERT INTO notification_events(profile,kind,detail) SELECT id,'update_available',?1 FROM notification_admins",version).execute(&mut *tx).await?;
        }
        tx.commit().await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_newer_stable_version_is_announced() {
        let answer = br#"{"tag_name":"v1.10.0"}"#;
        assert_eq!(newer(answer, "1.9.0").as_deref(), Some("1.10.0"));
        assert_eq!(newer(answer, "1.10.0"), None);
        assert_eq!(newer(br#"{"tag_name":"2.0.0-beta.1"}"#, "1.0.0"), None);
    }
}
