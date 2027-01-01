//! Telling which of a search's candidates a work is
//! ([scanning.md](../../../specs/scanning.md#identifying)): titles compared
//! after folding case, accents, letters also written with plain ones (ø),
//! punctuation and articles, and years the same or one off.
//!
//! Matches are taken as Plex's are: whenever the best candidate has the
//! same title and a year at most one off ([`TAKE_AT`]), even when another
//! scores as well. A candidate [`AHEAD_BY`] ahead of the next is a sure
//! match; otherwise it's a close call, taken and listed for the owner to
//! check ([`Decision::Close`]), with what settled it and the runners-up.
//! Candidates with the same top score are told apart, in order, by the
//! copy's runtime (within 10 % of the candidate's, where both are known),
//! then, with a year, by the spelling the name has (its accents, and
//! letters such as ø), then TMDB's vote count,
//! then its popularity, then its own order.
//!
//! Without a year, remakes and namesakes ("Dune" 1984 and 2021) can't be
//! told apart by the name: the only one with the same title is taken, and
//! namesakes wait in Needs a match unless the runtime singles one out, or
//! one has a clear lead in votes ([`CLEAR_LEAD`]).
//!
//! The title counts for more than the year, as it does in Plex: with a
//! year, when none can be taken by the rules above but candidates have
//! the same title, one of them is taken all the same, always as a close
//! call ([`Settled`] says how): the one whose runtime is near the copy's,
//! then the one whose year is nearest, then by accents, votes, popularity and
//! the provider's order. One more than [`YEARS_OFF_AT_MOST`] off, or without a
//! year, is taken only when its runtime agrees: a remake from another
//! decade isn't taken by the name alone. One whose runtime is known not to
//! agree isn't taken by its title alone at all.

use metadata_api::MovieCandidate;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// A title that's the same once folded.
const SAME_TITLE: i64 = 60;
/// The most a title that isn't the same scores: by how many words it shares.
const LIKE_TITLE: i64 = 40;
const SAME_YEAR: i64 = 30;
/// Release dates differ by country.
const YEAR_OFF_BY_ONE: i64 = 20;
const OTHER_YEAR: i64 = -40;
/// What a candidate must score to be taken: the same title and a year at
/// most one off.
pub const TAKE_AT: i64 = SAME_TITLE + YEAR_OFF_BY_ONE;
/// How far ahead of the next it must be to be a sure match; nearer, it's
/// taken as a close call.
pub const AHEAD_BY: i64 = 15;
/// How near the copy's duration must be to a candidate's runtime, as a
/// share of the runtime, for the runtime to count.
pub const RUNTIME_WITHIN: f64 = 0.10;
/// Without a year, how many times the next one's votes a namesake must
/// have to be taken by them, and at least [`CLEAR_LEAD_VOTES`].
pub const CLEAR_LEAD: u32 = 10;
pub const CLEAR_LEAD_VOTES: u32 = 100;
/// How many years off the file name's a candidate of the same title may
/// be, to be taken by its title alone without its runtime agreeing.
pub const YEARS_OFF_AT_MOST: u32 = 5;
/// The most a candidate scores: the same title and year.
pub const BEST: i64 = SAME_TITLE + SAME_YEAR;

/// A candidate and its score, with why it scored so.
#[derive(Debug, Clone, PartialEq)]
pub struct Scored<'a> {
    pub candidate: &'a MovieCandidate,
    pub score: i64,
    pub reasons: Vec<Reason>,
}

/// Why a candidate scored as it did, signal by signal, for Needs a match
/// (scanning.md#needs-a-match).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// The title is the same, once folded.
    TitleSame,
    /// Some of the title's words are the same.
    TitlePartly,
    /// None of the title's words are.
    TitleDifferent,
    YearSame,
    /// One year off: release dates differ by country.
    YearOneOff,
    /// More years off than that.
    YearOff(u32),
    /// The file's name or the candidate has no year.
    YearUnknown,
}

impl Reason {
    /// Its name in the catalog and the API: `title_same`, `year_off`…
    pub fn name(self) -> &'static str {
        match self {
            Self::TitleSame => "title_same",
            Self::TitlePartly => "title_partly",
            Self::TitleDifferent => "title_different",
            Self::YearSame => "year_same",
            Self::YearOneOff => "year_one_off",
            Self::YearOff(_) => "year_off",
            Self::YearUnknown => "year_unknown",
        }
    }

    /// Whether it counts for the candidate.
    pub fn good(self) -> bool {
        matches!(self, Self::TitleSame | Self::YearSame | Self::YearOneOff)
    }

    /// How many years off, where that's what it says.
    pub fn years_off(self) -> Option<u32> {
        match self {
            Self::YearOff(years) => Some(years),
            Self::YearOneOff => Some(1),
            _ => None,
        }
    }
}

/// A score as a share of [`BEST`]: 0 to 100.
pub fn percent(points: i64) -> u8 {
    u8::try_from((points.max(0) * 100 / BEST).min(100)).unwrap_or(100)
}

/// How `candidate` scores as the work titled `title`, of `year`, and why.
pub fn explain(title: &str, year: Option<i32>, candidate: &MovieCandidate) -> (i64, Vec<Reason>) {
    score(&Wanted::new(title), year, candidate)
}

/// What settled a close call (scanning.md#needs-a-match).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settled {
    /// It scored best, but not [`AHEAD_BY`] ahead of the next.
    Score,
    /// Taken by its title alone, the only one with it (and a year near
    /// enough, or a runtime that agrees).
    Title,
    /// Of those that scored best, only its runtime is near the copy's.
    Runtime,
    /// Taken by its title alone: of those with it, its year is nearest the
    /// file name's.
    Year,
    /// Of those, only it is spelled as the file's name is, with its accents
    /// and letters such as ø.
    Accents,
    /// Of those, it has the most votes on the provider.
    Votes,
    /// Of those, it's the most popular on the provider.
    Popularity,
    /// Of those, the provider put it first.
    Order,
}

impl Settled {
    /// Whether it's settled without the copy's runtime by what the runtime
    /// comes before: accents, votes, popularity, the provider's order, or,
    /// taken by the title alone, the year. Known, the runtime could have settled it
    /// otherwise.
    pub fn without_runtime(self) -> bool {
        matches!(self, Self::Year | Self::Accents | Self::Votes | Self::Popularity | Self::Order)
    }

    /// Its name in the catalog and the API: `score`, `title`, `runtime`,
    /// `year`, `accents`, `votes`, `popularity` or `order`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Score => "score",
            Self::Title => "title",
            Self::Runtime => "runtime",
            Self::Year => "year",
            Self::Accents => "accents",
            Self::Votes => "votes",
            Self::Popularity => "popularity",
            Self::Order => "order",
        }
    }
}

