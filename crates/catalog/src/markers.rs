//! A copy's intro and credits, and its chapters, in the copy's timeline
//! (playback.md#progress-and-markers): what the play answer gives, what
//! marks a work watched at the credits, and when Up next comes.
//!
//! Markers are kept per file (catalog.md#the-schema), from several
//! sources; for each kind the first source that has one is given: the
//! owner's, then the file's named chapters (kept, or read from its probe
//! here), then Plex's, then audio fingerprints'. A copy of several parts
//! gives each part's in turn, moved by where the part starts in the
//! copy.

use serde::Deserialize;
use uuid::Uuid;

use crate::{Catalog, CatalogError};

/// The sources of markers, the first given before the others.
const SOURCES: &[&str] = &["owner", "chapter", "plex", "fingerprint"];

/// Chapters too many to list are cut here: a file of a thousand chapters
/// is a mistake, and the player's list isn't for it.
pub const CHAPTERS_AT_MOST: usize = 500;
/// A chapter's name is cut to this many characters.
const NAME_AT_MOST: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MarkerKind {
    Intro,
    Credits,
}

impl MarkerKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Intro => "intro",
            Self::Credits => "credits",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        match s {
            "intro" => Some(Self::Intro),
            "credits" => Some(Self::Credits),
            _ => None,
        }
    }
}

/// An intro or the credits, in milliseconds in the copy's timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Marker {
    pub kind: MarkerKind,
    pub start: i64,
    pub end: i64,
}

/// A chapter, in milliseconds in the copy's timeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chapter {
    pub start: i64,
    pub name: String,
}

/// What a copy's timeline holds besides its length.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Timeline {
    /// In order of their start.
    pub markers: Vec<Marker>,
    /// In order of their start.
    pub chapters: Vec<Chapter>,
}

impl Timeline {
    /// Where the credits start, as the end of the work: the last credits
    /// marker in the copy's second half (one before it is a cold open's,
    /// or a mistake, and isn't the end). Watched and Up next come from
    /// here (playback.md#progress-and-markers).
    pub fn credits_from(&self, duration: Option<i64>) -> Option<i64> {
        let duration = duration.filter(|d| *d > 0)?;
        self.markers
            .iter()
            .filter(|m| m.kind == MarkerKind::Credits)
            .map(|m| m.start)
            .filter(|start| *start >= duration / 2 && *start < duration)
            .max()
    }
}

/// A chapter as the transcoder's probe keeps it.
#[derive(Deserialize)]
struct ProbedChapter {
    start_ms: i64,
    end_ms: i64,
    #[serde(default)]
    title: Option<String>,
}

/// The kind a chapter's name says it is, if it says: "Intro", "Opening
/// Credits", "End Credits" and the like. Names a scene may have
/// ("Opening", "Ending", "Introduction") aren't taken.
pub fn kind_named(name: &str) -> Option<MarkerKind> {
    let words: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() { c.to_ascii_lowercase() } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    match words.as_str() {
        "intro" | "opening credits" | "opening titles" | "opening theme" | "title sequence" | "main titles"
        | "theme song" => Some(MarkerKind::Intro),
        "credits" | "end credits" | "ending credits" | "closing credits" | "end titles" | "outro" => {
            Some(MarkerKind::Credits)
        }
        _ => None,
    }
}

/// One part's file, how long it is and what it holds. A part plays its
/// file whole (cutting a part's stretch of a file isn't built,
/// playback.md#streams), so its markers are the file's.
struct PartRead {
    file: Uuid,
    length: Option<i64>,
    /// Its named chapters count as markers: a video's only, not a book's.
    video: bool,
    chapters: Vec<ProbedChapter>,
}

