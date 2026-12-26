//! Shows, their seasons and their episodes, as scanning finds them
//! (scanning.md#names, catalog.md#kinds): the show a file's folder names,
//! found or made, the season of its number, and the episode, so a file
//! renamed or moved keeps the episode it was, and its people's data.
//!
//! A show is a top work; its seasons are its children by their numbers
//! (`0` for specials), and its episodes theirs. An episode's numbers in each
//! order are in `episode_numbers` (catalog.md#show-orders).

use std::collections::HashMap;

use context::Context;
use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use serde_json::Value;

use crate::matched::{Metadata, Written, apply};
use crate::scanned::{Guess, Library, sort_title};
use crate::{Catalog, CatalogError, next_seq};

/// What a file's name says of its episode, beside its show's title, year
/// and ids in its [`Guess`] (scanning.md#names).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EpisodeGuess {
    /// The season its name or folder gives; `0` for specials.
    pub season: Option<i64>,
    /// Its episodes' numbers, in its season, or absolute when `absolute`:
    /// two or more for a double episode in one file.
    pub numbers: Vec<i64>,
    /// The numbers count from the show's first episode, not the season's.
    pub absolute: bool,
    /// A daily show's air date, as `YYYY-MM-DD`.
    pub date: Option<String>,
    /// The episode's title, where its name gives one.
    pub title: Option<String>,
    /// The show's folder in the location ("" for files in its root): a
    /// file beside another in it is of the same show.
    pub show_folder: String,
    /// The file's own folder in the location, without the season folders
    /// at its end, when that's deeper than the show folder: where two shows
    /// have files in the show folder, the one with files in it is the
    /// file's. Empty otherwise.
    pub folder: String,
}

/// The shows with files in the show folder `episode` names, leaving out the
/// copies of the file `except`: the one with the most in the file's own
/// folder ([`EpisodeGuess::folder`]) first, or for a file in the show
/// folder's own season folders, the one with the most in those; then the
/// one with the most in all.
async fn folder_shows(
    tx: &mut Transaction<'static, Sqlite>,
    library: &Library,
    episode: &EpisodeGuess,
    except: Option<Uuid>,
) -> Result<Vec<Uuid>, CatalogError> {
    if episode.show_folder.is_empty() {
        return Ok(Vec::new());
    }
    let pattern = format!("{}/%", like_escaped(&episode.show_folder));
    // Each show's files, counted by the folder they're in.
    let folders = sqlx::query!(
        r#"SELECT w.root_id AS "show!: Uuid", rtrim(f.path, replace(f.path, '/', '')) AS "folder!: String",
                  COUNT(*) AS "files!: i64"
           FROM files f
           JOIN copy_parts p ON p.file_id = f.id JOIN copies c ON c.id = p.copy_id JOIN works w ON w.id = c.work_id
           WHERE f.location_id = ?1 AND f.path LIKE ?2 ESCAPE '\' AND w.kind = 'episode' AND c.origin = 'scanned'
             AND c.id NOT IN (SELECT q.copy_id FROM copy_parts q WHERE q.file_id = ?3)
           GROUP BY w.root_id, 2"#,
        library.location,
        pattern,
        except
    )
    .fetch_all(&mut **tx)
    .await?;
    // `folder` (a file's own folder, as `LIKE` matches it, case aside) is
    // `within` or in it.
    let in_folder = |folder: &str, within: &str| {
        folder.get(..within.len()).is_some_and(|start| start.eq_ignore_ascii_case(within))
            && matches!(folder.as_bytes().get(within.len()), None | Some(b'/'))
    };
    // Each show's files: in the file's own folder (a nested show's,
    // `Doctor Who/Torchwood`); in the show folder itself or its season
    // folders; and in all.
    #[derive(Default)]
    struct Files {
        own: i64,
        main: i64,
        all: i64,
    }
    let mut files: HashMap<Uuid, Files> = HashMap::new();
    for row in folders {
        let inside = row.folder.get(episode.show_folder.len() + 1..).unwrap_or_default();
        let main = inside.split('/').filter(|f| !f.is_empty()).all(|f| season_folder(f).is_some());
        let own = !episode.folder.is_empty() && in_folder(&row.folder, &episode.folder);
        let counted = files.entry(row.show).or_default();
        counted.own += if own { row.files } else { 0 };
        counted.main += if main { row.files } else { 0 };
        counted.all += row.files;
    }
    // A file in a folder of its own goes to the show with files there; one
    // in the show folder's own season folders to the show with the most
    // files in those, and of shows with as many, the one with none
    // elsewhere (not a nested show with strays there). Then the show with
    // the most files in the show folder.
    let rank = |f: &Files| match episode.folder.is_empty() {
        true => (f.main, i64::from(f.main == f.all), f.all),
        false => (f.own, 0, f.all),
    };
    let mut shows: Vec<(Uuid, (i64, i64, i64))> = files.iter().map(|(show, f)| (*show, rank(f))).collect();
    shows.sort_by(|(a, x), (b, y)| y.cmp(x).then(a.cmp(b)));
    Ok(shows.into_iter().take(4).map(|(show, _)| show).collect())
}

/// The season a folder named `name` is: `Season 01` and `S1` are 1,
/// `Specials` 0 (scanning.md#names); a folder of another name is none.
pub fn season_folder(name: &str) -> Option<u32> {
    let name = name.trim();
    if name.eq_ignore_ascii_case("specials") {
        return Some(0);
    }
    let number = |digits: &str| {
        (1..=4).contains(&digits.len()).then_some(())?;
        digits.bytes().all(|b| b.is_ascii_digit()).then(|| digits.parse().ok())?
    };
    let lower = name.to_ascii_lowercase();
    for word in ["season", "series", "staffel", "saison", "temporada", "stagione"] {
        if let Some(rest) = lower.strip_prefix(word) {
            return number(rest.trim_start_matches([' ', '.', '_', '-']));
        }
    }
    lower.strip_prefix('s').and_then(number)
}

