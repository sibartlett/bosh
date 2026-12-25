//! The file a download takes: the one made for its plan already, or a new
//! one queued (playback.md#converted-downloads).

use db::DbError;
use uuid::Uuid;

use super::{Decodes, FilePlan, State};

/// A file found for a plan.
struct Found {
    id: Uuid,
    state: String,
    kept: bool,
    /// What its video is, where not H.264 ([`Decodes`]).
    video: Option<String>,
    /// The copy's file isn't the one it was made from.
    changed: bool,
}

/// The file there is for `plan`, whatever its state.
async fn file_for(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    plan: &FilePlan,
) -> Result<Option<Found>, DbError> {
    let size = plan.size.as_str();
    Ok(sqlx::query_as!(
        Found,
        r#"SELECT id AS "id!: Uuid", state, kept IS NOT NULL AS "kept!: bool", video,
                  source IS NULL OR source IS NOT (SELECT hex(p.file_id) || ':' || s.size || ':' || IFNULL(s.modified, '')
                                 FROM copy_parts p JOIN files s ON s.id = p.file_id
                                     WHERE p.copy_id = f.copy_id ORDER BY p.position LIMIT 1) AS "changed!: bool"
           FROM download_files f
           WHERE copy_id = ?1 AND size = ?2 AND audio = ?3 AND burned = ?4"#,
        plan.copy,
        size,
        plan.audio,
        plan.burned
    )
    .fetch_optional(&mut **tx)
    .await?)
}

/// The file made for `plan`, or a new one queued: its id and state. One
/// kept since its downloads were collected is taken as it is, unless the
/// copy's file changed since; one that failed is tried again. An original
/// whose video a device that `decodes` doesn't play, made for another of the
/// copy's file before it was replaced, isn't taken: the plan's size becomes
/// the one in its place.
pub(super) async fn find_or_make_file(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    context: &context::Context,
    plan: &mut FilePlan,
    decodes: Decodes,
    now: i64,
    stale: &mut Vec<(Uuid, String)>,
) -> Result<(Uuid, State), DbError> {
    let mut found = file_for(tx, plan).await?;
    // One to be made of what the copy's file has become: which video that
    // is, is looked at then. A queued one's is recorded as its turn comes,
    // some time before it's converting.
    let made_anew = |row: &Found| row.state == "failed" || (row.changed && row.kept);
    let taken = found.as_ref().filter(|row| !made_anew(row));
    if taken.is_some_and(|row| !decodes.plays(row.video.as_deref())) {
        plan.size = plan.instead;
        found = file_for(tx, plan).await?;
    }
    // A kept file made from what the copy's file no longer is (replaced,
    // or written again), or never known, isn't taken: it goes (what was
    // made of it once the caller commits, into `stale`), and it's made
    // again.
    let found = match found {
        Some(row) if row.kept && row.changed => {
            let subtitles = sqlx::query_scalar!("DELETE FROM download_files WHERE id = ?1 RETURNING subtitles", row.id)
                .fetch_one(&mut **tx)
                .await?;
            stale.push((row.id, subtitles));
            None
        }
        found => found,
    };
    match found {
        Some(row) if row.state == "failed" => {
            sqlx::query!(
                "UPDATE download_files SET state = 'queued', error = NULL, progress = 0, turn_of = NULL,
                     no_room_since = NULL, started = NULL, started_progress = NULL, video = NULL
                 WHERE id = ?1",
                row.id
            )
            .execute(&mut **tx)
            .await?;
            Ok((row.id, State::Queued))
        }
        Some(row) => {
            // A kept file is needed again: no longer the first to go.
            if row.kept {
                sqlx::query!("UPDATE download_files SET kept = NULL WHERE id = ?1", row.id).execute(&mut **tx).await?;
            }
            Ok((row.id, State::of(&row.state).unwrap_or(State::Queued)))
        }
        None => {
            let id = context.new_id();
            let size = plan.size.as_str();
            sqlx::query!(
                "INSERT INTO download_files (id, copy_id, size, audio, burned, state, created)
                 VALUES (?1, ?2, ?3, ?4, ?5, 'queued', ?6)",
                id,
                plan.copy,
                size,
                plan.audio,
                plan.burned,
                now
            )
            .execute(&mut **tx)
            .await?;
            Ok((id, State::Queued))
        }
    }
}