impl Catalog {
    /// A copy's markers and chapters, in its timeline; empty for no such
    /// copy. `starts` are where its parts start, as the stream playing it
    /// joins them, for as many parts as that's known (the parts after one
    /// of unknown length give nothing); else from the files' durations.
    pub async fn timeline_of(&self, copy: Uuid, starts: Option<&[i64]>) -> Result<Timeline, CatalogError> {
        let mut read = self.db.read().begin().await?;
        let rows = sqlx::query!(
            r#"SELECT p.file_id AS "file!: Uuid", f.duration, f.video_codec IS NOT NULL AS "video!: bool",
                      json_extract(f.probe, '$.chapters') AS "chapters?: String"
               FROM copy_parts p JOIN files f ON f.id = p.file_id
               WHERE p.copy_id = ?1 ORDER BY p.position"#,
            copy
        )
        .fetch_all(&mut *read)
        .await?;
        let parts: Vec<PartRead> = rows
            .into_iter()
            .map(|r| PartRead {
                file: r.file,
                length: r.duration.filter(|d| *d > 0),
                video: r.video,
                chapters: r.chapters.and_then(|c| serde_json::from_str(&c).ok()).unwrap_or_default(),
            })
            .collect();
        let mut timeline = Timeline::default();
        let mut offset = Some(0i64);
        for (index, part) in parts.iter().enumerate() {
            let at = match starts {
                Some(starts) => starts.get(index).copied(),
                None => offset,
            };
            let Some(at) = at else { break };
            let kept = sqlx::query!(
                r#"SELECT kind, start, "end" AS "end_at", source FROM markers
                   WHERE file_id = ?1 AND kind IN ('intro', 'credits') ORDER BY start"#,
                part.file
            )
            .fetch_all(&mut *read)
            .await?;
            let mut found: Vec<(MarkerKind, i64, i64, usize)> = kept
                .into_iter()
                .filter_map(|m| {
                    let kind = MarkerKind::parse(&m.kind)?;
                    let rank = SOURCES.iter().position(|s| *s == m.source)?;
                    let (start, end) = within(part.length, m.start, m.end_at)?;
                    Some((kind, start, end, rank))
                })
                .collect();
            if part.video {
                let chapter_rank = SOURCES.iter().position(|s| *s == "chapter").unwrap_or(1);
                for c in &part.chapters {
                    let kind = c.title.as_deref().and_then(kind_named);
                    if let (Some(kind), Some((start, end))) = (kind, within(part.length, c.start_ms, c.end_ms)) {
                        found.push((kind, start, end, chapter_rank));
                    }
                }
            }
            // The best source among those whose markers are in the part.
            for kind in [MarkerKind::Intro, MarkerKind::Credits] {
                let Some(best) = found.iter().filter(|m| m.0 == kind).map(|m| m.3).min() else { continue };
                for (_, start, end, _) in found.iter().filter(|m| m.0 == kind && m.3 == best) {
                    let marker = Marker { kind, start: at + start, end: at + end };
                    if !timeline.markers.contains(&marker) {
                        timeline.markers.push(marker);
                    }
                }
            }
            for c in &part.chapters {
                if timeline.chapters.len() >= CHAPTERS_AT_MOST {
                    break;
                }
                let Some((start, _)) = within(part.length, c.start_ms, c.end_ms.max(c.start_ms + 1)) else { continue };
                let name: String =
                    c.title.as_deref().map(str::trim).unwrap_or_default().chars().take(NAME_AT_MOST).collect();
                timeline.chapters.push(Chapter { start: at + start, name });
            }
            offset = part.length.map(|l| at + l);
        }
        timeline.markers.sort_by_key(|m| (m.start, m.end));
        timeline.chapters.sort_by_key(|c| c.start);
        timeline.chapters.dedup_by_key(|c| c.start);
        Ok(timeline)
    }
}

/// A stretch of a file, clipped to its length where that's known; `None`
/// if it's no stretch at all, or starts before the file or past its end.
fn within(length: Option<i64>, start: i64, end: i64) -> Option<(i64, i64)> {
    let to = length.map_or(end, |l| end.min(l));
    (start >= 0 && to > start).then_some((start, to))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_chapters() {
        assert_eq!(kind_named("Intro"), Some(MarkerKind::Intro));
        assert_eq!(kind_named("  Opening Credits "), Some(MarkerKind::Intro));
        assert_eq!(kind_named("End-Credits"), Some(MarkerKind::Credits));
        assert_eq!(kind_named("Credits"), Some(MarkerKind::Credits));
        assert_eq!(kind_named("Chapter 1"), None);
        assert_eq!(kind_named("The Opening of the Box"), None);
        assert_eq!(kind_named("Ending"), None, "a scene's name");
        assert_eq!(kind_named("Introduction"), None);
    }

    #[test]
    fn credits_from_the_second_half() {
        let at = |start| Marker { kind: MarkerKind::Credits, start, end: start + 1000 };
        let timeline = Timeline { markers: vec![at(100_000), at(2_500_000)], chapters: Vec::new() };
        assert_eq!(timeline.credits_from(Some(2_700_000)), Some(2_500_000), "the last");
        let early = Timeline { markers: vec![at(100_000)], chapters: Vec::new() };
        assert_eq!(early.credits_from(Some(2_700_000)), None, "a cold open's isn't the end");
        assert_eq!(timeline.credits_from(None), None);
    }

    #[test]
    fn stretches_of_a_file() {
        assert_eq!(within(Some(5000), 0, 2000), Some((0, 2000)));
        assert_eq!(within(Some(5000), 4000, 9000), Some((4000, 5000)));
        assert_eq!(within(Some(5000), 6000, 9000), None);
        assert_eq!(within(Some(5000), -5, 2000), None);
        assert_eq!(within(None, 1000, 1000), None, "no stretch");
        assert_eq!(within(None, 1000, 9000), Some((1000, 9000)));
    }

    #[test]
    fn credits_past_the_end_dont_hide_those_before() {
        let at = |start| Marker { kind: MarkerKind::Credits, start, end: start + 1000 };
        let timeline = Timeline { markers: vec![at(2_400_000), at(2_660_000)], chapters: Vec::new() };
        assert_eq!(timeline.credits_from(Some(2_650_000)), Some(2_400_000));
    }
}