/// A match taken without a clear lead: what settled it, and the others
/// that came near.
#[derive(Debug, Clone, PartialEq)]
pub struct CloseCall<'a> {
    pub settled: Settled,
    /// Those within [`AHEAD_BY`] of the one taken, best first; taken by its
    /// title alone, the others with the title, nearest year first.
    pub runners_up: Vec<Scored<'a>>,
}

/// `candidate` scored for a work titled `title`, of `year`, with why.
pub fn explained<'a>(title: &str, year: Option<i32>, candidate: &'a MovieCandidate) -> Scored<'a> {
    let (score, reasons) = explain(title, year, candidate);
    Scored { candidate, score, reasons }
}

/// What the candidates say.
#[derive(Debug, Clone, PartialEq)]
pub enum Decision<'a> {
    /// This one, without doubt.
    Take(&'a MovieCandidate),
    /// This one, but others came near: taken, and listed to check.
    Close(&'a MovieCandidate, CloseCall<'a>),
    /// None can be taken: the candidates, best first.
    Unsure(Vec<Scored<'a>>),
}

/// What's known of the copy besides its name, for telling candidates that
/// score alike apart.
#[derive(Debug, Clone, Copy, Default)]
pub struct Known<'a> {
    /// Its copies' durations, in milliseconds, where they've been probed.
    pub durations: &'a [i64],
}

/// Which of `candidates` a work titled `title`, of `year`, is; `runtime`
/// gives a candidate's runtime in minutes, by its id, where it's known.
///
/// With a year, the best is taken when it has the same title and a year at
/// most one off; without one, when it's the only one with the same title,
/// or the runtime or a clear lead in votes singles it out among those that
/// have it. Taken [`AHEAD_BY`] ahead of the next it's sure; otherwise a
/// close call. With a year and none taken so, one with the same title is
/// taken by it alone ([`by_title`]), always as a close call.
pub fn decide<'a>(
    title: &str,
    year: Option<i32>,
    candidates: &'a [MovieCandidate],
    copy: Known<'_>,
    runtime: &dyn Fn(&str) -> Option<u32>,
) -> Decision<'a> {
    let scored = scored(title, year, candidates);
    let best = scored.first().map_or(i64::MIN, |s| s.score);
    let next = scored.get(1).map_or(i64::MIN, |s| s.score);
    let can_take = match year {
        Some(_) => best >= TAKE_AT,
        None => best >= SAME_TITLE,
    };
    let Some(first) = scored.first().filter(|_| can_take) else {
        return match year.and_then(|year| by_title(title, &scored, year, copy, runtime)) {
            Some((taken, call)) => Decision::Close(taken, call),
            None => Decision::Unsure(scored),
        };
    };
    if best.saturating_sub(next) >= AHEAD_BY {
        return Decision::Take(first.candidate);
    }
    let tied: Vec<&Scored<'a>> = scored.iter().filter(|s| s.score == best).collect();
    let settled = match tied.as_slice() {
        [only] => Some((only.candidate, Settled::Score)),
        _ => {
            let pool = tied.iter().map(|s| s.candidate).collect();
            break_tie(title, pool, year.is_some(), None, copy, runtime)
        }
    };
    match settled {
        Some((taken, settled)) => {
            let runners_up = scored
                .iter()
                .filter(|s| s.candidate.id != taken.id && best.saturating_sub(s.score) < AHEAD_BY)
                .cloned()
                .collect();
            Decision::Close(taken, CloseCall { settled, runners_up })
        }
        None => Decision::Unsure(scored),
    }
}

/// The candidates whose runtimes would tell apart those that score best
/// for a work titled `title`, of `year`, nearest first: none when there's
/// no tie to break. With a year and none that can be taken, those with the
/// same title, when the runtime could change which one is taken by it.
pub fn tied<'a>(title: &str, year: Option<i32>, candidates: &'a [MovieCandidate]) -> Vec<&'a MovieCandidate> {
    let scored = scored(title, year, candidates);
    let best = scored.first().map_or(i64::MIN, |s| s.score);
    let can_take = match year {
        Some(_) => best >= TAKE_AT,
        None => best >= SAME_TITLE,
    };
    if !can_take {
        let Some(year) = year else { return Vec::new() };
        let mut same: Vec<&'a MovieCandidate> = same_title(&scored).map(|s| s.candidate).collect();
        // Those only their runtime could take first, since only so many
        // runtimes are asked for; then the nearest.
        same.sort_by_key(|c| {
            let off = years_off(c, year).unwrap_or(u32::MAX);
            (off <= YEARS_OFF_AT_MOST, off)
        });
        let far = same.iter().any(|c| years_off(c, year).is_none_or(|off| off > YEARS_OFF_AT_MOST));
        return if same.len() > 1 || far { same } else { Vec::new() };
    }
    let tied: Vec<&'a MovieCandidate> = scored.iter().filter(|s| s.score == best).map(|s| s.candidate).collect();
    if tied.len() > 1 { tied } else { Vec::new() }
}

/// Those of `scored` with the same title, once folded.
fn same_title<'s, 'a>(scored: &'s [Scored<'a>]) -> impl Iterator<Item = &'s Scored<'a>> {
    scored.iter().filter(|s| s.reasons.contains(&Reason::TitleSame))
}

/// How many years off `year` the candidate is, where it has one.
fn years_off(candidate: &MovieCandidate, year: i32) -> Option<u32> {
    candidate.year.map(|theirs| theirs.abs_diff(year))
}

/// Whether the candidate's runtime is near one of the copy's durations:
/// `None` where either isn't known.
fn runtime_agrees(candidate: &MovieCandidate, copy: Known<'_>, runtime: &dyn Fn(&str) -> Option<u32>) -> Option<bool> {
    if copy.durations.is_empty() {
        return None;
    }
    runtime(&candidate.id).map(|minutes| copy.durations.iter().any(|ms| runtime_near(*ms, minutes)))
}

/// Which candidates a runtime that disagrees with the copy's rules out, as
/// [`decide`] goes: among those that scored best, only when another of them
/// agrees (when none does, they all go on to the votes); with a year and
/// none taken by its score, those with the same title, taken by it alone
/// ([`by_title`]), always. Others weren't told apart by their runtimes, so
/// one known for them rules nothing out. Only one whose runtime is known
/// not to agree is ruled out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuledOut(Vec<String>);

impl RuledOut {
    /// For a work titled `title`, of `year`, among `candidates`; `agrees`
    /// says whether a candidate's runtime is near the copy's, where both
    /// are known.
    pub fn of(
        title: &str,
        year: Option<i32>,
        candidates: &[MovieCandidate],
        agrees: &dyn Fn(&MovieCandidate) -> Option<bool>,
    ) -> Self {
        let scored = scored(title, year, candidates);
        let best = scored.first().map_or(i64::MIN, |s| s.score);
        let pool: Vec<&MovieCandidate> = if year.is_some() && best < TAKE_AT {
            same_title(&scored).map(|s| s.candidate).collect()
        } else {
            let tied: Vec<&MovieCandidate> = scored.iter().filter(|s| s.score == best).map(|s| s.candidate).collect();
            if tied.iter().any(|c| agrees(c) == Some(true)) { tied } else { Vec::new() }
        };
        Self(pool.into_iter().filter(|c| agrees(c) == Some(false)).map(|c| c.id.clone()).collect())
    }