/// The show a file of `guess` is of, when there's one: one with an id
/// the name gives; one whose episodes have files in the same show folder
/// of the same location (the most of them), unless its ids say it's
/// another show, leaving out the copies of the file `except` (the one
/// being placed); for a name without ids, one in the library with the
/// same title and year and no ids either (ids stand for a folder's name
/// and year: `Show {tmdb-1}` and a plain `Show` are two shows until
/// matching finds them one).
pub(crate) async fn find_show(
    tx: &mut Transaction<'static, Sqlite>,
    library: &Library,
    guess: &Guess,
    episode: &EpisodeGuess,
    except: Option<Uuid>,
) -> Result<Option<Uuid>, CatalogError> {
    for (provider, value) in &guess.ids {
        let found = sqlx::query_scalar!(
            r#"SELECT work_id AS "w!: Uuid" FROM work_ids WHERE provider = ?1 AND kind = 'show' AND value = ?2"#,
            provider,
            value
        )
        .fetch_optional(&mut **tx)
        .await?;
        if found.is_some() {
            return Ok(found);
        }
    }
    if !episode.show_folder.is_empty() {
        for show in folder_shows(tx, library, episode, except).await? {
            // A show the owner matched by hand keeps its folder whatever
            // ids the folder's name gives.
            if !ids_clash(tx, show, guess).await? || owners_show(tx, show).await? {
                return Ok(Some(show));
            }
        }
    }
    if guess.ids.is_empty() {
        let title = show_title(tx, library, guess).await?;
        return Ok(sqlx::query_scalar!(
            r#"SELECT w.id AS "w!: Uuid" FROM works w JOIN library_works lw ON lw.work_id = w.id
               WHERE lw.library_id = ?1 AND w.kind = 'show' AND w.title = ?2 COLLATE NOCASE AND w.year IS ?3
                 AND NOT EXISTS (SELECT 1 FROM work_ids i WHERE i.work_id = w.id)
               ORDER BY w.id LIMIT 1"#,
            library.id,
            title,
            guess.year
        )
        .fetch_optional(&mut **tx)
        .await?);
    }
    Ok(None)
}

/// The title of the show a file of `guess` is of: its name's; for a
/// location that is the show (its seasons' folders at its root), which
/// gives none, the location's folder's.
async fn show_title(
    tx: &mut Transaction<'static, Sqlite>,
    library: &Library,
    guess: &Guess,
) -> Result<String, CatalogError> {
    if !guess.title.is_empty() {
        return Ok(guess.title.clone());
    }
    let root =
        sqlx::query_scalar!("SELECT root FROM locations WHERE id = ?1", library.location).fetch_one(&mut **tx).await?;
    let name = root.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default().trim();
    Ok(if name.is_empty() { root } else { name.to_owned() })
}

/// The show a file of `guess` is of (scanning.md#names), found or made:
/// the one [`find_show`] finds, else a new one. The show takes the ids
/// the name gives that no other show has.
#[allow(clippy::too_many_arguments, reason = "one transaction's state, passed down")]
pub(crate) async fn show_for(
    tx: &mut Transaction<'static, Sqlite>,
    context: &Context,
    library: &Library,
    guess: &Guess,
    episode: &EpisodeGuess,
    except: Option<Uuid>,
    seq: i64,
    now: i64,
) -> Result<Uuid, CatalogError> {
    if let Some(show) = find_show(tx, library, guess, episode, except).await? {
        add_show_ids(tx, show, guess).await?;
        return Ok(show);
    }
    let id = context.new_id();
    let title = show_title(tx, library, guess).await?;
    let sort = sort_title(&title);
    sqlx::query!(
        "INSERT INTO works (id, kind, root_id, language, title, sort_title, year, origin, field_sources, added, seq)
         VALUES (?1, 'show', ?1, ?2, ?3, ?4, ?5, 'unidentified', '{\"title\":\"generated\",\"year\":\"generated\"}', ?6, ?7)",
        id,
        library.language,
        title,
        sort,
        guess.year,
        now,
        seq
    )
    .execute(&mut **tx)
    .await?;
    add_show_ids(tx, id, guess).await?;
    Ok(id)
}

/// The episodes a file of `guess` holds, found or made under the show its
/// name gives, the first first: one per number of a double episode, else
/// one. A numbered episode is found by its season's number and its own; an
/// absolute one by its absolute number; a daily show's by its date; one
/// without numbers by its title.
#[allow(clippy::too_many_arguments, reason = "one transaction's state, passed down")]
pub(crate) async fn episodes_for(
    tx: &mut Transaction<'static, Sqlite>,
    context: &Context,
    library: &Library,
    guess: &Guess,
    episode: &EpisodeGuess,
    except: Option<Uuid>,
    seq: i64,
    now: i64,
) -> Result<Vec<Uuid>, CatalogError> {
    let show = show_for(tx, context, library, guess, episode, except, seq, now).await?;
    episodes_in(tx, context, library, show, guess, episode, seq, now).await
}

