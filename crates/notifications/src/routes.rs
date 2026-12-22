//! Resolve the current owner and destination on each attempt. Only
//! connection identifiers and status leave the delivery layer.
use crate::notifier::Target;
use db::{Db, DbError};
use integrations::{Connections, Secret};
use seal::Sealed;
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

#[derive(Serialize, ToSchema)]
pub struct ServiceView {
    pub service: String,
    pub audience: Option<String>,
    pub revision: Option<String>,
    pub origin: Option<String>,
    pub connected: bool,
    pub paused: bool,
    pub failed: bool,
    pub configured: bool,
    pub address: Option<String>,
}

pub async fn services(db: &Db, profile: Uuid, admin: bool) -> Result<Vec<ServiceView>, DbError> {
    let mut conn = db.read().acquire().await?;
    list(&mut conn, profile, admin).await
}

async fn list(conn: &mut sqlx::SqliteConnection, profile: Uuid, admin: bool) -> Result<Vec<ServiceView>, DbError> {
    let owner = (!admin).then_some(profile);
    let rows=sqlx::query!(r#"SELECT s.service AS "service!: String",s.audience AS "audience!: String",s.origin AS "origin?: String",s.revision AS "revision?: String",
 s.id IS NOT NULL AS "configured!: bool",t.id IS NOT NULL AS "saved!: bool",coalesce(t.failed,0) AS "failed!: bool",
 p.main AS "main!: bool",p.role,e.verified AS "verified?"
 FROM notification_services s JOIN profiles p ON p.id=?1 LEFT JOIN account_email e ON e.account_id=p.account_id
 LEFT JOIN notification_targets t ON s.service=t.service AND t.profile IS ?2"#,profile,owner).fetch_all(conn).await?;
    Ok(rows
        .into_iter()
        .filter_map(|r| {
            if admin && !matches!(r.role, 1 | 2) {
                return None;
            }
            let email = r.service == "email";
            let allowed = r.configured
                && (r.audience == "everyone" || r.audience == "admins" && matches!(r.role, 1 | 2))
                && (!email || r.main);
            if !admin && !allowed && !r.saved {
                return None;
            }
            let paused = if admin { r.audience == "off" } else { !allowed };
            Some(ServiceView {
                service: r.service,
                audience: admin.then_some(r.audience),
                configured: r.configured,
                connected: if email { !admin && r.verified.is_some() } else { r.saved },
                paused,
                failed: r.failed,
                origin: if admin || allowed { r.origin } else { None },
                revision: r.revision,
                address: if email && !admin { r.verified } else { None },
            })
        })
        .collect())
}

pub async fn audience(db: &Db, value: &str) -> Result<(), DbError> {
    let mut tx = db.write().await?;
    sqlx::query!("UPDATE notification_mail SET audience=?1", value).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

/// Emails go through the mail server the environment sets, `configured`,
/// or the one saved when it sets none: said at each start.
pub async fn mail_server(db: &Db, configured: Option<Uuid>) -> Result<(), DbError> {
    let now = sqlx::query_scalar!(r#"SELECT configured AS "configured: Uuid" FROM notification_mail"#)
        .fetch_one(db.read())
        .await?;
    if now == configured {
        return Ok(());
    }
    let mut tx = db.write().await?;
    sqlx::query!("UPDATE notification_mail SET configured=?1", configured).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}
fn binding(owner: Option<Uuid>, origin: Option<&str>) -> String {
    format!("{}:{}", owner.map_or_else(|| "shared".into(), |p| p.to_string()), origin.unwrap_or_default())
}
pub async fn save(
    db: &Db,
    connections: &Connections,
    profile: Uuid,
    shared: bool,
    service: &str,
    revision: Option<&str>,
    target: Option<&Target>,
) -> Result<bool, DbError> {
    let mut tx = db.write().await?;
    let owner = (!shared).then_some(profile);
    if !list(&mut tx, profile, shared)
        .await?
        .iter()
        .any(|v| v.service == service && v.revision.as_deref() == revision && (!v.paused || target.is_none()))
    {
        return Ok(false);
    }
    if let Some(target) = target {
        let Some(r) = sqlx::query!(
            r#"SELECT id AS "id!: Uuid",origin AS "origin?: String" FROM notification_services
 WHERE service=?1 AND revision=?2 AND audience!='off' AND (?3 IS NULL OR EXISTS
 (SELECT 1 FROM profiles WHERE id=?3 AND (role IN (1,2) OR audience='everyone')))"#,
            service,
            revision,
            owner
        )
        .fetch_optional(&mut *tx)
        .await?
        else {
            return Ok(false);
        };
        let secret = Secret::new(serde_json::to_string(target).map_err(|e| sqlx::Error::Encode(Box::new(e)))?);
        let value = connections.store().seal_target(r.id, &binding(owner, r.origin.as_deref()), &secret);
        // Replaced in place: removing it would cancel what's waiting to go,
        // which starts afresh with the new one.
        sqlx::query!(
            "INSERT INTO notification_targets(service,profile,nonce,sealed) VALUES(?1,?2,?3,?4)
             ON CONFLICT(service,ifnull(profile,x'')) DO UPDATE SET nonce=excluded.nonce,sealed=excluded.sealed,failed=0",
            service,
            owner,
            value.nonce,
            value.sealed
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query!(
            "UPDATE notification_outbox SET tries=0,due=0 WHERE service=?1 AND shared=?2
             AND (shared OR story IN (SELECT id FROM notifications WHERE profile=?3))",
            service,
            shared,
            profile
        )
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query!("DELETE FROM notification_targets WHERE service=?1 AND profile IS ?2", service, owner)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(true)
}

/// Whether a saved destination keeps failing.
pub(crate) async fn mark(
    conn: &mut sqlx::SqliteConnection,
    service: &str,
    owner: Option<Uuid>,
    failed: bool,
) -> Result<(), DbError> {
    sqlx::query!(
        "UPDATE notification_targets SET failed=?1 WHERE service=?2 AND profile IS ?3",
        failed,
        service,
        owner
    )
    .execute(conn)
    .await?;
    Ok(())
}

/// A test reached the saved destination.
pub async fn works(db: &Db, service: &str, owner: Option<Uuid>) -> Result<(), DbError> {
    let mut tx = db.write().await?;
    mark(&mut tx, service, owner, false).await?;
    tx.commit().await?;
    Ok(())
}

#[derive(PartialEq)]
pub struct Route {
    pub id: Uuid,
    pub origin: Option<String>,
    pub address: Option<String>,
    pub target: Option<Target>,
}
pub async fn resolve(
    db: &Db,
    connections: &Connections,
    owner: Option<Uuid>,
    service: &str,
    story: Option<i64>,
) -> Result<Option<Route>, DbError> {
    let shared = owner.is_none();
    let Some(r)=sqlx::query!(r#"SELECT id AS "id!: Uuid",origin AS "origin?: String",address AS "address?: String",nonce AS "nonce?: Vec<u8>",sealed AS "sealed?: Vec<u8>"
 FROM notification_routes WHERE profile IS ?1 AND service=?2 AND (?3 IS NULL OR EXISTS
 (SELECT 1 FROM notification_outbox WHERE story=?3 AND service=?2 AND shared=?4))"#,owner,service,story,shared).fetch_optional(db.read()).await? else{return Ok(None)};
    let target = r
        .nonce
        .zip(r.sealed)
        .and_then(|(nonce, sealed)| {
            connections.store().open_target(r.id, &binding(owner, r.origin.as_deref()), &Sealed { nonce, sealed }).ok()
        })
        .and_then(|s| serde_json::from_str(s.expose()).ok());
    Ok(Some(Route { id: r.id, origin: r.origin, address: r.address, target }))
}
pub async fn reserve(db: &Db, key: &str, now: i64, email: bool) -> Result<bool, DbError> {
    let mut tx = db.write().await?;
    let cutoff = now - crate::inbox::DAY;
    sqlx::query!("DELETE FROM notification_attempts WHERE sent<=?1", cutoff).execute(&mut *tx).await?;
    let since = if email { cutoff } else { now - 3600000 };
    let count =
        sqlx::query_scalar!("SELECT count(*) FROM notification_attempts WHERE service=?1 AND sent>?2", key, since)
            .fetch_one(&mut *tx)
            .await?;
    if count >= if email { 50 } else { 20 } {
        return Ok(false);
    }
    sqlx::query!("INSERT INTO notification_attempts VALUES(?1,?2)", key, now).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(true)
}

/// Gives back what [`reserve`] took at `now` for a send that never went.
pub async fn give_back(db: &Db, key: &str, now: i64) -> Result<(), DbError> {
    let mut tx = db.write().await?;
    sqlx::query!(
        "DELETE FROM notification_attempts WHERE rowid=
         (SELECT rowid FROM notification_attempts WHERE service=?1 AND sent=?2 LIMIT 1)",
        key,
        now
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Tests have as many of their own, so they can't use up real alerts.
pub async fn reserve_email(db: &Db, address: &str, now: i64, test: bool) -> Result<bool, DbError> {
    use base64::Engine as _;
    use sha2::{Digest, Sha256};
    let mut key = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(address.to_ascii_lowercase()));
    if test {
        key.push_str(":test");
    }
    reserve(db, &key, now, true).await
}