    /// Whether the candidate of id `id` was ruled out.
    pub fn rules_out(&self, id: &str) -> bool {
        self.0.iter().any(|out| out == id)
    }
}

/// With a year, when none of `scored` can be taken by its score: one with
/// the same title, taken by it alone (scanning.md#identifying), and the
/// others with it as the runners-up. One more than [`YEARS_OFF_AT_MOST`]
/// years off, or without a year, is taken only when its runtime agrees.
fn by_title<'a>(
    title: &str,
    scored: &[Scored<'a>],
    year: i32,
    copy: Known<'_>,
    runtime: &dyn Fn(&str) -> Option<u32>,
) -> Option<(&'a MovieCandidate, CloseCall<'a>)> {
    let mut same: Vec<&Scored<'a>> = same_title(scored).collect();
    // Near enough, or its runtime agrees; never one whose runtime is known
    // not to.
    let agrees = |c: &MovieCandidate| runtime_agrees(c, copy, runtime);
    let mut pool: Vec<&'a MovieCandidate> = same
        .iter()
        .map(|s| s.candidate)
        .filter(|c| match agrees(c) {
            Some(agrees) => agrees,
            None => years_off(c, year).is_some_and(|off| off <= YEARS_OFF_AT_MOST),
        })
        .collect();
    // One whose runtime agrees comes before those whose isn't known.
    if pool.iter().any(|c| agrees(c) == Some(true)) {
        pool.retain(|c| agrees(c) == Some(true));
    }
    let (taken, settled) = match pool.as_slice() {
        [] => return None,
        [only] if agrees(only) == Some(true) => (*only, Settled::Runtime),
        [only] if same.len() == 1 => (*only, Settled::Title),
        // The others of the title are further off, or their runtimes don't
        // agree: its year is nearest of those that could be taken.
        [only] => (*only, Settled::Year),
        _ => break_tie(title, pool, true, Some(year), copy, runtime)?,
    };
    same.sort_by_key(|s| years_off(s.candidate, year).unwrap_or(u32::MAX));
    let runners_up = same.into_iter().filter(|s| s.candidate.id != taken.id).cloned().collect();
    Some((taken, CloseCall { settled, runners_up }))
}

/// Which of `pool` (best first, in the provider's order) to take: by the
/// runtime, then (taking by the title alone) the year nearest `nearest`,
/// then the accents of `title`, then votes, then popularity, then the
/// provider's order. Without a year
/// (`sure_enough` false), only the runtime or a clear lead in votes
/// settles it.
fn break_tie<'a>(
    title: &str,
    mut pool: Vec<&'a MovieCandidate>,
    sure_enough: bool,
    nearest: Option<i32>,
    copy: Known<'_>,
    runtime: &dyn Fn(&str) -> Option<u32>,
) -> Option<(&'a MovieCandidate, Settled)> {
    if !copy.durations.is_empty() {
        // Near, far, or not known: one near and none unknown settles it;
        // those near (and unknown) go on to the votes.
        let near = |c: &MovieCandidate| runtime_agrees(c, copy, runtime);
        if pool.iter().any(|c| near(c) == Some(true)) {
            pool.retain(|c| near(c) != Some(false));
            if let [only] = pool.as_slice() {
                return Some((only, Settled::Runtime));
            }
        }
    }
    if let Some(year) = nearest {
        let off = |c: &MovieCandidate| years_off(c, year).unwrap_or(u32::MAX);
        let least = pool.iter().map(|c| off(c)).min().unwrap_or(u32::MAX);
        pool.retain(|c| off(c) == least);
        if let [only] = pool.as_slice() {
            return Some((only, Settled::Year));
        }
    }
    let wanted = Wanted::new(title);
    if sure_enough && pool.iter().any(|c| wanted.has_accents(c)) {
        pool.retain(|c| wanted.has_accents(c));
        if let [only] = pool.as_slice() {
            return Some((only, Settled::Accents));
        }
    }
    let votes = |c: &MovieCandidate| c.votes;
    let mut by_votes = pool.clone();
    by_votes.sort_by_key(|c| std::cmp::Reverse(votes(c)));
    if let [most, then, ..] = by_votes.as_slice() {
        let lead = if sure_enough {
            votes(most) > votes(then)
        } else {
            votes(most) >= CLEAR_LEAD_VOTES && votes(most) >= votes(then).saturating_mul(CLEAR_LEAD)
        };
        if lead {
            return Some((most, Settled::Votes));
        }
    }
    if !sure_enough {
        return None;
    }
    // Those with the most votes go on.
    let most = by_votes.first().map_or(0, |c| votes(c));
    pool.retain(|c| votes(c) == most);
    let mut by_popularity = pool.clone();
    by_popularity.sort_by(|a, b| b.popularity.total_cmp(&a.popularity));
    if let [first, then, ..] = by_popularity.as_slice()
        && first.popularity > then.popularity
    {
        return Some((first, Settled::Popularity));
    }
    // Those most popular go on, in the provider's order.
    let most = by_popularity.first().map_or(0.0, |c| c.popularity);
    pool.retain(|c| c.popularity.total_cmp(&most).is_eq());
    pool.first().map(|first| (*first, Settled::Order))
}

/// Whether a copy `ms` long is within [`RUNTIME_WITHIN`] of a runtime of
/// `minutes`.
pub fn runtime_near(ms: i64, minutes: u32) -> bool {
    if minutes == 0 || ms <= 0 {
        return false;
    }
    #[allow(clippy::cast_precision_loss, reason = "durations are far below 2^52")]
    let (copy, runtime) = (ms as f64 / 60_000.0, f64::from(minutes));
    (copy - runtime).abs() <= runtime * RUNTIME_WITHIN
}

/// `candidates` scored for a work titled `title`, of `year`, with why:
/// best first; of equal scores, those with the title's accents, then in the
/// provider's own order.
pub fn scored<'a>(title: &str, year: Option<i32>, candidates: &'a [MovieCandidate]) -> Vec<Scored<'a>> {
    let wanted = Wanted::new(title);
    let mut scored: Vec<Scored<'a>> = candidates
        .iter()
        .map(|candidate| {
            let (score, reasons) = score(&wanted, year, candidate);
            Scored { candidate, score, reasons }
        })
        .collect();
    scored.sort_by_key(|s| std::cmp::Reverse((s.score, wanted.has_accents(s.candidate))));
    scored
}

/// A work's title, folded once to be compared with each candidate's.
struct Wanted {
    title: String,
    /// The title with its accents and letters such as ø, where it has any. One
    /// without says nothing of them, as file names often leave them out.
    accented: Option<String>,
}