/// The episodes a file of `guess` holds in `show`, found or made, as
/// [`episodes_for`] says.
#[allow(clippy::too_many_arguments, reason = "one transaction's state, passed down")]
pub(crate) async fn episodes_in(
    tx: &mut Transaction<'static, Sqlite>,
    context: &Context,
    library: &Library,
    show: Uuid,
    guess: &Guess,
    episode: &EpisodeGuess,
    seq: i64,
    now: i64,
) -> Result<Vec<Uuid>, CatalogError> {
    let language = library.language.as_str();
    let mut found = Vec::new();
    if let Some(date) = &episode.date {
        let existing = sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM works WHERE root_id = ?1 AND kind = 'episode' AND date = ?2
               ORDER BY "index" IS NULL, id LIMIT 1"#,
            show,
            date
        )
        .fetch_optional(&mut **tx)
        .await?;
        let work = match existing {
            Some(work) => work,
            None => {
                let year = date.get(..4).and_then(|y| y.parse::<i64>().ok());
                let number = episode.season.or(year).unwrap_or(1);
                let season = season_for(tx, context, show, number, language, seq, now).await?;
                let title = episode.title.clone().unwrap_or_else(|| date.clone());
                let child = NewChild { kind: "episode", index: None, title: &title, date: Some(date), year };
                insert_child(tx, context, show, season, language, &child, seq, now).await?
            }
        };
        found.push(work);
        return Ok(found);
    }
    if episode.numbers.is_empty() {
        let title = episode.title.clone().unwrap_or_else(|| guess.title.clone());
        // In its season, where its name gives one.
        let existing = sqlx::query_scalar!(
            r#"SELECT e.id AS "id!: Uuid" FROM works e LEFT JOIN works s ON s.id = e.parent_id
               WHERE e.root_id = ?1 AND e.kind = 'episode' AND e.title = ?2 COLLATE NOCASE
                 AND (?3 IS NULL OR s."index" = ?3)
               ORDER BY e.id LIMIT 1"#,
            show,
            title,
            episode.season
        )
        .fetch_optional(&mut **tx)
        .await?;
        let work = match existing {
            Some(work) => work,
            None => {
                let season = season_for(tx, context, show, episode.season.unwrap_or(1), language, seq, now).await?;
                let child = NewChild { kind: "episode", index: None, title: &title, date: None, year: None };
                insert_child(tx, context, show, season, language, &child, seq, now).await?
            }
        };
        found.push(work);
        return Ok(found);
    }
    for &number in &episode.numbers {
        let work = if episode.absolute {
            let existing = sqlx::query_scalar!(
                r#"SELECT w.id AS "id!: Uuid" FROM episode_numbers n JOIN works w ON w.id = n.work_id
                   WHERE w.root_id = ?1 AND n."order" = 'absolute' AND n.number = ?2 ORDER BY w.id LIMIT 1"#,
                show,
                number
            )
            .fetch_optional(&mut **tx)
            .await?;
            match existing {
                Some(work) => work,
                None => {
                    // Until matching says which season it's in, the first:
                    // its place there is its absolute number's.
                    let season = season_for(tx, context, show, 1, language, seq, now).await?;
                    let title = episode_title(episode, number);
                    let child = NewChild { kind: "episode", index: None, title: &title, date: None, year: None };
                    let work = insert_child(tx, context, show, season, language, &child, seq, now).await?;
                    set_number(tx, work, "absolute", None, number).await?;
                    work
                }
            }
        } else {
            let number_of_season = episode.season.unwrap_or(1);
            let season = season_for(tx, context, show, number_of_season, language, seq, now).await?;
            let existing = sqlx::query_scalar!(
                r#"SELECT id AS "id!: Uuid" FROM works WHERE parent_id = ?1 AND kind = 'episode' AND "index" = ?2
                   ORDER BY id LIMIT 1"#,
                season,
                number
            )
            .fetch_optional(&mut **tx)
            .await?;
            match existing {
                Some(work) => work,
                None => {
                    let title = episode_title(episode, number);
                    let child =
                        NewChild { kind: "episode", index: Some(number), title: &title, date: None, year: None };
                    let work = insert_child(tx, context, show, season, language, &child, seq, now).await?;
                    set_number(tx, work, "aired", Some(number_of_season), number).await?;
                    work
                }
            }
        };
        if !found.contains(&work) {
            found.push(work);
        }
    }
    Ok(found)
}

/// An episode's title until its show is matched: its name's for its first
/// number, else "Episode n" (the raw state of the mockup).
fn episode_title(episode: &EpisodeGuess, number: i64) -> String {
    match (&episode.title, episode.numbers.first()) {
        (Some(title), Some(&first)) if first == number => title.clone(),
        _ => format!("Episode {number}"),
    }
}

/// `show`'s season `number`, found or made.
pub(crate) async fn season_for(
    tx: &mut Transaction<'static, Sqlite>,
    context: &Context,
    show: Uuid,
    number: i64,
    language: &str,
    seq: i64,
    now: i64,
) -> Result<Uuid, CatalogError> {
    let existing = sqlx::query_scalar!(
        r#"SELECT id AS "id!: Uuid" FROM works WHERE parent_id = ?1 AND kind = 'season' AND "index" = ?2
           ORDER BY id LIMIT 1"#,
        show,
        number
    )
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(season) = existing {
        return Ok(season);
    }
    let title = season_title(number);
    let child = NewChild { kind: "season", index: Some(number), title: &title, date: None, year: None };
    insert_child(tx, context, show, show, language, &child, seq, now).await
}

/// A season's name before its show is matched: "Specials" for season 0.
pub fn season_title(number: i64) -> String {
    if number == 0 { "Specials".to_owned() } else { format!("Season {number}") }
}

/// A season or episode to make.
pub(crate) struct NewChild<'a> {
    pub kind: &'static str,
    pub index: Option<i64>,
    pub title: &'a str,
    pub date: Option<&'a str>,
    pub year: Option<i64>,
}

/// Makes a child of `parent` under `show`, unidentified, with its show's
/// age (labels.rs: children go by their show's).
#[allow(clippy::too_many_arguments, reason = "one transaction's state, passed down")]
pub(crate) async fn insert_child(
    tx: &mut Transaction<'static, Sqlite>,
    context: &Context,
    show: Uuid,
    parent: Uuid,
    language: &str,
    child: &NewChild<'_>,
    seq: i64,
    now: i64,
) -> Result<Uuid, CatalogError> {
    let id = context.new_id();
    let sort = sort_title(child.title);
    sqlx::query!(
        r#"INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, "index", date, year, origin,
                              field_sources, min_age, added, seq)
           VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'unidentified', '{"title":"generated"}',
                   (SELECT min_age FROM works WHERE id = ?4), ?11, ?12)"#,
        id,
        child.kind,
        parent,
        show,
        language,
        child.title,
        sort,
        child.index,
        child.date,
        child.year,
        now,
        seq
    )
    .execute(&mut **tx)
    .await?;
    Ok(id)
}

