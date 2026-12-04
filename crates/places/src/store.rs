//! Places' one row of settings ([ops.md](../../../specs/ops.md#places-for-addresses)).

use db::{Db, DbError};

use crate::Month;

/// Where the list comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// DB-IP's free country list, downloaded each month.
    DbIp,
    /// A file on the server, which Bosh reads and never downloads.
    File,
}

impl Source {
    pub fn word(self) -> &'static str {
        match self {
            Self::DbIp => "dbip",
            Self::File => "file",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "dbip" => Some(Self::DbIp),
            "file" => Some(Self::File),
            _ => None,
        }
    }
}

/// The settings, and how the downloads are going.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub on: bool,
    pub source: Source,
    pub file: Option<String>,
    /// The downloaded list's month.
    pub month: Option<Month>,
    /// When the downloaded list was swapped in.
    pub updated: Option<i64>,
    /// The first failed try since the last list came.
    pub failing_since: Option<i64>,
    /// Why the last try failed.
    pub failure: Option<String>,
    /// When to look again; none, at the next check.
    pub next_try: Option<i64>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            on: false,
            source: Source::DbIp,
            file: None,
            month: None,
            updated: None,
            failing_since: None,
            failure: None,
            next_try: None,
        }
    }
}

pub async fn read(db: &Db) -> Result<Settings, DbError> {
    let row = sqlx::query!(
        r#"SELECT places AS "on: bool", source, file, month, updated, failing_since, failure, next_try
           FROM places_settings WHERE id = 1"#
    )
    .fetch_one(db.read())
    .await?;
    Ok(Settings {
        on: row.on,
        source: Source::parse(&row.source).unwrap_or(Source::DbIp),
        file: row.file,
        month: row.month.as_deref().and_then(Month::parse),
        updated: row.updated,
        failing_since: row.failing_since,
        failure: row.failure,
        next_try: row.next_try,
    })
}

pub async fn write(db: &Db, s: &Settings) -> Result<(), DbError> {
    let mut tx = db.write().await?;
    let source = s.source.word();
    let month = s.month.map(|m| m.to_string());
    sqlx::query!(
        "UPDATE places_settings
         SET places = ?1, source = ?2, file = ?3, month = ?4, updated = ?5, failing_since = ?6,
             failure = ?7, next_try = ?8
         WHERE id = 1",
        s.on,
        source,
        s.file,
        month,
        s.updated,
        s.failing_since,
        s.failure,
        s.next_try,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}