impl Wanted {
    fn new(title: &str) -> Self {
        let (title, accented) = (fold(title), folded(title, false));
        Self { accented: (accented.replace('I', "i") != title).then_some(accented), title }
    }

    /// Whether `candidate` has this very title, accents too: a namesake
    /// without them comes after it.
    fn has_accents(&self, candidate: &MovieCandidate) -> bool {
        self.accented
            .as_ref()
            .is_some_and(|ours| titles(candidate).any(|theirs| catalog::same_but_case(ours, &folded(theirs, false))))
    }
}

/// The titles `candidate` goes by.
fn titles(candidate: &MovieCandidate) -> impl Iterator<Item = &str> {
    std::iter::once(candidate.title.as_str()).chain(candidate.original_title.as_deref())
}

fn score(wanted: &Wanted, year: Option<i32>, candidate: &MovieCandidate) -> (i64, Vec<Reason>) {
    let title = titles(candidate)
        .map(|theirs| {
            let title = fold(theirs);
            if !wanted.title.is_empty() && title == wanted.title {
                SAME_TITLE
            } else {
                // Words in common (each word of theirs counted once), as
                // a share of both titles' words: never as much as the
                // same title.
                let ours: Vec<&str> = wanted.title.split(' ').filter(|w| !w.is_empty()).collect();
                let mut theirs: Vec<&str> = title.split(' ').filter(|w| !w.is_empty()).collect();
                let all = ours.len() + theirs.len();
                let mut shared: usize = 0;
                for word in &ours {
                    if let Some(at) = theirs.iter().position(|w| w == word) {
                        theirs.swap_remove(at);
                        shared += 1;
                    }
                }
                if all == 0 {
                    0
                } else {
                    let like = i64::try_from(shared * 2).unwrap_or(0) * LIKE_TITLE / i64::try_from(all).unwrap_or(1);
                    like.min(LIKE_TITLE)
                }
            }
        })
        .max()
        .unwrap_or(0);
    let title_reason = match title {
        SAME_TITLE => Reason::TitleSame,
        0 => Reason::TitleDifferent,
        _ => Reason::TitlePartly,
    };
    let (year, year_reason) = match (year, candidate.year) {
        (Some(ours), Some(theirs)) => match ours.abs_diff(theirs) {
            0 => (SAME_YEAR, Reason::YearSame),
            1 => (YEAR_OFF_BY_ONE, Reason::YearOneOff),
            off => (OTHER_YEAR, Reason::YearOff(off)),
        },
        _ => (0, Reason::YearUnknown),
    };
    (title + year, vec![title_reason, year_reason])
}

/// A title folded for comparing: lower case, without accents or
/// punctuation, letters also written with plain ones so ([`catalog::plain`]: "Kærlighed"
/// is "Kaerlighed"), `&` as "and", and without a leading article.
///
/// "ue" isn't read as ü, nor "oe" as ö: most are letters of their own ("Blue",
/// "Poem"). Pley reads neither.
pub fn fold(title: &str) -> String {
    folded(title, true)
}

/// Whether `c` is an accent: a mark Latin, Greek and Cyrillic letters take, one
/// that writers of Arabic, Hebrew and Indic scripts often leave out, or one that
/// only chooses how a character is drawn. Others make another letter or are its
/// vowel ("バリー" isn't "ハリー", nor "काला" "कला").
pub fn is_accent(c: char) -> bool {
    matches!(c,
        '\u{300}'..='\u{36F}' | '\u{483}'..='\u{489}' | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}'
        | '\u{20D0}'..='\u{20FF}' | '\u{2DE0}'..='\u{2DFF}' | '\u{A66F}'..='\u{A67D}' | '\u{A69E}'..='\u{A69F}'
        | '\u{FE00}'..='\u{FE0F}' | '\u{FE20}'..='\u{FE2F}' | '\u{E0100}'..='\u{E01EF}')
        || is_often_left_out(c)
}

/// Whether `c` is a mark that writers of its script often leave out: "ابو" is
/// "أبو", and "फिल्म" "फ़िल्म". By Unicode's names; the letters and punctuation
/// among them aren't marks (Hebrew's maqaf parts two words).
fn is_often_left_out(c: char) -> bool {
    // Arabic: vowels, the hamza and madda above or below a letter, the
    // superscript alef, and the signs of honorifics and of reciting the Quran.
    // Not the tones of Rohingya (U+08EA to U+08EF).
    matches!(c,
        '\u{610}'..='\u{61A}' | '\u{64B}'..='\u{65F}' | '\u{670}' | '\u{6D6}'..='\u{6DC}' | '\u{6DF}'..='\u{6E4}'
        | '\u{6E7}' | '\u{6E8}' | '\u{6EA}'..='\u{6ED}' | '\u{897}'..='\u{89F}' | '\u{8CA}'..='\u{8E1}'
        | '\u{8E3}'..='\u{8E9}' | '\u{8F0}'..='\u{8FF}' | '\u{10EFA}'..='\u{10EFF}')
        // Hebrew: cantillation marks and points.
        || matches!(c,
            '\u{591}'..='\u{5BD}' | '\u{5BF}' | '\u{5C1}' | '\u{5C2}' | '\u{5C4}' | '\u{5C5}' | '\u{5C7}' | '\u{FB1E}')
        // The nukta of Devanagari, Bengali, Gurmukhi, Gujarati (and its own
        // three), Odia, Telugu and Kannada.
        || matches!(c,
            '\u{93C}' | '\u{9BC}' | '\u{A3C}' | '\u{ABC}' | '\u{AFD}'..='\u{AFF}' | '\u{B3C}' | '\u{C3C}' | '\u{CBC}')
}

/// Whether `c` is only how a word is drawn: the joiner inside a Hindi word, which
/// can't be seen, and the line that stretches an Arabic one.
fn is_drawing(c: char) -> bool {
    matches!(c, '\u{200D}' | '\u{640}')
}