/// Sets `work`'s number in `order`.
pub(crate) async fn set_number(
    tx: &mut Transaction<'static, Sqlite>,
    work: Uuid,
    order: &str,
    season: Option<i64>,
    number: i64,
) -> Result<(), CatalogError> {
    #[allow(clippy::cast_precision_loss, reason = "episode numbers are small")]
    let number = number as f64;
    sqlx::query!(
        r#"INSERT INTO episode_numbers (work_id, "order", season, number) VALUES (?1, ?2, ?3, ?4)
           ON CONFLICT (work_id, "order") DO UPDATE SET season = excluded.season, number = excluded.number"#,
        work,
        order,
        season,
        number
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Gives `show` the ids `guess` names that no other show has.
async fn add_show_ids(tx: &mut Transaction<'static, Sqlite>, show: Uuid, guess: &Guess) -> Result<(), CatalogError> {
    for (provider, value) in &guess.ids {
        // Not one of a provider the show has another of (a folder's name
        // the owner's match put right).
        sqlx::query!(
            "INSERT INTO work_ids (provider, kind, value, work_id)
             SELECT ?1, 'show', ?2, ?3
             WHERE NOT EXISTS (SELECT 1 FROM work_ids WHERE work_id = ?3 AND provider = ?1 AND value <> ?2)
             ON CONFLICT DO NOTHING",
            provider,
            value,
            show
        )
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// Whether the owner matched `show` by hand.
pub(crate) async fn owners_show(tx: &mut Transaction<'static, Sqlite>, show: Uuid) -> Result<bool, CatalogError> {
    Ok(sqlx::query_scalar!(r#"SELECT match_by_owner AS "m!: bool" FROM works WHERE id = ?1"#, show)
        .fetch_optional(&mut **tx)
        .await?
        .unwrap_or(false))
}

/// Whether `show` has an id of a provider `guess` names another of: they
/// are two shows, however alike their names (scanning.md#names).
async fn ids_clash(tx: &mut Transaction<'static, Sqlite>, show: Uuid, guess: &Guess) -> Result<bool, CatalogError> {
    if guess.ids.is_empty() {
        return Ok(false);
    }
    let theirs = sqlx::query!("SELECT provider, value FROM work_ids WHERE work_id = ?1 AND kind = 'show'", show)
        .fetch_all(&mut **tx)
        .await?;
    Ok(guess.ids.iter().any(|(provider, value)| theirs.iter().any(|t| t.provider == *provider && t.value != *value)))
}

/// `text` for a LIKE pattern with `\` as its escape.
fn like_escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The episode in `show` at `episode`'s place (its season's number and
/// its own, else its date, else its title), found or made: where a copy
/// moving from one show to another goes.
#[allow(clippy::too_many_arguments, reason = "one transaction's state, passed down")]
pub(crate) async fn episode_like(
    tx: &mut Transaction<'static, Sqlite>,
    context: &Context,
    library: &Library,
    show: Uuid,
    episode: Uuid,
    guess: &Guess,
    seq: i64,
    now: i64,
) -> Result<Uuid, CatalogError> {
    let row = sqlx::query!(
        r#"SELECT e."index" AS "index?: i64", s."index" AS "season?: i64", e.date, e.title
           FROM works e LEFT JOIN works s ON s.id = e.parent_id WHERE e.id = ?1"#,
        episode
    )
    .fetch_one(&mut **tx)
    .await?;
    let place = EpisodeGuess {
        season: row.season,
        numbers: row.index.into_iter().collect(),
        date: if row.index.is_none() { row.date } else { None },
        title: Some(row.title),
        ..EpisodeGuess::default()
    };
    let found = episodes_in(tx, context, library, show, guess, &place, seq, now).await?;
    found.first().copied().ok_or(CatalogError::Db(sqlx::Error::RowNotFound))
}

/// Whether a file's name still says episode `work`: its season's number
/// and its own, its date or its absolute number, in a show the name
/// doesn't say is another (by its ids, or other files in its folder;
/// `first` is the file's own, left out).
pub(crate) async fn names_episode(
    tx: &mut Transaction<'static, Sqlite>,
    library: &Library,
    first: Uuid,
    work: Uuid,
    guess: &Guess,
    episode: &EpisodeGuess,
) -> Result<bool, CatalogError> {
    let Some(row) = sqlx::query!(
        r#"SELECT e.root_id AS "show!: Uuid", e."index" AS "index?: i64", s."index" AS "season?: i64", e.date,
                  (SELECT CAST(n.number AS INTEGER) FROM episode_numbers n
                   WHERE n.work_id = e.id AND n."order" = 'absolute') AS "absolute?: i64"
           FROM works e LEFT JOIN works s ON s.id = e.parent_id WHERE e.id = ?1 AND e.kind = 'episode'"#,
        work
    )
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(false);
    };
    let numbered = if let Some(date) = &episode.date {
        row.date.as_deref() == Some(date.as_str())
    } else if let Some(&number) = episode.numbers.first() {
        if episode.absolute {
            row.absolute == Some(number)
        } else {
            row.index == Some(number) && row.season == Some(episode.season.unwrap_or(1))
        }
    } else {
        false
    };
    if !numbered {
        return Ok(false);
    }
    // A show the owner matched by hand keeps its episodes, whatever ids
    // their folder's name gives.
    if owners_show(tx, row.show).await? {
        return Ok(true);
    }
    // Ids that are another show's name it.
    for (provider, value) in &guess.ids {
        let found = sqlx::query_scalar!(
            r#"SELECT work_id AS "w!: Uuid" FROM work_ids WHERE provider = ?1 AND kind = 'show' AND value = ?2"#,
            provider,
            value
        )
        .fetch_optional(&mut **tx)
        .await?;
        if let Some(show) = found {
            return Ok(show == row.show);
        }
    }
    // Moved to another show's folder, it's that show's; in a folder its
    // own show has files in too, it stays.
    let shows = folder_shows(tx, library, episode, Some(first)).await?;
    if shows.is_empty() || shows.contains(&row.show) {
        return Ok(true);
    }
    for show in shows {
        if !ids_clash(tx, show, guess).await? || owners_show(tx, show).await? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Keeps the copies of a double episode's other episodes beside `copy`,
/// the first's (catalog.md#copies): each its own copy with the same files,
/// which names `copy` as the one it follows. Copies for episodes the name
/// no longer gives go. Returns every work whose copies changed.
pub(crate) async fn follow_copy(
    tx: &mut Transaction<'static, Sqlite>,
    context: &Context,
    copy: Uuid,
    others: &[Uuid],
    seq: i64,
    now: i64,
) -> Result<Vec<Uuid>, CatalogError> {
    let mut changed = sqlx::query_scalar!(r#"SELECT work_id AS "w!: Uuid" FROM copies WHERE part_of = ?1"#, copy)
        .fetch_all(&mut **tx)
        .await?;
    let main = sqlx::query!(r#"SELECT work_id AS "work!: Uuid", edition, edition_key FROM copies WHERE id = ?1"#, copy)
        .fetch_one(&mut **tx)
        .await?;
    let others: Vec<Uuid> = others.iter().copied().filter(|w| *w != main.work).collect();
    let others_json = crate::ids_json(&others);
    let left = sqlx::query!(
        "DELETE FROM copies WHERE part_of = ?1 AND work_id NOT IN (SELECT unhex(value) FROM json_each(?2))",
        copy,
        others_json
    )
    .execute(&mut **tx)
    .await?;
    if left.rows_affected() > 0 {
        // An episode out of the file may be what hid the rest of it, which
        // no trigger sees.
        sqlx::query!("DELETE FROM show_watch WHERE show_id = (SELECT root_id FROM works WHERE id = ?1)", main.work)
            .execute(&mut **tx)
            .await?;
    }
    for &work in &others {
        let existing = sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM copies WHERE part_of = ?1 AND work_id = ?2 LIMIT 1"#,
            copy,
            work
        )
        .fetch_optional(&mut **tx)
        .await?;
        let follower = match existing {
            Some(id) => id,
            None => {
                let id = context.new_id();
                sqlx::query!(
                    "INSERT INTO copies (id, work_id, edition, edition_key, origin, added, seq, part_of)
                     VALUES (?1, ?2, ?3, ?4, 'scanned', ?5, ?6, ?7)",
                    id,
                    work,
                    main.edition,
                    main.edition_key,
                    now,
                    seq,
                    copy
                )
                .execute(&mut **tx)
                .await?;
                id
            }
        };
        sqlx::query!("DELETE FROM copy_parts WHERE copy_id = ?1", follower).execute(&mut **tx).await?;
        sqlx::query!(
            "INSERT INTO copy_parts (copy_id, position, file_id, start, \"end\")
             SELECT ?1, position, file_id, start, \"end\" FROM copy_parts WHERE copy_id = ?2",
            follower,
            copy
        )
        .execute(&mut **tx)
        .await?;
        sqlx::query!(
            "UPDATE copies SET seq = ?2, duration = (SELECT duration FROM copies WHERE id = ?3) WHERE id = ?1",
            follower,
            seq,
            copy
        )
        .execute(&mut **tx)
        .await?;
        changed.push(work);
    }
    changed.sort_unstable();
    changed.dedup();
    Ok(changed)
}

/// Before `from` merges into `into` (matched.rs): `from`'s children go to
/// `into`, each merging into a child of `into` of its kind and number, else
/// moving there whole (its availability rows with it).
pub(crate) async fn merge_children(
    tx: &mut Transaction<'static, Sqlite>,
    from: Uuid,
    into: Uuid,
    seq: i64,
    now: i64,
) -> Result<(), CatalogError> {
    let into_root = sqlx::query_scalar!(r#"SELECT root_id AS "r!: Uuid" FROM works WHERE id = ?1"#, into)
        .fetch_one(&mut **tx)
        .await?;
    let children = sqlx::query!(
        r#"SELECT id AS "id!: Uuid", kind, "index" AS "index?: i64" FROM works WHERE parent_id = ?1 ORDER BY id"#,
        from
    )
    .fetch_all(&mut **tx)
    .await?;
    for child in children {
        let twin = match child.index {
            Some(index) => {
                sqlx::query_scalar!(
                    r#"SELECT id AS "id!: Uuid" FROM works WHERE parent_id = ?1 AND kind = ?2 AND "index" = ?3
                       ORDER BY id LIMIT 1"#,
                    into,
                    child.kind,
                    index
                )
                .fetch_optional(&mut **tx)
                .await?
            }
            None => None,
        };
        match twin {
            Some(twin) => Box::pin(crate::matched::merge(tx, child.id, twin, seq, now)).await?,
            None => reparent(tx, child.id, into, into_root, seq, now).await?,
        }
    }
    Ok(())
}

/// Moves `work`, with its children, under `parent` in the tree of `root`.
pub(crate) async fn reparent(
    tx: &mut Transaction<'static, Sqlite>,
    work: Uuid,
    parent: Uuid,
    root: Uuid,
    seq: i64,
    now: i64,
) -> Result<(), CatalogError> {
    crate::follows::moving(tx, work, root, now).await?;
    // A child takes its new show's age, as its age limits read it.
    sqlx::query!(
        "UPDATE works SET parent_id = ?2, root_id = ?3, seq = ?4, min_age = (SELECT min_age FROM works WHERE id = ?3)
         WHERE id = ?1",
        work,
        parent,
        root,
        seq
    )
    .execute(&mut **tx)
    .await?;
    sqlx::query!(
        "UPDATE works SET root_id = ?2, seq = ?3, min_age = (SELECT min_age FROM works WHERE id = ?2) WHERE parent_id = ?1",
        work,
        root,
        seq
    )
    .execute(&mut **tx)
    .await?;
    sqlx::query!("UPDATE library_works SET parent_id = ?2, root_id = ?3 WHERE work_id = ?1", work, parent, root)
        .execute(&mut **tx)
        .await?;
    sqlx::query!(
        "UPDATE library_works SET root_id = ?2 WHERE work_id IN (SELECT id FROM works WHERE parent_id = ?1)",
        work,
        root
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Brings a show's or season's rows in `library_works` up to date with its
/// episodes': in each library, how many of its episodes have copies there,
/// how many of them play now, and when its newest came
/// (catalog.md#availability-and-wants).
pub(crate) async fn tree_availability(
    tx: &mut Transaction<'static, Sqlite>,
    work: Uuid,
    now: i64,
) -> Result<(), CatalogError> {
    let rows = sqlx::query!(
        r#"SELECT lw.library_id AS "library!: Uuid", COUNT(*) AS "copies!: i64",
                  SUM(CASE WHEN lw.reachable > 0 THEN 1 ELSE 0 END) AS "reachable!: i64", MAX(lw.added) AS "added?: i64"
           FROM library_works lw JOIN works e ON e.id = lw.work_id
           WHERE e.kind = 'episode' AND (e.parent_id = ?1 OR e.root_id = ?1) AND lw.copies > 0
           GROUP BY lw.library_id"#,
        work
    )
    .fetch_all(&mut **tx)
    .await?;
    for row in &rows {
        sqlx::query!(
            "INSERT INTO library_works (library_id, work_id, parent_id, root_id, kind, copies, reachable, added)
             SELECT ?1, id, parent_id, root_id, kind, ?3, ?4, ?5 FROM works WHERE id = ?2
             ON CONFLICT (library_id, work_id) DO UPDATE SET
                 parent_id = excluded.parent_id, root_id = excluded.root_id,
                 copies = excluded.copies, reachable = excluded.reachable, added = excluded.added",
            row.library,
            work,
            row.copies,
            row.reachable,
            row.added
        )
        .execute(&mut **tx)
        .await?;
    }
    crate::scanned::stamp_added(tx, work).await?;
    let here: Vec<Uuid> = rows.iter().map(|r| r.library).collect();
    let libraries = crate::ids_json(&here);
    // A show a request puts in a library stays there (requested.rs).
    sqlx::query!(
        "DELETE FROM library_works WHERE work_id = ?1 AND library_id NOT IN (SELECT unhex(value) FROM json_each(?2))
           AND library_id NOT IN (SELECT library_id FROM requests WHERE work_id = ?1)",
        work,
        libraries
    )
    .execute(&mut **tx)
    .await?;
    crate::scanned::none_left(tx, work, &here).await?;
    let gone = if rows.is_empty() { Some(now) } else { None };
    sqlx::query!(
        "UPDATE works SET copies_gone = CASE WHEN ?2 IS NULL THEN NULL ELSE coalesce(copies_gone, ?2) END,
             added = coalesce(added, ?3)
         WHERE id = ?1",
        work,
        gone,
        now
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// A season a provider lists, with its episodes, to write.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SeasonFound {
    pub number: i64,
    pub metadata: Metadata,
    pub episodes: Vec<EpisodeFound>,
}

/// An episode a provider lists, to write.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EpisodeFound {
    /// Its number in its season.
    pub number: i64,
    /// Its number counted from the show's first episode, specials aside.
    pub absolute: Option<i64>,
    pub metadata: Metadata,
}

/// What a provider says of a show beyond its [`Metadata`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShowFacts {
    /// `continuing`, `ended` or `canceled`.
    pub status: Option<String>,
}

/// A matched show whose episodes the provider is to be asked for again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShowToFill {
    pub id: Uuid,
    pub ids: Vec<(String, String)>,
    pub revision: i64,
}

/// The most episodes [`Catalog::write_seasons`] writes in one transaction.
pub const EPISODES_PER_WRITE: usize = 200;

/// The language of `show` while it's a provider's show; `None` once it
/// isn't (changed or gone).
async fn provider_show(tx: &mut Transaction<'static, Sqlite>, show: Uuid) -> Result<Option<String>, CatalogError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT language FROM works WHERE id = ?1 AND kind = 'show' AND origin = 'provider'"#,
        show
    )
    .fetch_optional(&mut **tx)
    .await?)
}

impl Catalog {
    /// Writes a matched show's seasons and episodes as `provider` lists
    /// them (catalog.md#kinds, #show-orders): each season and episode
    /// found by its number or made, so the show lists those not here
    /// yet; an episode a file numbered absolutely, or by its date, moves to
    /// its season and number (merging into the one there); seasons the
    /// provider doesn't list that have no episodes left go. The show takes
    /// its status, and the aired order where it has none. Nothing is
    /// written when the show isn't a provider's (it changed or went
    /// meanwhile). It's written [`EPISODES_PER_WRITE`] episodes at a time,
    /// so a long daily show doesn't hold the database for one large write:
    /// a show that stops being a provider's between them is left there,
    /// `false`; one cut short is written again as a fill finds its episodes
    /// with files still unidentified, or at its next refresh. Another match,
    /// chosen by hand, writes its seasons with the show, in one write
    /// ([`Catalog::rematch_show`]).
    pub async fn write_seasons(
        &self,
        show: Uuid,
        provider: &str,
        facts: &ShowFacts,
        seasons: &[SeasonFound],
    ) -> Result<bool, CatalogError> {
        let tx = self.db.write().await?;
        let (tx, written) = self.seasons_in(tx, show, provider, facts, seasons, false).await?;
        tx.commit().await?;
        Ok(written)
    }

    /// Makes `work` the show `provider` says it is, and writes its seasons
    /// and episodes, all in one write, so a failure leaves the show as it
    /// was rather than matched with the seasons of its match before: another
    /// match, chosen by hand, as [`Catalog::write_metadata`] writes one with
    /// `rematch`. A show merged into the one already chosen gives that one
    /// the seasons. The seasons' and episodes' fields take the new values
    /// even where the provider has none, and their ids from the match
    /// before go. Nothing is written unless the show is matched or merged.
    pub async fn rematch_show(
        &self,
        work: Uuid,
        revision: i64,
        provider: &str,
        found: &Metadata,
        facts: &ShowFacts,
        seasons: &[SeasonFound],
    ) -> Result<Written, CatalogError> {
        let tx = self.db.write().await?;
        let (tx, written) = self.rematch_in(tx, work, revision, provider, found, Some((facts, seasons))).await?;
        if matches!(written, Written::Matched | Written::Merged { .. }) {
            tx.commit().await?;
            self.told_my_list_moves().await;
        }
        Ok(written)
    }

    /// The writes that match `work` again, over the match before, in `tx`,
    /// given back: a movie's, or a show's with its `seasons`. The caller
    /// commits them only once it's matched or merged (kept apart, it took
    /// the work's ids before it found the other), then calls
    /// [`Catalog::told_my_list_moves`].
    pub async fn rematch_in(
        &self,
        mut tx: Transaction<'static, Sqlite>,
        work: Uuid,
        revision: i64,
        provider: &str,
        found: &Metadata,
        seasons: Option<(&ShowFacts, &[SeasonFound])>,
    ) -> Result<(Transaction<'static, Sqlite>, Written), CatalogError> {
        let written = self.metadata_in(&mut tx, work, revision, provider, found, true).await?;
        let target = match written {
            Written::Matched => work,
            Written::Merged { into } => into,
            Written::KeptApart | Written::Stale => return Ok((tx, written)),
        };
        if let Some((facts, seasons)) = seasons {
            (tx, _) = self.seasons_in(tx, target, provider, facts, seasons, true).await?;
        }
        Ok((tx, written))
    }

    /// [`Catalog::write_seasons`]'s writes, in `tx`, given back with whether
    /// the show was a provider's to write; with `replace`, all in `tx` and
    /// over the match before, otherwise committed a few episodes at a time,
    /// the last of them left to the caller.
    #[allow(clippy::too_many_arguments, reason = "one transaction's state, passed down")]
    async fn seasons_in(
        &self,
        mut tx: Transaction<'static, Sqlite>,
        show: Uuid,
        provider: &str,
        facts: &ShowFacts,
        seasons: &[SeasonFound],
        replace: bool,
    ) -> Result<(Transaction<'static, Sqlite>, bool), CatalogError> {
        let now = self.context.now_ms();
        let Some(language) = provider_show(&mut tx, show).await? else {
            return Ok((tx, false));
        };
        let mut seq = next_seq(&mut tx).await?;
        // One that has ended says so once it's listed whole, so a request for
        // it isn't let go before what it still wants is; one going on, at once.
        sqlx::query!(
            "UPDATE works SET status = CASE WHEN ?2 IN ('ended', 'canceled') THEN status ELSE ?2 END,
                 episode_order = coalesce(episode_order, 'aired'), seq = ?3 WHERE id = ?1",
            show,
            facts.status,
            seq
        )
        .execute(&mut *tx)
        .await?;
        if replace {
            sqlx::query!(
                "DELETE FROM work_ids WHERE kind IN ('season', 'episode')
                     AND work_id IN (SELECT id FROM works WHERE root_id = ?1)",
                show
            )
            .execute(&mut *tx)
            .await?;
        }
        let per_write = if replace { usize::MAX } else { EPISODES_PER_WRITE };
        let mut touched: Vec<Uuid> = Vec::new();
        let mut written = 0;
        for season in seasons {
            let mut work = season_for(&mut tx, &self.context, show, season.number, &language, seq, now).await?;
            apply(&mut tx, &self.context, work, "season", provider, &season.metadata, replace, seq, now).await?;
            for episode in &season.episodes {
                if written == per_write {
                    tx.commit().await?;
                    tx = self.db.write().await?;
                    if provider_show(&mut tx, show).await?.is_none() {
                        return Ok((tx, false));
                    }
                    seq = next_seq(&mut tx).await?;
                    written = 0;
                    // Found again, made again if a merge meanwhile took it.
                    work = season_for(&mut tx, &self.context, show, season.number, &language, seq, now).await?;
                    apply(&mut tx, &self.context, work, "season", provider, &season.metadata, replace, seq, now)
                        .await?;
                }
                let episode_work = self.episode_at(&mut tx, show, work, episode, &language, seq, now).await?;
                apply(&mut tx, &self.context, episode_work, "episode", provider, &episode.metadata, replace, seq, now)
                    .await?;
                set_number(&mut tx, episode_work, "aired", Some(season.number), episode.number).await?;
                if let Some(absolute) = episode.absolute {
                    set_number(&mut tx, episode_work, "absolute", None, absolute).await?;
                }
                crate::scanned::episode_availability(&mut tx, episode_work, now).await?;
                touched.push(episode_work);
                written += 1;
            }
        }
        // Episodes the provider doesn't list with nothing here (no copy,
        // nobody's place or history in them) go: those a show merged in
        // brought from its own provider's listing.
        let kept = crate::ids_json(&touched);
        let unlisted = sqlx::query_scalar!(
            r#"SELECT e.id AS "id!: Uuid" FROM works e
               WHERE e.root_id = ?1 AND e.kind = 'episode'
                 AND e.id NOT IN (SELECT unhex(value) FROM json_each(?2))
                 AND NOT EXISTS (SELECT 1 FROM copies c WHERE c.work_id = e.id)
                 AND NOT EXISTS (SELECT 1 FROM work_states st WHERE st.work_id = e.id)
                 AND NOT EXISTS (SELECT 1 FROM progress p WHERE p.work_id = e.id)
                 AND NOT EXISTS (SELECT 1 FROM history h WHERE h.work_id = e.id)
                 AND NOT EXISTS (SELECT 1 FROM wants w WHERE w.work_id = e.id AND w.state NOT IN ('met', 'missed'))"#,
            show,
            kept
        )
        .fetch_all(&mut *tx)
        .await?;
        for episode in unlisted {
            sqlx::query!("DELETE FROM library_works WHERE work_id = ?1", episode).execute(&mut *tx).await?;
            sqlx::query!("DELETE FROM works WHERE id = ?1", episode).execute(&mut *tx).await?;
        }
        // Seasons made for files (an absolute number's, a date's) the
        // provider doesn't list, now empty, go.
        let listed = Value::from(seasons.iter().map(|s| s.number).collect::<Vec<_>>()).to_string();
        let empty = sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM works s WHERE s.parent_id = ?1 AND s.kind = 'season'
                 AND s."index" NOT IN (SELECT value FROM json_each(?2))
                 AND NOT EXISTS (SELECT 1 FROM works e WHERE e.parent_id = s.id)"#,
            show,
            listed
        )
        .fetch_all(&mut *tx)
        .await?;
        for season in empty {
            sqlx::query!("DELETE FROM works WHERE id = ?1", season).execute(&mut *tx).await?;
        }
        // Each season's rows and the show's once, each episode's having
        // been written with it.
        let seasons = sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM works WHERE parent_id = ?1 AND kind = 'season'"#,
            show
        )
        .fetch_all(&mut *tx)
        .await?;
        for season in seasons {
            tree_availability(&mut tx, season, now).await?;
        }
        tree_availability(&mut tx, show, now).await?;
        crate::local::local_artwork(&mut tx, &self.context, show).await?;
        sqlx::query!("UPDATE works SET status = ?2, seq = ?3 WHERE id = ?1", show, facts.status, seq)
            .execute(&mut *tx)
            .await?;
        Ok((tx, true))
    }

    /// The episode of `show` the provider lists as `episode` of `season`:
    /// the one there, found or made; one numbered
    /// absolutely or dated by a file moves there, or merges into it.
    #[allow(clippy::too_many_arguments, reason = "one transaction's state, passed down")]
    async fn episode_at(
        &self,
        tx: &mut Transaction<'static, Sqlite>,
        show: Uuid,
        season: Uuid,
        episode: &EpisodeFound,
        language: &str,
        seq: i64,
        now: i64,
    ) -> Result<Uuid, CatalogError> {
        let there = sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM works WHERE parent_id = ?1 AND kind = 'episode' AND "index" = ?2
               ORDER BY id LIMIT 1"#,
            season,
            episode.number
        )
        .fetch_optional(&mut **tx)
        .await?;
        // A file's episode not yet in its place: by its absolute number,
        // else its air date.
        let date = episode.metadata.date.as_deref();
        let placed = sqlx::query_scalar!(
            r#"SELECT e.id AS "id!: Uuid" FROM works e
               WHERE e.root_id = ?1 AND e.kind = 'episode' AND e."index" IS NULL
                 AND ((?2 IS NOT NULL AND EXISTS (SELECT 1 FROM episode_numbers n WHERE n.work_id = e.id
                                                  AND n."order" = 'absolute' AND n.number = ?2))
                      OR (?3 IS NOT NULL AND e.date = ?3))
               ORDER BY e.id"#,
            show,
            episode.absolute,
            date
        )
        .fetch_all(&mut **tx)
        .await?;
        let mut work = there;
        for local in placed {
            match work {
                Some(into) => crate::matched::merge(tx, local, into, seq, now).await?,
                None => {
                    reparent(tx, local, season, show, seq, now).await?;
                    sqlx::query!(r#"UPDATE works SET "index" = ?2 WHERE id = ?1"#, local, episode.number)
                        .execute(&mut **tx)
                        .await?;
                    work = Some(local);
                }
            }
        }
        match work {
            Some(work) => Ok(work),
            None => {
                let title = episode.metadata.title.clone();
                let child = NewChild { kind: "episode", index: Some(episode.number), title: &title, date, year: None };
                insert_child(tx, &self.context, show, season, language, &child, seq, now).await
            }
        }
    }

    /// `show` was asked for and the provider had nothing to say: not asked
    /// again until a file brings another episode, or it's refreshed.
    pub async fn show_filled(&self, show: Uuid) -> Result<(), CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        sqlx::query!("UPDATE works SET refreshed = ?2 WHERE id = ?1", show, now).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Matched shows in `library` with an episode a file brought, not yet
    /// identified, since the provider was last asked: they're asked for
    /// again. In the order of their ids, after `after`.
    pub async fn shows_to_fill(
        &self,
        library: Uuid,
        after: Option<Uuid>,
        limit: u32,
    ) -> Result<Vec<ShowToFill>, CatalogError> {
        let limit = i64::from(limit);
        let mut read = self.db.read().begin().await?;
        let rows = sqlx::query!(
            r#"SELECT s.id AS "id!: Uuid", s.revision
               FROM works s
               WHERE s.kind = 'show' AND s.origin = 'provider' AND s.refresh_locked = 0
                 AND EXISTS (SELECT 1 FROM library_works lw JOIN works e ON e.id = lw.work_id
                             WHERE lw.library_id = ?1 AND lw.root_id = s.id AND e.kind = 'episode'
                               AND e.origin = 'unidentified' AND lw.copies > 0
                               -- When its file here came, not when it was
                               -- added to the library (moving in may set that earlier).
                               AND COALESCE((SELECT MAX(c.added) FROM copies c JOIN copy_parts p ON p.copy_id = c.id
                                             JOIN files f ON f.id = p.file_id JOIN locations l ON l.id = f.location_id
                                             WHERE c.work_id = e.id AND l.library_id = ?1), 0)
                                   >= COALESCE(s.refreshed, 0))
                 AND (?2 IS NULL OR s.id > ?2)
               ORDER BY s.id LIMIT ?3"#,
            library,
            after,
            limit
        )
        .fetch_all(&mut *read)
        .await?;
        let mut shows = Vec::with_capacity(rows.len());
        for row in rows {
            let ids = crate::matched::ids_of(&mut read, row.id).await?;
            shows.push(ShowToFill { id: row.id, ids, revision: row.revision });
        }
        Ok(shows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn season_folders() {
        assert_eq!(season_folder("Season 00"), Some(0));
        assert_eq!(season_folder("season_12"), Some(12));
        assert_eq!(season_folder("Series 2"), Some(2));
        assert_eq!(season_folder("Staffel-3"), Some(3));
        assert_eq!(season_folder("S03"), Some(3));
        assert_eq!(season_folder(" Specials "), Some(0));
        assert_eq!(season_folder("Season 12345"), None);
        assert_eq!(season_folder("Seasonal"), None);
        assert_eq!(season_folder("Season"), None);
        assert_eq!(season_folder("Torchwood"), None);
        assert_eq!(season_folder("S"), None);
    }

    #[test]
    fn like_patterns_escape_their_wildcards() {
        assert_eq!(like_escaped("100%_done\\x"), "100\\%\\_done\\\\x");
    }

    #[test]
    fn seasons_are_named_until_matched() {
        assert_eq!(season_title(0), "Specials");
        assert_eq!(season_title(3), "Season 3");
    }
}
