//! Recording rules brought from elsewhere (moving-in.md#recording-rules):
//! the channel a rule names, matched to this server's by the guide's id,
//! then by number and call sign; and the program's next airing in the
//! guide, by the guide's series id, then by its title within the channels
//! matched. A rule is made from that airing, as one made from the guide.

use uuid::Uuid;

use super::Recordings;
use crate::LiveError;

/// What a rule from elsewhere names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WantedRule {
    /// Its channel by the guide's id for it; by its number; by its call
    /// sign. None of them for any channel.
    pub guide_channel: Option<String>,
    pub number: Option<String>,
    pub call_sign: Option<String>,
    /// The program, by the guide's series id where it's known, and its
    /// title.
    pub series_id: Option<String>,
    pub title: String,
}

/// Where a rule from elsewhere can be made from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleMatch {
    /// The program's next airing: its channel and its start.
    Airing { channel: Uuid, start: i64, on_channel: bool },
    /// Live TV has no channels yet.
    NotSetUp,
    /// The channel it names isn't one of this server's.
    NoChannel,
    /// Its program isn't in the guide, on the channel matched or any.
    NoProgram,
}

impl Recordings {
    /// Where a rule naming `wanted` can be made from: the next airing of
    /// its program, on its channel where it names one.
    pub async fn match_rule(&self, wanted: &WantedRule) -> Result<RuleMatch, LiveError> {
        let db = &self.0.live.0.db;
        let shown = sqlx::query_scalar!(r#"SELECT COUNT(*) AS "n!: i64" FROM live_channels WHERE shown = 1"#)
            .fetch_one(db.read())
            .await?;
        if shown == 0 {
            return Ok(RuleMatch::NotSetUp);
        }
        let clean = |v: &Option<String>| v.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned);
        let (guide_channel, number, call_sign) =
            (clean(&wanted.guide_channel), clean(&wanted.number), clean(&wanted.call_sign));
        let mut channel = None;
        if let Some(id) = &guide_channel {
            channel = sqlx::query_scalar!(
                r#"SELECT id AS "id!: Uuid" FROM live_channels WHERE shown = 1 AND guide_channel = ?1
                   ORDER BY rank LIMIT 1"#,
                id
            )
            .fetch_optional(db.read())
            .await?;
        }
        if channel.is_none()
            && let Some(number) = &number
        {
            channel = sqlx::query_scalar!(
                r#"SELECT id AS "id!: Uuid" FROM live_channels WHERE shown = 1 AND COALESCE(set_number, number) = ?1
                   ORDER BY rank LIMIT 1"#,
                number
            )
            .fetch_optional(db.read())
            .await?;
        }
        if channel.is_none()
            && let Some(call_sign) = &call_sign
        {
            channel = sqlx::query_scalar!(
                r#"SELECT c.id AS "id!: Uuid" FROM live_channels c
                   JOIN live_guide_channels g ON g.guide = c.guide AND g.channel = c.guide_channel
                   WHERE c.shown = 1 AND g.call_sign = ?1 COLLATE NOCASE ORDER BY c.rank LIMIT 1"#,
                call_sign
            )
            .fetch_optional(db.read())
            .await?;
        }
        let named = guide_channel.is_some() || number.is_some() || call_sign.is_some();
        if named && channel.is_none() {
            return Ok(RuleMatch::NoChannel);
        }
        let now = self.0.live.now();
        let series = clean(&wanted.series_id);
        let title = wanted.title.trim();
        let airing = sqlx::query!(
            r#"SELECT c.id AS "channel!: Uuid", p.start FROM live_channels c
               JOIN live_programs p ON p.guide = c.guide AND p.channel = c.guide_channel
               WHERE c.shown = 1 AND (?1 IS NULL OR c.id = ?1) AND p.stop > ?2
                 AND ((?3 IS NOT NULL AND p.series_id = ?3) OR p.title = ?4 COLLATE NOCASE)
               ORDER BY (?3 IS NOT NULL AND p.series_id = ?3) DESC, p.start LIMIT 1"#,
            channel,
            now,
            series,
            title
        )
        .fetch_optional(db.read())
        .await?;
        Ok(match airing {
            Some(a) => RuleMatch::Airing { channel: a.channel, start: a.start, on_channel: channel.is_some() },
            None => RuleMatch::NoProgram,
        })
    }
}