/// [`fold`], leaving accents and the letters it spells plainly where they
/// aren't `dropped`: to compare with [`catalog::same_but_case`], so I stays a
/// capital (ı's too, in Turkish).
fn folded(title: &str, dropped: bool) -> String {
    let mut plain = String::with_capacity(title.len());
    // Letters and the marks left are put together again: a Korean syllable is
    // one letter, and so is "バ".
    let kept = title.nfkd().filter(|c| !is_drawing(*c) && !(dropped && is_accent(*c)));
    // Capitals have one sigma, small letters another at a word's end.
    let small = |c: char| match c {
        'I' if !dropped => c,
        'ς' => 'σ',
        _ => c.to_lowercase().next().unwrap_or(c),
    };
    for c in kept.map(small).nfc() {
        match c {
            // An alef and its sign, which is often left out as a mark is.
            'ٱ' if dropped => plain.push('ا'),
            c if dropped && let Some(letters) = catalog::plain(c) => plain.push_str(letters),
            c if c.is_alphanumeric() || is_combining_mark(c) => plain.push(c),
            '&' => plain.push_str(" and "),
            _ => plain.push(' '),
        }
    }
    let mut words: Vec<&str> = plain.split(' ').filter(|w| !w.is_empty()).collect();
    if words.len() > 1 && matches!(words.first(), Some(&("the" | "a" | "an"))) {
        words.remove(0);
    }
    words.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn movie(id: &str, title: &str, year: Option<i32>) -> MovieCandidate {
        MovieCandidate {
            id: id.into(),
            title: title.into(),
            original_title: None,
            year,
            popularity: 0.0,
            votes: 0,
            poster: None,
        }
    }

    fn rated(id: &str, title: &str, year: Option<i32>, votes: u32, popularity: f64) -> MovieCandidate {
        MovieCandidate { votes, popularity, ..movie(id, title, year) }
    }

    fn decide<'a>(title: &str, year: Option<i32>, candidates: &'a [MovieCandidate]) -> Decision<'a> {
        super::decide(title, year, candidates, Known::default(), &|_| None)
    }

    fn taken<'a>(decision: &Decision<'a>) -> Option<&'a str> {
        match decision {
            Decision::Take(c) | Decision::Close(c, _) => Some(c.id.as_str()),
            Decision::Unsure(_) => None,
        }
    }

    /// What settled a close call, and its runners-up' ids.
    fn close<'a>(decision: &Decision<'a>) -> Option<(Settled, Vec<&'a str>)> {
        match decision {
            Decision::Close(_, call) => {
                Some((call.settled, call.runners_up.iter().map(|s| s.candidate.id.as_str()).collect()))
            }
            _ => None,
        }
    }

    #[test]
    fn titles_fold_case_accents_punctuation_and_articles() {
        assert_eq!(fold("The Matrix"), "matrix");
        assert_eq!(fold("Amélie"), "amelie");
        assert_eq!(fold("Léon: The Professional"), "leon the professional");
        assert_eq!(fold("Fast & Furious"), "fast and furious");
        assert_eq!(fold("Fast&Furious"), "fast and furious");
        assert_eq!(fold("Se7en"), "se7en");
        assert_eq!(fold("The"), "the");
        assert_eq!(fold("Wall·E"), "wall e");
        assert_eq!(fold("Οδυσσέας"), "οδυσσεασ");
        assert_eq!(fold("Чёрный"), "черныи");
        assert_eq!(fold("Tiếng Việt"), "tieng viet");
        assert_eq!(fold("I ❤\u{FE0F} Huckabees"), "i huckabees");
        assert_eq!(fold("기생충"), "기생충");
        assert_eq!(fold("हिन्दी मीडियम"), "हिन्दी मीडियम", "words stay whole");
    }

    /// The marks of scripts such as Japanese and Hindi make another letter, or
    /// are its vowel: titles that differ in them aren't the same.
    #[test]
    fn marks_that_are_not_accents_tell_titles_apart() {
        for (wanted, other) in [("ハリー", "バリー"), ("パパ", "ハハ"), ("काला", "कला"), ("दिल", "दल"), ("ป่า", "ปา")]
        {
            let candidates = [movie("1", other, Some(2001))];
            assert_eq!(taken(&decide(wanted, Some(2001), &candidates)), None, "{wanted} and {other}");
            assert_eq!(explain(wanted, None, &candidates[0]).1[0], Reason::TitleDifferent, "{wanted} and {other}");
            let both = [movie("1", other, Some(2001)), movie("2", wanted, Some(2001))];
            assert!(matches!(decide(wanted, Some(2001), &both), Decision::Take(c) if c.id == "2"), "{wanted}");
        }
        // Written with marks of their own, as a Mac's file names are, and in
        // half-width letters.
        for wanted in ["ハ\u{3099}リー", "ﾊﾞﾘｰ"] {
            let candidates = [movie("1", "バリー", Some(2001))];
            assert!(matches!(decide(wanted, Some(2001), &candidates), Decision::Take(_)), "{wanted}");
        }
    }

    /// The marks that Arabic, Hebrew and Indic names often leave out don't tell
    /// titles apart, but one that has those of the file's name comes first.
    #[test]
    fn marks_often_left_out_are_accents() {
        for (plain, marked) in [
            ("ابو شنب", "أبو شنب"),
            ("الاسلام", "الإسلام"),
            ("القران", "القرآن"),
            ("محمد", "مُحَمَّد"),
            ("الرحمن", "الرَّحْمٰن"),
            ("שלום", "שָׁלוֹם"),
            ("בראשית", "בְּרֵאשִׁ֖ית"),
            ("जमीन", "ज़मीन"),
            ("फिल्म", "फ़िल्म"),
            ("ਜਮੀਨ", "ਜ਼ਮੀਨ"),
        ] {
            for (wanted, title) in [(plain, marked), (marked, plain)] {
                let films = [movie("1", title, Some(2001))];
                assert!(matches!(decide(wanted, Some(2001), &films), Decision::Take(_)), "{wanted} is {title}");
            }
            let films = [rated("1", plain, Some(2001), 5000, 9.0), rated("2", marked, Some(2001), 10, 1.0)];
            let decision = decide(marked, Some(2001), &films);
            assert_eq!((taken(&decision), close(&decision).map(|c| c.0)), (Some("2"), Some(Settled::Accents)));
        }
        // Hebrew's hyphen parts words, as others do.
        assert_eq!(fold("תל־אביב"), "תל אביב");
        // Vowel signs, the virama and the nasal signs count, as do a tone of
        // Burmese and one of Rohingya.
        for (one, other) in
            [("क\u{94D}ल", "कल"), ("हंस", "हस"), ("हँस", "हंस"), ("က\u{1037}", "က"), ("\u{10D01}\u{8EA}", "\u{10D01}")]
        {
            assert_ne!(fold(one), fold(other), "{one} and {other}");
        }
    }

    /// A name with accents means the title that has them; one without may be
    /// either's, as file names leave them out.
    #[test]
    fn a_title_that_has_the_names_accents_comes_first() {
        let films = [rated("1", "Ran", Some(1985), 5000, 9.0), rated("2", "Rån", Some(1985), 10, 1.0)];
        let decision = decide("Rån", Some(1985), &films);
        assert_eq!((taken(&decision), close(&decision)), (Some("2"), Some((Settled::Accents, vec!["1"]))));
        assert!(Settled::Accents.without_runtime(), "decided again once the runtime is known");
        let decision = decide("Ran", Some(1985), &films);
        assert_eq!((taken(&decision), close(&decision)), (Some("1"), Some((Settled::Votes, vec!["2"]))));
        // So does the runtime, where it's known, and without a year accents
        // alone settle nothing.
        let runtimes = |id: &str| Some(if id == "1" { 162 } else { 90 });
        let known = Known { durations: &[162 * 60_000] };
        for year in [Some(1985), None] {
            let decision = super::decide("Rån", year, &films, known, &runtimes);
            assert_eq!((taken(&decision), close(&decision).map(|c| c.0)), (Some("1"), Some(Settled::Runtime)));
            assert_eq!(tied("Rån", year, &films).len(), 2, "their runtimes are asked for");
        }
        let few = [rated("1", "Ran", Some(1985), 50, 9.0), rated("2", "Rån", Some(2015), 10, 1.0)];
        assert_eq!(taken(&decide("Rån", None, &few)), None);
        assert_eq!(scored("Rån", None, &few)[0].candidate.id, "2", "listed first all the same");
        // The year counts for more.
        let years = [movie("1", "Ran", Some(1985)), movie("2", "Rån", Some(1986))];
        assert_eq!(taken(&decide("Rån", Some(1985), &years)), Some("1"));
        for (wanted, title) in
            [("Bjornstad", "Björnstad"), ("Björnstad", "Bjornstad"), ("Bjo\u{308}rnstad", "Björnstad")]
        {
            let films = [movie("1", title, Some(2020))];
            let (score, reasons) = explain(wanted, Some(2020), &films[0]);
            assert_eq!((percent(score), reasons[0]), (100, Reason::TitleSame), "{wanted}");
            assert!(matches!(decide(wanted, Some(2020), &films), Decision::Take(_)), "{wanted}");
        }
    }

    /// Other ways to write a title, however it's the file or the provider that
    /// has them.
    #[test]
    fn titles_match_their_other_spellings() {
        for (one, other) in [
            ("ΟΔΥΣΣΕΥΣ", "Οδυσσεύς"),
            ("Ο ΤΕΛΕΥΤΑΊΟΣ ΧΟΡΌΣ", "Ο τελευταίος χορός"),
            ("Kærlighed", "Kaerlighed"),
            ("KÆRLIGHED", "kaerlighed"),
            ("Smørrebrød", "Smorrebrod"),
            ("Straße", "STRASSE"),
            ("Miłość", "Milosc"),
            ("Sacré-Cœur", "Sacre Coeur"),
            ("Đorđe", "Dorde"),
            ("Kadın", "KADIN"),
            ("क\u{94D}\u{200D}या", "क\u{94D}या"),
            ("ٱلرسالة", "الرسالة"),
            ("الرســـالة", "الرسالة"),
        ] {
            for (wanted, title) in [(one, other), (other, one)] {
                let films = [movie("1", title, Some(2001))];
                assert!(matches!(decide(wanted, Some(2001), &films), Decision::Take(_)), "{wanted} is {title}");
            }
        }
        // Neither letters that only look alike nor two letters for one with
        // dots.
        for (one, other) in [("Für", "Fuer"), ("Björn", "Bjoern"), ("Þór", "Thor"), ("كتاب", "کتاب")] {
            assert_ne!(fold(one), fold(other), "{one} and {other}");
        }
    }

    /// Of two such titles, the one spelled as the name is comes first. One
    /// stretched or joined out of sight is the same spelling, as is a sigma in
    /// capitals.
    #[test]
    fn a_title_spelled_as_the_name_is_comes_first() {
        for (wanted, plain, same) in [
            ("Kærlighed", "Kaerlighed", "KÆRLIGHED"),
            ("Øst", "Ost", "øst"),
            ("Straße", "Strasse", "Straße"),
            ("ٱلرســالة", "الرسالة", "ٱلرسالة"),
            ("ΟΔΥΣΣΕΎΣ", "Οδυσσευς", "Οδυσσεύς"),
            ("IŞIK", "Isik", "Işık"),
            ("IŞIK BISIKLET", "Isik Bisiklet", "Işık Bisiklet"),
            ("İzmir", "Izmir", "İZMİR"),
            ("DİĞER", "Diger", "Diğer"),
        ] {
            let films = [rated("1", plain, Some(2001), 5000, 9.0), rated("2", same, Some(2001), 10, 1.0)];
            let decision = decide(wanted, Some(2001), &films);
            assert_eq!((taken(&decision), close(&decision)), (Some("2"), Some((Settled::Accents, vec!["1"]))));
            // A plain name may be either's.
            let decision = decide(plain, Some(2001), &films);
            assert_eq!((taken(&decision), close(&decision)), (Some("1"), Some((Settled::Votes, vec!["2"]))));
        }
    }

    #[test]
    fn remakes_are_told_apart_by_the_year() {
        let dune = [movie("841", "Dune", Some(1984)), movie("438631", "Dune", Some(2021))];
        assert_eq!(taken(&decide("Dune", Some(2021), &dune)), Some("438631"));
        assert_eq!(taken(&decide("Dune", Some(1984), &dune)), Some("841"));
        assert_eq!(taken(&decide("Dune", Some(1985), &dune)), Some("841"), "a year off by one");
        assert_eq!(taken(&decide("Dune", None, &dune)), None, "without a year, it waits");
        assert_eq!(taken(&decide("Dune", Some(2000), &dune)), None, "neither year");
    }

    #[test]
    fn a_clear_lead_is_sure() {
        let heat = [movie("949", "Heat", Some(1995)), movie("1", "Heat Wave", Some(1995))];
        let decision = decide("Heat", Some(1995), &heat);
        assert_eq!(taken(&decision), Some("949"));
        assert!(matches!(decision, Decision::Take(_)), "not a close call");
        assert!(matches!(decide("heat", None, &heat), Decision::Take(_)), "the only one of that title");
        assert_eq!(taken(&decide("Heat", Some(1995), &[])), None);
        let tora = [movie("4", "Tora", Some(1970))];
        assert_eq!(
            taken(&decide("Tora! Tora! Tora!", Some(1970), &tora)),
            None,
            "a word said thrice is still one word"
        );
        let unlike = [movie("3", "Something Else", Some(1995))];
        assert_eq!(taken(&decide("Heat", Some(1995), &unlike)), None, "a year alone isn't enough");
    }

    #[test]
    fn namesakes_of_the_same_year_are_taken_by_votes_as_a_close_call() {
        // Wish (2023): Disney's, and smaller films of the same title and year.
        let wish = [
            rated("1136496", "Wish", Some(2023), 3, 2.0),
            rated("1022796", "Wish", Some(2023), 2400, 90.0),
            rated("1257708", "Wish", Some(2023), 1, 0.6),
        ];
        let decision = decide("Wish", Some(2023), &wish);
        assert_eq!(taken(&decision), Some("1022796"));
        assert_eq!(close(&decision), Some((Settled::Votes, vec!["1136496", "1257708"])));
    }

    #[test]
    fn ties_go_on_to_popularity_then_the_providers_order() {
        let alike = [rated("1", "Twins", Some(1988), 5, 1.0), rated("2", "Twins", Some(1988), 5, 3.0)];
        // The order chooses only among the most popular.
        let three = [
            rated("1", "Twins", Some(1988), 5, 1.0),
            rated("2", "Twins", Some(1988), 5, 3.0),
            rated("3", "Twins", Some(1988), 5, 3.0),
        ];
        let decision = decide("Twins", Some(1988), &three);
        assert_eq!((taken(&decision), close(&decision).map(|c| c.0)), (Some("2"), Some(Settled::Order)));
        let decision = decide("Twins", Some(1988), &alike);
        assert_eq!((taken(&decision), close(&decision).map(|c| c.0)), (Some("2"), Some(Settled::Popularity)));
        let twins = [movie("1", "Twins", Some(1988)), movie("2", "Twins", Some(1988))];
        let decision = decide("Twins", Some(1988), &twins);
        assert_eq!((taken(&decision), close(&decision)), (Some("1"), Some((Settled::Order, vec!["2"]))));
    }

    #[test]
    fn the_runtime_breaks_a_tie_where_its_known() {
        let wish = [rated("1", "Wish", Some(2023), 2400, 90.0), rated("2", "Wish", Some(2023), 3, 1.0)];
        let runtimes = |id: &str| match id {
            "1" => Some(95),
            "2" => Some(42),
            _ => None,
        };
        // A 43-minute copy is the short one, whatever the votes say.
        let durations = [43 * 60_000];
        let decision = super::decide("Wish", Some(2023), &wish, Known { durations: &durations }, &runtimes);
        assert_eq!((taken(&decision), close(&decision).map(|c| c.0)), (Some("2"), Some(Settled::Runtime)));
        // Without the copy's duration, or the candidates', the votes say.
        let decision = super::decide("Wish", Some(2023), &wish, Known::default(), &runtimes);
        assert_eq!(close(&decision).map(|c| c.0), Some(Settled::Votes));
        let decision = super::decide("Wish", Some(2023), &wish, Known { durations: &durations }, &|_| None);
        assert_eq!(close(&decision).map(|c| c.0), Some(Settled::Votes));
        // One near and one not known isn't settled by the runtime.
        let partly = |id: &str| (id == "2").then_some(42);
        let decision = super::decide("Wish", Some(2023), &wish, Known { durations: &durations }, &partly);
        assert_eq!(close(&decision).map(|c| c.0), Some(Settled::Votes));
        // Without a year, the runtime settles namesakes too.
        let decision = super::decide("Wish", None, &wish, Known { durations: &durations }, &runtimes);
        assert_eq!((taken(&decision), close(&decision).map(|c| c.0)), (Some("2"), Some(Settled::Runtime)));
        assert!(runtime_near(100 * 60_000, 95) && !runtime_near(120 * 60_000, 95) && !runtime_near(0, 95));
    }

    #[test]
    fn a_namesake_without_a_year_waits_without_a_clear_lead() {
        let dune = [rated("841", "Dune", Some(1984), 3000, 20.0), rated("438631", "Dune", Some(2021), 12000, 80.0)];
        assert_eq!(taken(&decide("Dune", None, &dune)), None, "four times the votes isn't clear");
        let wish = [rated("1", "Wish", Some(2023), 2400, 90.0), rated("2", "Wish", Some(2019), 3, 1.0)];
        let decision = decide("Wish", None, &wish);
        assert_eq!((taken(&decision), close(&decision).map(|c| c.0)), (Some("1"), Some(Settled::Votes)));
        let few = [rated("1", "Wish", Some(2023), 50, 90.0), rated("2", "Wish", Some(2019), 0, 1.0)];
        assert_eq!(taken(&decide("Wish", None, &few)), None, "too few votes to be clear");
    }

    #[test]
    fn the_best_a_little_ahead_is_a_close_call() {
        // The same year, and a namesake a year off: 90 to 80.
        let near = [movie("1", "Wish", Some(2023)), movie("2", "Wish", Some(2022)), movie("3", "Wash", Some(2023))];
        let decision = decide("Wish", Some(2023), &near);
        assert_eq!((taken(&decision), close(&decision)), (Some("1"), Some((Settled::Score, vec!["2"]))));
        assert_eq!(Settled::Votes.name(), "votes");
    }

    #[test]
    fn ties_are_found_only_where_one_may_be_taken() {
        let wish = [movie("1", "Wish", Some(2023)), movie("2", "Wish", Some(2023)), movie("3", "Wish", Some(2000))];
        let ids = |found: Vec<&MovieCandidate>| found.into_iter().map(|c| c.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(tied("Wish", Some(2023), &wish)), ["1", "2"]);
        assert_eq!(ids(tied("Wish", Some(2010), &wish)), ["3", "1", "2"], "by the title alone, nearest first");
        let mixed = [movie("1", "Beast", Some(2024)), movie("2", "Beast", Some(2012)), movie("3", "Beast", Some(2023))];
        assert_eq!(ids(tied("Beast", Some(2026), &mixed)), ["2", "1", "3"], "those only a runtime could take first");
        assert!(tied("Wish", Some(2000), &wish).is_empty(), "one alone");
        let one = [movie("1", "Beast", Some(2024)), movie("2", "Beast Mode", Some(2026))];
        assert!(tied("Beast", Some(2026), &one).is_empty(), "the only one, near enough: the runtime can't change it");
        assert!(tied("Beast", None, &one).is_empty());
        let far = [movie("1", "Beast", Some(2010))];
        assert_eq!(ids(tied("Beast", Some(2026), &far)), ["1"], "far off: only its runtime would take it");
    }

    /// Beast (2026) against two films of the same title from 2024.
    fn beasts() -> [MovieCandidate; 3] {
        [
            rated("1", "The Beast", Some(2024), 40, 3.0),
            rated("2", "Beast", Some(2024), 900, 9.0),
            rated("3", "Beasts", Some(2026), 5000, 50.0),
        ]
    }

    #[test]
    fn the_title_alone_takes_one_a_few_years_off_whose_runtime_agrees() {
        let beasts = beasts();
        let runtimes = |id: &str| match id {
            "1" => Some(146),
            "2" => Some(93),
            _ => None,
        };
        let durations = [145 * 60_000];
        let decision = super::decide("Beast", Some(2026), &beasts, Known { durations: &durations }, &runtimes);
        assert_eq!((taken(&decision), close(&decision)), (Some("1"), Some((Settled::Runtime, vec!["2"]))));
    }

    #[test]
    fn the_title_alone_takes_the_nearest_year_then_the_votes() {
        let beasts = beasts();
        let decision = decide("Beast", Some(2026), &beasts);
        assert_eq!((taken(&decision), close(&decision)), (Some("2"), Some((Settled::Votes, vec!["1"]))));
        let Decision::Close(_, call) = &decision else { unreachable!() };
        assert_eq!(call.runners_up[0].reasons, [Reason::TitleSame, Reason::YearOff(2)]);
        let mut nearer = beasts.clone();
        nearer[0].year = Some(2023);
        nearer[1].year = Some(2022);
        let decision = decide("Beast", Some(2026), &nearer);
        assert_eq!((taken(&decision), close(&decision)), (Some("1"), Some((Settled::Year, vec!["2"]))));
        let decision = decide("Beast", Some(2026), &beasts[1..]);
        assert_eq!((taken(&decision), close(&decision)), (Some("2"), Some((Settled::Title, vec![]))));
    }

    #[test]
    fn the_title_alone_doesnt_take_one_far_off_unless_its_runtime_agrees() {
        let dune = [movie("841", "Dune", Some(1984)), movie("438631", "Dune", Some(2021))];
        assert_eq!(taken(&decide("Dune", Some(2000), &dune)), None, "16 and 21 years off");
        let runtimes = |id: &str| (id == "841").then_some(137);
        let durations = [136 * 60_000];
        let decision = super::decide("Dune", Some(2000), &dune, Known { durations: &durations }, &runtimes);
        assert_eq!((taken(&decision), close(&decision)), (Some("841"), Some((Settled::Runtime, vec!["438631"]))));
        let unknown = [movie("1", "Beast", None)];
        assert_eq!(taken(&decide("Beast", Some(2026), &unknown)), None, "no year of its own");
        let six = [movie("1", "Beast", Some(2020))];
        assert_eq!(taken(&decide("Beast", Some(2026), &six)), None);
        let five = [movie("1", "Beast", Some(2021))];
        assert_eq!(taken(&decide("Beast", Some(2026), &five)), Some("1"));
    }

    #[test]
    fn the_title_alone_heeds_runtimes_that_dont_agree() {
        // Probed at 145 minutes: Beast 2024 runs 93, Beast 2012 101.
        let beasts = [movie("1", "Beast", Some(2024)), movie("2", "Beast", Some(2012))];
        let durations = [145 * 60_000];
        let both = |id: &str| match id {
            "1" => Some(93),
            "2" => Some(101),
            _ => None,
        };
        let decision = super::decide("Beast", Some(2026), &beasts, Known { durations: &durations }, &both);
        assert_eq!(taken(&decision), None, "near enough, but its runtime says it isn't");
        // Without its runtime, the only one near enough, of two: the year.
        let decision = decide("Beast", Some(2026), &beasts);
        assert_eq!((taken(&decision), close(&decision)), (Some("1"), Some((Settled::Year, vec!["2"]))));
        // One whose runtime agrees comes before one whose isn't known.
        let three = [movie("1", "Beast", Some(2023)), movie("2", "Beast", Some(2024)), movie("3", "Beast", Some(2016))];
        let runtimes = |id: &str| match id {
            "2" => Some(93),
            "3" => Some(146),
            _ => None,
        };
        let decision = super::decide("Beast", Some(2026), &three, Known { durations: &durations }, &runtimes);
        assert_eq!((taken(&decision), close(&decision)), (Some("3"), Some((Settled::Runtime, vec!["2", "1"]))));
    }

    #[test]
    fn the_title_alone_takes_nothing_without_a_year() {
        let beasts = [rated("1", "The Beast", Some(2024), 200, 3.0), rated("2", "Beast", Some(2024), 900, 9.0)];
        assert_eq!(taken(&decide("Beast", None, &beasts)), None, "900 to 200 isn't a clear lead");
        let unlike = [movie("1", "Beasts of the Field", Some(2024))];
        assert_eq!(taken(&decide("Beast", Some(2026), &unlike)), None, "not the same title");
    }

    #[test]
    fn each_score_says_why() {
        let beast = movie("1", "Beast", Some(2022));
        assert_eq!(
            explain("Beast", Some(2026), &beast),
            (SAME_TITLE + OTHER_YEAR, vec![Reason::TitleSame, Reason::YearOff(4)])
        );
        assert_eq!(explain("The Beast", Some(2023), &beast).1, vec![Reason::TitleSame, Reason::YearOneOff]);
        assert_eq!(explain("Beast Mode", None, &beast).1, vec![Reason::TitlePartly, Reason::YearUnknown]);
        assert_eq!(explain("Heat", Some(2022), &beast).1, vec![Reason::TitleDifferent, Reason::YearSame]);
        assert!(Reason::YearOneOff.good() && !Reason::YearOff(4).good());
        assert_eq!(Reason::YearOff(4).years_off(), Some(4));
        assert_eq!(Reason::TitlePartly.name(), "title_partly");
    }

    #[test]
    fn the_original_title_counts_too() {
        let mut amelie = movie("194", "Amélie", Some(2001));
        amelie.original_title = Some("Le Fabuleux Destin d'Amélie Poulain".into());
        assert_eq!(taken(&decide("Le Fabuleux Destin d'Amelie Poulain", Some(2001), &[amelie])), Some("194"));
    }

    #[test]
    fn a_runtime_off_rules_a_candidate_out_only_where_decide_would() {
        let wish = [rated("1", "Wish", Some(2023), 2400, 4.0), rated("2", "Wish", Some(2023), 3, 5.0)];
        let agrees_with = |near: &'static str| move |c: &MovieCandidate| Some(c.id == near);
        // Tied at the top: off is ruled out when another agrees, not when
        // none does.
        let ruling = RuledOut::of("Wish", Some(2023), &wish, &agrees_with("2"));
        assert!(ruling.rules_out("1") && !ruling.rules_out("2"));
        let none = RuledOut::of("Wish", Some(2023), &wish, &|_| Some(false));
        assert!(!none.rules_out("1") && !none.rules_out("2"));
        // Taken by its title alone: off is always ruled out; unknown never.
        let beast = [rated("1", "Beast", Some(2024), 900, 9.0), rated("2", "Beast", Some(2016), 50, 1.0)];
        let by_title = RuledOut::of("Beast", Some(2026), &beast, &|_| Some(false));
        assert!(by_title.rules_out("1"));
        let unknown = RuledOut::of("Beast", Some(2026), &beast, &|_| None);
        assert!(!unknown.rules_out("1"));
    }

    #[test]
    fn only_those_told_apart_by_their_runtimes_are_ruled_out() {
        // A namesake a year off scores below the two tied at the top: its
        // runtime, known or not, took no part.
        let wish = [
            rated("1", "Wish", Some(2023), 2400, 4.0),
            rated("2", "Wish", Some(2023), 3, 5.0),
            rated("3", "Wish", Some(2022), 10, 1.0),
        ];
        let ruling = RuledOut::of("Wish", Some(2023), &wish, &|c| Some(c.id == "2"));
        assert!(ruling.rules_out("1"));
        assert!(!ruling.rules_out("3"));
        // With a year and none taken by its score, only the namesakes.
        let beast = [rated("1", "Beast", Some(2016), 900, 9.0), rated("2", "Beasts", Some(2026), 50, 1.0)];
        let by_title = RuledOut::of("Beast", Some(2026), &beast, &|_| Some(false));
        assert!(by_title.rules_out("1"));
        assert!(!by_title.rules_out("2"));
    }
}
