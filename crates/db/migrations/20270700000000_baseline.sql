-- The schema a new database starts from: every part's tables, indexes,
-- triggers and views, and the rows a new database needs. Made on
-- 2026-12-26, just before the first release, from the schema the
-- migrations before it built, which it replaced; later migrations build
-- on it, and it never changes.
--
-- Conventions, for this and every later migration:
--
-- - Ids are UUIDv7, 16 bytes (BLOB), made by `context`; never reused.
-- - Times are milliseconds since 1970-01-01 UTC (INTEGER); dates a work
--   carries (released, aired) are text, 'YYYY-MM-DD', as providers give them.
-- - Durations and positions are milliseconds.
-- - Booleans are INTEGER 0 or 1.
-- - Pictures are `blob:<sha256>` references into the blob store, never
--   paths (ops.md#the-data-folder).
-- - Kinds, roles, providers and states are text checked by the Rust code,
--   not CHECK constraints: SQLite changes a CHECK only by rebuilding its
--   table (Pley rebuilt `libraries` to add a kind).
-- - Foreign keys hold within a part. Ids of another part's rows (a
--   profile, a connection) are plain columns, and that part tells this one
--   when they go (overview.md#data: a part reads another's data only
--   through its interface).
-- - JSON (TEXT) holds only what's shown and never filtered, sorted or
--   joined on (`details`, `probe`); what listings use has columns or rows.
-- - `seq` is the catalog counter's value at a row's last change
--   (catalog.md#changes); people's data has its own per profile.


-- ==========================================================================
-- Catalog (catalog.md)
-- ==========================================================================

-- The catalog's change counter: one row.
CREATE TABLE catalog_seq (
    id    INTEGER PRIMARY KEY CHECK (id = 1),
    value INTEGER NOT NULL
);

INSERT INTO catalog_seq (id, value) VALUES (1, 0);

-- Libraries -----------------------------------------------------------------
CREATE TABLE libraries (
    id                BLOB PRIMARY KEY,
    name              TEXT NOT NULL,
    -- movies, shows, music, audiobooks, podcasts, videos
    kind              TEXT NOT NULL,
    -- The shared order (catalog.md#peoples-data, Library order).
    position          INTEGER NOT NULL,
    -- BCP 47 language and ISO 3166 country that metadata is fetched in.
    language          TEXT NOT NULL,
    country           TEXT NOT NULL,
    -- Everything else that's only read whole: providers, seek previews and
    -- markers on or off, `.strm` rules, TMDB collections on or off,
    -- automation's import target (catalog.md#libraries).
    settings          TEXT NOT NULL DEFAULT '{}',
    -- Where a library with no collections (music, audiobooks) puts its
    -- Recently Added on Home; NULL when it isn't there.
    home_position     INTEGER,
    -- Set while moving in from Plex brings its labels, so label rules
    -- don't let anything through before they're all there.
    labels_pending    INTEGER NOT NULL DEFAULT 0,
    created           INTEGER NOT NULL,
    seq               INTEGER NOT NULL,
    -- Whether a library's language and country follow the server's
    -- (catalog_defaults), taking the server's new one when it changes, or
    -- were set for it, and stay (catalog.md#libraries).
    language_follows INTEGER NOT NULL DEFAULT 0 CHECK (language_follows IN (0, 1)),
    country_follows INTEGER NOT NULL DEFAULT 0 CHECK (country_follows IN (0, 1)),
    -- The change number of the last removal from a library (catalog.md#changes):
    -- a movie, show, season or episode that left it or lost a copy there, or a
    -- collection of it deleted. What left isn't kept, so a client told what
    -- changed in a library since a number (a Jellyfin app's socket that fell
    -- behind) reads it again only when this is past that number. Written here, so
    -- every path that removes (a scan, a match, a show split, a library's location
    -- dropped, a collection deleted) counts.
    removed_seq INTEGER NOT NULL DEFAULT 0
);


-- A library's locations: a connection's Source (integrations), and a root
-- in it (sources.md#the-traits).
CREATE TABLE locations (
    id                BLOB PRIMARY KEY,
    library_id        BLOB NOT NULL REFERENCES libraries (id) ON DELETE CASCADE,
    connection_id     BLOB NOT NULL,
    root              TEXT NOT NULL,
    position          INTEGER NOT NULL,
    -- Whether its files can be read now (scanning.md#finding-changes),
    -- kept here because availability counts follow it.
    reachable         INTEGER NOT NULL DEFAULT 1,
    -- When a scan of the whole location last began (scanning.md#finding-changes):
    -- a watched location is walked again a day after, one that isn't after
    -- six hours.
    walked_at INTEGER,
    -- Since when a location has been offline, and when its last scan that
    -- read it to the end began, for Settings → Libraries and Home
    -- (scanning.md#progress). `offline_since` is NULL while it's online.
    -- `scanned_at` is NULL until a scan finishes: a location without one is
    -- having its first.
    offline_since INTEGER,
    scanned_at INTEGER,
    -- The folders in a location its last scan couldn't
    -- read, as a JSON array of paths (1,000 at most), so the next scan knows
    -- which have just become unreadable and records them as failures
    -- (scanning.md#scans). NULL until a scan has read the location.
    unreadable TEXT,
    -- Whether its last scan found so many files missing that it took none
    -- for gone (scanning.md#finding-changes): its missing files stay
    -- listed, as missing, until they're back, a scan finds few enough
    -- missing, or an administrator forgets them. While it's 0, a missing
    -- file's copy is hidden at once, as if it had gone, and is removed
    -- after a day.
    holding INTEGER NOT NULL DEFAULT 0,
    UNIQUE (library_id, connection_id, root)
);

CREATE INDEX locations_by_connection ON locations (connection_id);


-- Drives mounted inside a location (scanning.md#finding-changes): a scan
-- finds a folder on another file system than its parent's, and keeps which.
-- One folder has several when drives take turns at it.
CREATE TABLE location_drives (
    id                BLOB PRIMARY KEY,
    location_id       BLOB NOT NULL REFERENCES locations (id) ON DELETE CASCADE,
    -- The folder it's mounted at, from the location's root.
    path              TEXT NOT NULL,
    -- What tells it from another drive at the same folder (sources.md);
    -- NULL where its file system doesn't say.
    identity          TEXT,
    -- Whether the last scan found it there: a new file under its folder is
    -- on it.
    present           INTEGER NOT NULL
) WITHOUT ROWID;

CREATE INDEX location_drives_by_location ON location_drives (location_id, path);


-- Works ---------------------------------------------------------------------
CREATE TABLE works (
    id                BLOB PRIMARY KEY,
    -- movie, show, season, episode, artist, album, track, book, podcast,
    -- podcast_episode, video_group, video, extra (catalog.md#kinds)
    kind              TEXT NOT NULL,
    -- A parent goes only after its children: deleting one that still has
    -- children fails, as catalog.md#when-works-go keeps it while they're kept.
    parent_id         BLOB REFERENCES works (id),
    -- The top of its tree (the show, artist, podcast), itself for a top.
    root_id           BLOB NOT NULL REFERENCES works (id),
    -- The text below is in this language (a library's, or the owner's for
    -- their own works); other languages are in work_texts.
    language          TEXT NOT NULL,
    title             TEXT NOT NULL,
    sort_title        TEXT NOT NULL,
    original_title    TEXT,
    summary           TEXT,
    tagline           TEXT,
    date              TEXT,
    year              INTEGER,
    -- Its number in its parent: season, episode, track, podcast episode.
    "index"           INTEGER,
    disc              INTEGER,
    -- Expected, from metadata; a copy has its own.
    runtime           INTEGER,
    content_rating    TEXT,
    rating_country    TEXT,
    -- The age `content_rating` is for in `rating_country`, worked out once
    -- (ratings/), so age limits filter on a number; children take their
    -- show's. NULL when unknown.
    min_age           INTEGER,
    -- continuing, ended, canceled (shows and podcasts).
    status            TEXT,
    -- trailer, featurette, deleted_scene, behind_the_scenes, interview…
    extra_type        TEXT,
    -- A show's order: aired (default), dvd, absolute (catalog.md#show-orders).
    episode_order     TEXT,
    -- The providers' audience and critics' ratings, 0 to 10, for sorting,
    -- smart rules and Top Rated (at least 100 votes).
    audience_rating   REAL,
    audience_votes    INTEGER,
    critic_rating     REAL,
    -- provider, owners_own, unidentified
    origin            TEXT NOT NULL,
    -- Where each field's value came from, as {"title": "owner", ...}: owner
    -- (an edit or a lock), local, embedded, provider, generated
    -- (catalog.md#where-values-come-from). A field not named is provider's.
    field_sources     TEXT NOT NULL DEFAULT '{}',
    -- Jellyfin's NFO lockdata: no refresh from providers at all.
    refresh_locked    INTEGER NOT NULL DEFAULT 0,
    -- Shown only: provider-specific fields, long notes, where to watch.
    details           TEXT NOT NULL DEFAULT '{}',
    -- When the work first had a copy here.
    added             INTEGER,
    -- When metadata and credits were last fetched, for the refresh
    -- schedule that slows with age (catalog.md#refreshing).
    refreshed         INTEGER,
    credits_refreshed INTEGER,
    -- When its last copy went, for removing it 30 days later unless kept
    -- (catalog.md#when-works-go); NULL while it has copies.
    copies_gone       INTEGER,
    -- Raised by every change to its match or metadata, so a job's result is
    -- written only if nothing changed meanwhile (overview.md#work-and-the-scheduler).
    revision          INTEGER NOT NULL DEFAULT 0,
    seq               INTEGER NOT NULL,
    -- A show the owner matched by hand (Fix the match, a close call said
    -- right): its folders stay its whatever ids their names give. A movie's
    -- choice is kept on its copies; a show's copies are its episodes', which
    -- still move between episodes as their names say.
    match_by_owner INTEGER NOT NULL DEFAULT 0,
    -- When a work's related lists (work_related) were last asked for; NULL
    -- until they have been, which matching asks for (scanning.md#providers).
    related_fetched INTEGER
);

CREATE INDEX works_children ON works (parent_id, "index");

CREATE INDEX works_by_root ON works (root_id, kind);

CREATE INDEX works_by_title ON works (kind, sort_title);

CREATE INDEX works_by_added ON works (kind, added DESC);

CREATE INDEX works_by_date ON works (kind, date DESC);

CREATE INDEX works_by_rating ON works (kind, audience_rating DESC);

CREATE INDEX works_gone ON works (copies_gone) WHERE copies_gone IS NOT NULL;

CREATE INDEX works_by_seq ON works (seq);

-- Works whose credits are yet to be fetched.
CREATE INDEX works_without_credits ON works (id) WHERE origin = 'provider' AND credits_refreshed IS NULL;

-- A show's episodes by their air dates, for daily shows' files
-- (scanning.md#names) and for what airs next.
CREATE INDEX works_by_root_date ON works (root_id, date) WHERE kind = 'episode';

-- Movies and shows whose related lists are yet to be fetched.
CREATE INDEX works_without_related ON works (id)
WHERE origin = 'provider' AND related_fetched IS NULL AND kind IN ('movie', 'show');


-- Text in languages other than the work's own (catalog.md#languages).
CREATE TABLE work_texts (
    work_id           BLOB NOT NULL REFERENCES works (id) ON DELETE CASCADE,
    language          TEXT NOT NULL,
    title             TEXT,
    sort_title        TEXT,
    summary           TEXT,
    tagline           TEXT,
    fetched           INTEGER NOT NULL,
    PRIMARY KEY (work_id, language)
) WITHOUT ROWID;


-- Every provider id a work has: tmdb, tvdb, imdb, tvmaze, musicbrainz
-- (the release group for an album, the release's track for a track: a
-- recording is on many albums), isbn, asin (Audible's), openlibrary,
-- podcast_guid, itunes. One work per id and kind (catalog.md#identity-and-ids):
-- two works with the same are the same work, and matching merges them.
-- The kind keeps apart namespaces that overlap (TMDB's movies and shows,
-- TVDB's series and episodes).
CREATE TABLE work_ids (
    provider          TEXT NOT NULL,
    -- The work's kind.
    kind              TEXT NOT NULL,
    value             TEXT NOT NULL,
    work_id           BLOB NOT NULL REFERENCES works (id) ON DELETE CASCADE,
    PRIMARY KEY (provider, kind, value)
) WITHOUT ROWID;

CREATE INDEX work_ids_by_work ON work_ids (work_id);


-- Other titles a work is known by, for matching and search.
CREATE TABLE work_aliases (
    work_id           BLOB NOT NULL REFERENCES works (id) ON DELETE CASCADE,
    title             TEXT NOT NULL,
    -- '' when unknown.
    language          TEXT NOT NULL DEFAULT '',
    -- owner, local, embedded, provider; the highest when several give it.
    source            TEXT NOT NULL,
    PRIMARY KEY (work_id, title, language)
) WITHOUT ROWID;


-- What listings filter on that a work has several of: genre, label (the
-- owner's, compared without case), studio, network, country, language.
CREATE TABLE work_tags (
    work_id           BLOB NOT NULL REFERENCES works (id) ON DELETE CASCADE,
    kind              TEXT NOT NULL,
    value             TEXT NOT NULL COLLATE NOCASE,
    position          INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (work_id, kind, value)
) WITHOUT ROWID;

CREATE INDEX work_tags_by_value ON work_tags (kind, value, work_id);


-- An episode's numbers in each order the provider gives: aired, dvd,
-- absolute (catalog.md#show-orders).
CREATE TABLE episode_numbers (
    work_id           BLOB NOT NULL REFERENCES works (id) ON DELETE CASCADE,
    "order"           TEXT NOT NULL,
    season            INTEGER,
    number            REAL NOT NULL,
    PRIMARY KEY (work_id, "order")
) WITHOUT ROWID;


-- Pairs the owner keeps apart, though they match alike or share a
-- fingerprint (catalog.md#grouping-files-into-copies); the lower id first.
CREATE TABLE works_apart (
    work_a            BLOB NOT NULL REFERENCES works (id) ON DELETE CASCADE,
    work_b            BLOB NOT NULL REFERENCES works (id) ON DELETE CASCADE,
    PRIMARY KEY (work_a, work_b),
    CHECK (work_a < work_b)
) WITHOUT ROWID;

CREATE INDEX works_apart_b ON works_apart (work_b);


-- Pictures by kind: poster, backdrop, logo, thumb, banner, disc, square
-- (catalog.md#artwork). Each keeps its source, so the owner's choice and
-- a provider's never share a column.
CREATE TABLE artwork (
    id                BLOB PRIMARY KEY,
    work_id           BLOB REFERENCES works (id) ON DELETE CASCADE,
    box_set_id        BLOB REFERENCES box_sets (id) ON DELETE CASCADE,
    -- A box set's poster an administrator chose from one of its films:
    -- that film's poster, whatever it is now, shown to whoever may see the
    -- film. Nothing of its own is kept.
    film_id           BLOB REFERENCES works (id) ON DELETE CASCADE,
    kind              TEXT NOT NULL,
    -- owner, local, embedded, provider, generated
    source            TEXT NOT NULL,
    language          TEXT,
    -- The picture, once fetched; NULL until then.
    blob              TEXT,
    -- Where a provider's comes from, to fetch it when it's chosen.
    url               TEXT,
    width             INTEGER,
    height            INTEGER,
    -- The provider's own rank within its kind, best first.
    rank              INTEGER NOT NULL DEFAULT 0,
    -- The one shown for its kind.
    chosen            INTEGER NOT NULL DEFAULT 0,
    fetch_tries       INTEGER NOT NULL DEFAULT 0,
    fetch_retry_at    INTEGER,
    fetch_error       TEXT,
    fetch_tier        INTEGER NOT NULL DEFAULT 4,
    -- A logo's tone (catalog.md#artwork): `light` or `dark`, read once from
    -- its pixels when it's kept; NULL until then.
    tone TEXT CHECK (tone IN ('light', 'dark')),
    -- A provider's logo's language tier (0 the library's language, 1 the
    -- work's original language, 2 any) and its place in the provider's own
    -- order, from 0. `rank` is that order with light logos put first within
    -- a tier; NULL for every other picture.
    tier INTEGER,
    listed INTEGER,
    CHECK ((work_id IS NULL) != (box_set_id IS NULL)),
    CHECK (film_id IS NULL OR (box_set_id IS NOT NULL AND source = 'owner' AND blob IS NULL))
);

CREATE INDEX artwork_by_work ON artwork (work_id, kind, chosen DESC, rank);

CREATE INDEX artwork_to_fetch ON artwork (fetch_tier, id, fetch_retry_at)
WHERE chosen = 1 AND blob IS NULL AND url IS NOT NULL;

CREATE INDEX artwork_by_blob ON artwork (blob) WHERE blob IS NOT NULL;

CREATE INDEX artwork_to_take_over ON artwork (id) WHERE chosen = 1 AND source = 'provider' AND rank != 0;

CREATE INDEX artwork_by_provider_rank ON artwork (work_id, kind, rank, id) WHERE source = 'provider';

CREATE INDEX artwork_by_box_set ON artwork (box_set_id, kind, chosen DESC, rank) WHERE box_set_id IS NOT NULL;

CREATE INDEX artwork_by_film ON artwork (film_id) WHERE film_id IS NOT NULL;

-- Logos whose tone is yet to be read, by the artwork job.
CREATE INDEX artwork_toneless ON artwork (id) WHERE kind = 'logo' AND blob IS NOT NULL AND tone IS NULL;


-- Files and copies ----------------------------------------------------------

-- A media file in a location, as its Source reported it.
CREATE TABLE files (
    id                BLOB PRIMARY KEY,
    location_id       BLOB NOT NULL REFERENCES locations (id) ON DELETE CASCADE,
    path              TEXT NOT NULL,
    -- The source's own id, where it has one (a source server's file id).
    source_file       TEXT,
    size              INTEGER NOT NULL,
    modified          INTEGER,
    version           TEXT,
    -- The OpenSubtitles hash: size plus a checksum of the first and last
    -- 64 KiB. NULL for a `.strm` file.
    fingerprint       BLOB,
    -- The transcoder's probe, whole, and which prober made it: a newer
    -- prober that reads more (HDR10+ in the frames, Dolby Vision layers)
    -- probes again what an older one read.
    probe             TEXT,
    probe_version     INTEGER,
    -- From the probe, what listings filter and sort on.
    duration          INTEGER,
    container         TEXT,
    video_codec       TEXT,
    width             INTEGER,
    height            INTEGER,
    -- sdr, hdr10, hdr10plus, hlg, dolby_vision
    dynamic_range     TEXT,
    dovi_profile      INTEGER,
    bitrate           INTEGER,
    -- NFOs, artwork and subtitles beside it, with their sizes and times,
    -- so an unchanged NFO isn't read again.
    sidecars          TEXT NOT NULL DEFAULT '[]',
    -- A `.strm` file: its address and headers, sealed with secret.key; the
    -- `.strm` file's own size; a SHA-256 of the address the probe was of
    -- (never the address itself), so a changed address is probed again;
    -- whether it answers ranges (learned at the first play).
    strm_address      BLOB,
    strm_size         INTEGER,
    strm_key          TEXT,
    strm_ranges       INTEGER,
    -- Markers found by fingerprints were looked for by this version of
    -- the search; a newer one looks again.
    markers_version   INTEGER,
    -- For the change feed a source server offers (federation.md).
    change_seq        INTEGER NOT NULL,
    -- When the source stopped having it; NULL while it does.
    missing_since     INTEGER,
    added             INTEGER NOT NULL,
    -- Why the transcoder couldn't read the file, when its probe failed for
    -- good (FFprobe rejected it). `probe_version` is then the prober that
    -- failed, so the file isn't probed again until it changes, a scan is
    -- asked for, or a newer prober comes; `probe` stays NULL.
    probe_error TEXT,
    -- A file that couldn't be probed now (gone, a share asleep): how many
    -- times in a row, and when it's tried again, which holds while the file's
    -- `change_seq` is `probe_retry_seq` (a change tries it at once).
    probe_tries INTEGER NOT NULL DEFAULT 0,
    probe_retry_at INTEGER,
    probe_retry_seq INTEGER,
    -- Why a probe failed, as a code the client words
    -- (api.md#languages), beside `probe_error`, which keeps what was said
    -- (FFprobe's own words, or the server's in English, for logs and tools):
    -- `ffprobe` (FFprobe rejected the file: `probe_error` is what it said),
    -- `probe_too_long` (its probe is more than the catalog keeps),
    -- `answer_unreadable` (the transcoder's answer wasn't a probe) or
    -- `transcoder_refused` (it wouldn't read the file).
    probe_error_code TEXT,
    -- The drive a file was last seen on. A missing file that still has one
    -- is held: its drive is away, so it isn't taken for gone. A scan that
    -- finds the drive without the file clears it.
    drive_id BLOB REFERENCES location_drives (id),
    UNIQUE (location_id, path)
);

CREATE INDEX files_by_fingerprint ON files (fingerprint, size) WHERE fingerprint IS NOT NULL;

CREATE INDEX files_by_change ON files (change_seq);

CREATE INDEX files_missing ON files (missing_since) WHERE missing_since IS NOT NULL;

-- The probe job looks for files with no probe, or an older prober's, by
-- location.
CREATE INDEX files_by_probe ON files (location_id, probe_version);

-- The files with problems, by location and path.
CREATE INDEX files_with_problems ON files (location_id, path, id)
    WHERE missing_since IS NULL AND (probe_error IS NOT NULL OR probe_tries > 0);

-- A file found by its location and size, when Plex spells its path in
-- another case or form than the disk (moving-in.md#finding-plexs-titles).
CREATE INDEX files_by_size ON files (location_id, size) WHERE missing_since IS NULL;

CREATE INDEX files_by_drive ON files (drive_id) WHERE drive_id IS NOT NULL;

-- The files that hide their copies: a whole drive's held files, which may
-- be away for months, aren't read to find them, nor is any file's row.
CREATE INDEX files_hidden ON files (missing_since, location_id, id, drive_id)
WHERE missing_since IS NOT NULL AND drive_id IS NULL;


-- A file's audio and subtitle tracks, for listings' language filters.
CREATE TABLE file_tracks (
    file_id           BLOB NOT NULL REFERENCES files (id) ON DELETE CASCADE,
    -- The probe's stream index.
    stream            INTEGER NOT NULL,
    -- audio, subtitle
    kind              TEXT NOT NULL,
    codec             TEXT,
    language          TEXT,
    channels          INTEGER,
    forced            INTEGER NOT NULL DEFAULT 0,
    hearing_impaired  INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (file_id, stream)
) WITHOUT ROWID;

CREATE INDEX file_tracks_by_language ON file_tracks (kind, language);


-- Intro and credits (and ad breaks, if taken on) in a file: per file, as
-- one work's files can be different cuts (playback.md#progress-and-markers).
-- Each source's are replaced together, so a better search's take the place
-- of its earlier ones; which source a player is given is playback's choice
-- (the owner's first).
CREATE TABLE markers (
    file_id           BLOB NOT NULL REFERENCES files (id) ON DELETE CASCADE,
    -- intro, credits, commercial
    kind              TEXT NOT NULL,
    start             INTEGER NOT NULL,
    "end"             INTEGER NOT NULL,
    -- owner, chapter, fingerprint, plex
    source            TEXT NOT NULL,
    PRIMARY KEY (file_id, source, kind, start)
) WITHOUT ROWID;


-- A playable version of a work (catalog.md#copies).
CREATE TABLE copies (
    id                BLOB PRIMARY KEY,
    work_id           BLOB NOT NULL REFERENCES works (id),
    edition           TEXT,
    -- The edition compared: lower case, without spaces or punctuation;
    -- '' for none. Progress is kept per edition key.
    edition_key       TEXT NOT NULL DEFAULT '',
    -- scanned, downloaded, recorded
    origin            TEXT NOT NULL,
    -- Set by hand: which work it belongs to, and its edition. Kept
    -- whatever later scans find.
    work_by_owner     INTEGER NOT NULL DEFAULT 0,
    edition_by_owner  INTEGER NOT NULL DEFAULT 0,
    -- From its parts.
    duration          INTEGER,
    added             INTEGER NOT NULL,
    seq               INTEGER NOT NULL,
    -- A double episode in one file is two copies, one per episode, each with
    -- the same file as its part (catalog.md#copies). The second episode's copy
    -- names the first's, which the scanner keeps and regroups: it follows the
    -- first's parts, and goes with it.
    part_of BLOB REFERENCES copies (id) ON DELETE CASCADE,
    -- The work a copy was last playable as in its library: NULL before it
    -- first plays. A work with one of these isn't new there, so a share
    -- coming back, a file returning and one replaced by a better copy tell
    -- no one again (notifications.md#for-everyone). A copy merged or moved
    -- into another work names the one before, until it plays as the new one.
    arrived_as BLOB
);

CREATE INDEX copies_by_work ON copies (work_id, part_of);

CREATE INDEX copies_part_of ON copies (part_of) WHERE part_of IS NOT NULL;


-- The files a copy plays, in order, each with an optional start and end.
CREATE TABLE copy_parts (
    copy_id           BLOB NOT NULL REFERENCES copies (id) ON DELETE CASCADE,
    position          INTEGER NOT NULL,
    file_id           BLOB NOT NULL REFERENCES files (id) ON DELETE CASCADE,
    start             INTEGER,
    "end"             INTEGER,
    PRIMARY KEY (copy_id, position)
) WITHOUT ROWID;

CREATE INDEX copy_parts_by_file ON copy_parts (file_id);


-- Availability --------------------------------------------------------------

-- A work in a library, with its copies there whose locations are
-- reachable (catalog.md#availability-and-wants). A row exists while the
-- work has a copy in the library or is wanted into it; listings join it
-- with the libraries the person may see.
CREATE TABLE library_works (
    library_id        BLOB NOT NULL REFERENCES libraries (id) ON DELETE CASCADE,
    work_id           BLOB NOT NULL REFERENCES works (id) ON DELETE CASCADE,
    -- The work's parent and root, so a show's episodes in a library are
    -- one index range.
    parent_id         BLOB REFERENCES works (id),
    root_id           BLOB NOT NULL REFERENCES works (id),
    kind              TEXT NOT NULL,
    copies            INTEGER NOT NULL DEFAULT 0,
    reachable         INTEGER NOT NULL DEFAULT 0,
    -- When the work's first copy in this library arrived, for Recently
    -- Added; a show's is its newest episode's.
    added             INTEGER,
    -- The catalog's change number when a work first had a
    -- copy in a library (its row here was made), so what was added since a
    -- change number is told apart from what was updated by the same counter
    -- that finds them (catalog.md#changes), not by the clock: a scan that
    -- began before a Jellyfin app's mark but was written after it adds what
    -- it found. A row is made without one and numbered before its write ends.
    added_seq INTEGER,
    PRIMARY KEY (library_id, work_id)
) WITHOUT ROWID;

CREATE INDEX library_works_by_work ON library_works (work_id, copies);

CREATE INDEX library_works_by_parent ON library_works (library_id, parent_id);

CREATE INDEX library_works_by_root ON library_works (library_id, root_id, kind);

CREATE INDEX library_works_by_added ON library_works (library_id, kind, added DESC);

-- Home's latest arrivals: movies and shows newest first, across libraries,
-- read until there are enough.
CREATE INDEX library_works_arrivals ON library_works (added DESC, work_id DESC)
    WHERE parent_id IS NULL AND kind IN ('movie', 'show') AND added IS NOT NULL;


-- Wants on works, which automation makes and changes (automation.md#wants).
CREATE TABLE wants (
    id                BLOB PRIMARY KEY,
    work_id           BLOB NOT NULL REFERENCES works (id) ON DELETE CASCADE,
    -- recording, request, fulfiller; later list
    reason            TEXT NOT NULL,
    -- The recording rule, or the Radarr or Sonarr connection, that made it.
    rule_id           BLOB,
    library_id        BLOB NOT NULL REFERENCES libraries (id) ON DELETE CASCADE,
    -- The profile that made the rule.
    by_profile        BLOB,
    -- wanted, recording, met, missed; and searching, downloading,
    -- importing and failed, as Radarr or Sonarr reports them
    state             TEXT NOT NULL,
    -- Why it was missed, or what Radarr or Sonarr last said.
    note              TEXT,
    since             INTEGER NOT NULL,
    "until"           INTEGER,
    -- When it was met or missed, for keeping it 30 days after.
    ended             INTEGER,
    seq               INTEGER NOT NULL,
    -- A want's progress while its copy is on its way: how much of its
    -- download is done (0 to 1), and when the download client expects it
    -- done.
    progress REAL,
    done_at INTEGER
);

CREATE INDEX wants_by_work ON wants (work_id);

CREATE INDEX wants_by_state ON wants (state, "until");

-- A rule's or connection's wants, by state.
CREATE INDEX wants_by_rule_state ON wants (rule_id, state) WHERE rule_id IS NOT NULL;


-- People --------------------------------------------------------------------

-- Someone credited (catalog.md#people). A music artist is a work.
CREATE TABLE people (
    id                BLOB PRIMARY KEY,
    name              TEXT NOT NULL,
    sort_name         TEXT NOT NULL,
    language          TEXT NOT NULL,
    biography         TEXT,
    born              TEXT,
    died              TEXT,
    birthplace        TEXT,
    photo             TEXT,
    photo_url         TEXT,
    field_sources     TEXT NOT NULL DEFAULT '{}',
    details           TEXT NOT NULL DEFAULT '{}',
    refreshed         INTEGER,
    seq               INTEGER NOT NULL,
    -- People's photos, fetched as works' pictures are (catalog.md#people): one
    -- that couldn't be fetched is tried again later, waiting longer each time.
    photo_tries INTEGER NOT NULL DEFAULT 0,
    photo_retry_at INTEGER,
    -- A person's name folded as search folds it (case, accents, punctuation),
    -- each word after a space: " zoe saldana ". Search finds a word of it by
    -- its start (catalog.md#search).
    folded TEXT NOT NULL DEFAULT '',
    -- When a person's credits on TMDB (person_titles) were last fetched;
    -- NULL for never.
    titles_fetched INTEGER
);

CREATE INDEX people_by_name ON people (sort_name);

-- Photos with an address and nothing fetched, for the fetching job.
CREATE INDEX people_photos_to_fetch ON people (id) WHERE photo IS NULL AND photo_url IS NOT NULL;

CREATE INDEX people_by_titles_fetched ON people (titles_fetched) WHERE titles_fetched IS NOT NULL;


-- A person's provider ids, one person per id: tmdb, tvdb, imdb, tvmaze,
-- musicbrainz, wikidata.
CREATE TABLE person_ids (
    provider          TEXT NOT NULL,
    value             TEXT NOT NULL,
    person_id         BLOB NOT NULL REFERENCES people (id) ON DELETE CASCADE,
    PRIMARY KEY (provider, value)
) WITHOUT ROWID;

CREATE INDEX person_ids_by_person ON person_ids (person_id);


-- A person's part in a work: cast, director, writer, producer, creator,
-- composer, author, narrator, host…
CREATE TABLE credits (
    work_id           BLOB NOT NULL REFERENCES works (id) ON DELETE CASCADE,
    person_id         BLOB NOT NULL REFERENCES people (id) ON DELETE CASCADE,
    role              TEXT NOT NULL,
    character         TEXT NOT NULL DEFAULT '',
    position          INTEGER NOT NULL,
    -- owner, local, embedded, provider
    source            TEXT NOT NULL,
    PRIMARY KEY (work_id, role, person_id, character)
) WITHOUT ROWID;

CREATE INDEX credits_by_person ON credits (person_id, role);

CREATE INDEX credits_in_order ON credits (work_id, role, position);


-- A music artist that is also a credited person (a singer who acts).
CREATE TABLE artist_people (
    artist_id         BLOB NOT NULL REFERENCES works (id) ON DELETE CASCADE,
    person_id         BLOB NOT NULL REFERENCES people (id) ON DELETE CASCADE,
    -- owner, musicbrainz, wikidata
    source            TEXT NOT NULL,
    PRIMARY KEY (artist_id, person_id)
) WITHOUT ROWID;

CREATE INDEX artist_people_by_person ON artist_people (person_id);


CREATE TABLE collections (
    id                BLOB PRIMARY KEY,
    library_id        BLOB NOT NULL REFERENCES libraries (id) ON DELETE CASCADE,
    builtin           TEXT,
    title             TEXT NOT NULL,
    sort_title        TEXT NOT NULL,
    summary           TEXT,
    -- manual, smart, provider (a TMDB box set), series (a book series)
    kind              TEXT NOT NULL,
    -- A smart collection's rule, JSON with its version (catalog.md#smart-rules).
    rule              TEXT,
    -- How its works are ordered: release, title, custom
    sort              TEXT NOT NULL DEFAULT 'release',
    field_sources     TEXT NOT NULL DEFAULT '{}',
    -- Its own pictures (the owner's or a provider's), and how it's drawn
    -- without one.
    poster            TEXT,
    backdrop          TEXT,
    icon              TEXT,
    icon_color        TEXT,
    poster_background TEXT,
    -- Rows on Home and on its library's home, in the administrators'
    -- order; NULL when it isn't there (catalog.md#pinned-rows).
    home_position     INTEGER,
    library_position  INTEGER,
    hidden            INTEGER NOT NULL DEFAULT 0,
    created           INTEGER NOT NULL,
    seq               INTEGER NOT NULL,
    -- The tool that keeps a collection, by its token: the token's id and its
    -- name when it last made or changed the collection, so administrators read
    -- "Kept by <name>" (the token may have ended since). NULL for one made in
    -- the web client.
    kept_by BLOB,
    kept_by_name TEXT,
    -- A built-in collection's title is translated for each profile until an
    -- administrator renames it; then it's this.
    renamed INTEGER NOT NULL DEFAULT 0,
    -- When a collection last changed: its title, summary, rule, order or
    -- works.
    updated INTEGER NOT NULL DEFAULT 0,
    -- A collection's chosen poster and backdrop, as JSON, NULL for automatic:
    -- `{"source": "upload" | "link" | "plex", "blob", "width", "height"}` for
    -- a picture of its own (in the blob store, and so in backups), `{"source":
    -- "work", "work": "<hex id>"}` for one of its works' pictures (that work's
    -- as it is now), or, for the backdrop, `{"source": "none"}`.
    poster_choice TEXT,
    backdrop_choice TEXT,
    -- The poster and backdrop a move from Plex brought, kept apart so they
    -- stay a choice after another is made: `{"blob", "width", "height"}`.
    plex_poster TEXT,
    plex_backdrop TEXT
);

CREATE INDEX collections_by_library ON collections (library_id, sort_title, id);

CREATE UNIQUE INDEX collections_builtin ON collections (library_id, builtin) WHERE builtin IS NOT NULL;

CREATE INDEX collections_on_home ON collections (home_position) WHERE home_position IS NOT NULL;

CREATE INDEX collections_on_library_home ON collections (library_id, library_position)
    WHERE library_position IS NOT NULL;

CREATE INDEX collections_by_created ON collections (library_id, created DESC, sort_title, id);

CREATE INDEX collections_by_updated ON collections (library_id, updated DESC, sort_title, id);


-- A provider collection's id, one collection per library and id.
CREATE TABLE collection_ids (
    provider          TEXT NOT NULL,
    value             TEXT NOT NULL,
    -- Its collection's library, for one per library and id.
    library_id        BLOB NOT NULL REFERENCES libraries (id) ON DELETE CASCADE,
    collection_id     BLOB NOT NULL REFERENCES collections (id) ON DELETE CASCADE,
    PRIMARY KEY (provider, value, library_id)
) WITHOUT ROWID;


-- Labels on collections, for the tools that keep them.
CREATE TABLE collection_labels (
    collection_id     BLOB NOT NULL REFERENCES collections (id) ON DELETE CASCADE,
    label             TEXT NOT NULL COLLATE NOCASE,
    PRIMARY KEY (collection_id, label)
) WITHOUT ROWID;

CREATE INDEX collection_labels_by_label ON collection_labels (label);


-- A manual or provider collection's works. `position` is REAL so a book
-- can sit at 2.5 in its series, and a custom order can insert between two.
CREATE TABLE collection_works (
    collection_id     BLOB NOT NULL REFERENCES collections (id) ON DELETE CASCADE,
    work_id           BLOB NOT NULL REFERENCES works (id) ON DELETE CASCADE,
    position          REAL NOT NULL,
    -- owner, provider, local
    source            TEXT NOT NULL,
    PRIMARY KEY (collection_id, work_id)
) WITHOUT ROWID;

CREATE INDEX collection_works_by_work ON collection_works (work_id);


-- A profile's playlist; smart ones list by their rule.
CREATE TABLE playlists (
    id                BLOB PRIMARY KEY,
    profile_id        BLOB NOT NULL,
    title             TEXT NOT NULL,
    rule              TEXT,
    poster            TEXT,
    created           INTEGER NOT NULL,
    seq               INTEGER NOT NULL,
    -- When a playlist last changed: its title, its rule or its entries.
    updated INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX playlists_by_profile ON playlists (profile_id, title);


-- One row per entry: a work can be in a playlist twice.
CREATE TABLE playlist_entries (
    id                BLOB PRIMARY KEY,
    playlist_id       BLOB NOT NULL REFERENCES playlists (id) ON DELETE CASCADE,
    work_id           BLOB NOT NULL REFERENCES works (id) ON DELETE CASCADE,
    position          REAL NOT NULL
);

CREATE INDEX playlist_entries_in_order ON playlist_entries (playlist_id, position, id);

CREATE INDEX playlist_entries_by_work ON playlist_entries (work_id);


-- People's data (catalog.md#peoples-data) -----------------------------------
--
-- Per profile, on works, never on copies or files. `seq` here is the
-- profile's own counter's, so a client syncs only its profile's changes.
CREATE TABLE profile_seq (
    profile_id        BLOB PRIMARY KEY,
    value             INTEGER NOT NULL
) WITHOUT ROWID;


-- A profile's state on a work: watched, its rating, My List, the edition
-- last chosen, its track choices, hidden from Continue Watching.
CREATE TABLE work_states (
    profile_id        BLOB NOT NULL,
    work_id           BLOB NOT NULL REFERENCES works (id) ON DELETE CASCADE,
    watched           INTEGER NOT NULL DEFAULT 0,
    times_watched     INTEGER NOT NULL DEFAULT 0,
    last_watched      INTEGER,
    -- 1 to 10 for every kind (catalog.md#peoples-data, Rating).
    rating            INTEGER,
    rated             INTEGER,
    -- In My List since; NULL when not.
    listed            INTEGER,
    edition_key       TEXT,
    -- Audio and subtitle choices as track properties (language, title,
    -- forced, subtitles off), not indexes, so they carry to other files.
    -- On a show for the whole show, or on a work.
    tracks            TEXT,
    -- Removed from Continue Watching until played again.
    hidden            INTEGER NOT NULL DEFAULT 0,
    -- A show followed or unfollowed by hand: 1, 0, or NULL for the
    -- automatic rule (automation.md#following).
    following         INTEGER,
    seq               INTEGER NOT NULL,
    -- How many times a profile's watched mark on a work has changed
    -- (catalog.md#peoples-data): Undo carries it, so an Undo is refused once
    -- the mark has changed since, even back to what it was. Counted here, so
    -- every path that changes the mark (a mark by hand, a play that finishes
    -- it, either API) counts.
    mark_changes INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (profile_id, work_id)
) WITHOUT ROWID;

CREATE INDEX work_states_listed ON work_states (profile_id, listed DESC) WHERE listed IS NOT NULL;

CREATE INDEX work_states_by_seq ON work_states (profile_id, seq);

CREATE INDEX work_states_by_work ON work_states (work_id);

-- What a profile finished lately, for Because you watched and the shows
-- it follows, read on every visit.
CREATE INDEX work_states_by_last_watched ON work_states (profile_id, last_watched DESC)
    WHERE last_watched IS NOT NULL;


-- Where a profile is in a work, one per edition ('' for copies with no
-- edition). Audiobooks and podcasts: the position in the whole work.
CREATE TABLE progress (
    profile_id        BLOB NOT NULL,
    work_id           BLOB NOT NULL REFERENCES works (id) ON DELETE CASCADE,
    edition_key       TEXT NOT NULL DEFAULT '',
    position          INTEGER NOT NULL,
    -- The copy it was in, and that copy's duration then, to carry the
    -- position to another copy (catalog.md#peoples-data); the copy may
    -- since have gone.
    copy_id           BLOB REFERENCES copies (id) ON DELETE SET NULL,
    duration          INTEGER,
    -- A rewatch of a watched work, for Next up's rules.
    rewatch           INTEGER NOT NULL DEFAULT 0,
    updated           INTEGER NOT NULL,
    seq               INTEGER NOT NULL,
    PRIMARY KEY (profile_id, work_id, edition_key)
) WITHOUT ROWID;

CREATE INDEX progress_recent ON progress (profile_id, updated DESC);

CREATE INDEX progress_by_seq ON progress (profile_id, seq);

CREATE INDEX progress_by_work ON progress (work_id);


-- One row per play, finished or not; marking watched by hand isn't a play.
CREATE TABLE history (
    id                BLOB PRIMARY KEY,
    profile_id        BLOB NOT NULL,
    work_id           BLOB NOT NULL REFERENCES works (id) ON DELETE CASCADE,
    copy_id           BLOB REFERENCES copies (id) ON DELETE SET NULL,
    device            TEXT,
    started           INTEGER NOT NULL,
    -- How long was played, and how far it got.
    played            INTEGER NOT NULL,
    position          INTEGER,
    finished          INTEGER NOT NULL DEFAULT 0,
    -- How it played: direct, remuxed, transcoded and why (shown only).
    how               TEXT NOT NULL DEFAULT '{}',
    -- A play, as History shows it (web.md#activity,
    -- ops.md#history-and-the-dashboards-numbers). A session that replaces
    -- another on the same work and device (a step in quality, another
    -- track) carries its play on.
    device_id BLOB,
    -- The device and app as they were named when it played ("Living Room
    -- Apple TV", "Swiftfin" "1.3"), and what kind: `browser`, `jellyfin`,
    -- `cast` or `airplay`.
    device_kind TEXT NOT NULL DEFAULT 'browser',
    app TEXT NOT NULL DEFAULT '',
    app_version TEXT NOT NULL DEFAULT '',
    -- How it played, as playback's methods: `direct`, `remux`, `audio`,
    -- `transcode`. The last one it played with.
    method TEXT NOT NULL DEFAULT 'direct',
    -- The library the copy is in, as it was when it played; a library
    -- removed since leaves its plays with none.
    library_id BLOB,
    -- How long the copy is, for where it stopped as a share.
    duration INTEGER,
    -- When it ended; NULL while it plays. A play left open by a server that
    -- stopped without ending it is closed at the next start, at `updated`.
    ended INTEGER,
    updated INTEGER NOT NULL DEFAULT 0,
    -- Plays brought from Plex (moving-in.md#watch-state-and-history): each
    -- is Plex's history entry, named by its server and its history id
    -- (`<machine>:<id>`), so moving in again never brings one twice to a
    -- profile. NULL for plays made here. Their `device_kind` is `plex`, their
    -- `app` Plex.
    plex_play TEXT
);

CREATE INDEX history_by_profile ON history (profile_id, started DESC, id DESC);

CREATE INDEX history_by_time ON history (started DESC, id DESC);

CREATE INDEX history_by_work ON history (work_id);

-- Pruning, by when plays ended (the catalog's indexes have them by start,
-- by profile and by work).
CREATE INDEX history_by_end ON history (ended);

CREATE UNIQUE INDEX history_by_plex_play ON history (profile_id, plex_play) WHERE plex_play IS NOT NULL;


-- A profile's own order of the libraries it sees, and those hidden from
-- its Home; no rows to follow the shared order.
CREATE TABLE profile_libraries (
    profile_id        BLOB NOT NULL,
    library_id        BLOB NOT NULL REFERENCES libraries (id) ON DELETE CASCADE,
    position          INTEGER,
    hidden            INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (profile_id, library_id)
) WITHOUT ROWID;


-- Search (catalog.md#search) ------------------------------------------------
--
-- Words as typed, and characters for names in Chinese and Japanese; the
-- index of slips is kept in memory, never here. One row per name: a
-- work's titles and aliases, a person's name and characters, a
-- collection's title. The catalog keeps them as names change; the triggers
-- keep the indexes with them, a REPLACE included (the database turns on
-- recursive triggers, so a replaced row's delete trigger fires).
--
-- The trigram index matches three characters or more; a shorter query in
-- Chinese or Japanese (many names are two characters) scans the names
-- instead, as there are few enough of them.
CREATE TABLE search_names (
    rowid             INTEGER PRIMARY KEY,
    -- work, person, collection
    kind              TEXT NOT NULL,
    id                BLOB NOT NULL,
    name              TEXT NOT NULL,
    -- A name as search spells it: the letters FTS5 keeps as they are and
    -- people also write with plain ones ("cœur" as "coeur", "Straße" as
    -- "Strasse") are written so. The indexes read it. `plain` in
    -- crates/catalog/src/search.rs spells a query's the same way.
    words             TEXT GENERATED ALWAYS AS (
        replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(replace(name,
            'œ', 'oe'), 'Œ', 'oe'), 'æ', 'ae'), 'Æ', 'ae'), 'ß', 'ss'), 'ẞ', 'ss'), 'ł', 'l'), 'Ł', 'l'),
            'ø', 'o'), 'Ø', 'o'), 'đ', 'd'), 'Đ', 'd'), 'ı', 'i')
    ) VIRTUAL
);

CREATE INDEX search_names_by_id ON search_names (id);


CREATE VIRTUAL TABLE search_words USING fts5 (
    words,
    content = 'search_names',
    content_rowid = 'rowid',
    tokenize = 'unicode61 remove_diacritics 2'
);


CREATE VIRTUAL TABLE search_chars USING fts5 (
    words,
    content = 'search_names',
    content_rowid = 'rowid',
    tokenize = 'trigram'
);


-- The catalog's record of matching (scanning.md#identifying,
-- scanning.md#needs-a-match): works not yet identified that a search
-- couldn't match on its own, with when it was tried, so each isn't asked
-- of providers again at every pass, and the best candidates it found, for
-- administrators choosing. A work matched, merged or removed has no row.
CREATE TABLE match_attempts (
    work_id           BLOB PRIMARY KEY REFERENCES works (id) ON DELETE CASCADE,
    -- When the providers were last asked.
    tried             INTEGER NOT NULL,
    -- The provider asked: tmdb.
    provider          TEXT NOT NULL,
    -- Shown only: the best candidates, as [{"id", "title", "year",
    -- "score"}], best first.
    candidates        TEXT NOT NULL DEFAULT '[]'
) WITHOUT ROWID;

CREATE INDEX match_attempts_by_tried ON match_attempts (tried);


-- The server's language and country (web.md#administration, Settings →
-- Server), which a library takes when it's added without its own, and
-- follows unless set for it (catalog.md#languages). One row.
CREATE TABLE catalog_defaults (
    id       INTEGER PRIMARY KEY CHECK (id = 1),
    -- BCP 47 language and ISO 3166 country, as libraries' are.
    language TEXT NOT NULL,
    country  TEXT NOT NULL
);

INSERT INTO catalog_defaults (id, language, country) VALUES (1, 'en', 'US');


-- The candidates' posters Bosh has served (scanning.md#needs-a-match), by
-- the provider and the picture's name the address ends in: fetched once,
-- and served from the blob store after.
CREATE TABLE candidate_posters (
    provider TEXT NOT NULL,                -- 'tmdb'
    file TEXT NOT NULL,                    -- 'abc.jpg'
    blob TEXT NOT NULL,                    -- its hash in the blob store
    PRIMARY KEY (provider, file)
);


-- Close calls (scanning.md#needs-a-match): titles matched without a clear
-- lead, by a tie-breaker (the runtime, votes, popularity, the provider's
-- order) or by a score only a little ahead, listed beside Needs a match
-- for the owner to check. A movie's is kept per copy, the copies it
-- matched, so one that went into a work matched already is kept too, and
-- the owner's answer reaches only those copies. A show is matched whole:
-- its close call is on the show. One the owner fixes, says is right, or
-- that goes has no row.
CREATE TABLE match_close_calls (
    -- The close call: what the list and the owner's answers name.
    id                BLOB PRIMARY KEY,
    -- A movie's copy the close call matched, or a show's work.
    copy_id           BLOB UNIQUE REFERENCES copies (id) ON DELETE CASCADE,
    work_id           BLOB UNIQUE REFERENCES works (id) ON DELETE CASCADE,
    -- When it was matched.
    decided           INTEGER NOT NULL,
    -- The provider matched: tmdb.
    provider          TEXT NOT NULL,
    -- What settled it: score, runtime, votes, popularity, order.
    settled           TEXT NOT NULL,
    -- Shown only: the candidate taken, and those that came near, best
    -- first, as match_attempts.candidates keeps them.
    chosen            TEXT NOT NULL,
    runners_up        TEXT NOT NULL DEFAULT '[]',
    -- A close call settled without the copy's runtime (by votes, popularity,
    -- the provider's order, or taken by its title alone by the year) while
    -- the probe was yet to read its files is decided again once it has, as
    -- it would have been had the runtime been known. What it was searched
    -- for as (its files' names) is kept for that.
    asked_title       TEXT,
    asked_year        INTEGER,
    -- 1 while it waits to be decided again.
    revisit           INTEGER NOT NULL DEFAULT 0 CHECK (revisit IN (0, 1)),
    CHECK ((copy_id IS NULL) != (work_id IS NULL))
) WITHOUT ROWID;

CREATE INDEX match_close_calls_by_decided ON match_close_calls (decided, id);

CREATE INDEX match_close_calls_to_revisit ON match_close_calls (copy_id) WHERE revisit = 1;


-- Seek previews (scanning.md#seek-previews), made in the background for
-- each video file once and kept by its fingerprint, so files that share one
-- share the set. The sheets themselves are files in
-- `generated/ab/{fingerprint}-{size}/previews/` (ops.md#the-data-folder); a
-- row says what they are, or why they couldn't be made.
CREATE TABLE previews (
    -- The file's fingerprint and size, as `files` has them.
    fingerprint       BLOB NOT NULL,
    size              INTEGER NOT NULL,
    -- The transcoder's `trickplay_version` when it was made or failed: a
    -- newer one makes them again.
    version           INTEGER NOT NULL,
    -- When it was made, or failed (milliseconds since 1970). The sheets'
    -- addresses carry it, so a set made again has new ones.
    made              INTEGER NOT NULL,
    -- One thumbnail's pixels, the time between thumbnails, a sheet's
    -- columns and rows, the thumbnails in all, and the sheets; NULL when
    -- it failed.
    width             INTEGER,
    height            INTEGER,
    interval_ms       INTEGER,
    columns           INTEGER,
    rows              INTEGER,
    count             INTEGER,
    sheets            INTEGER,
    -- The sheets' bytes on disk, as written (never estimated); 0 when it
    -- failed.
    bytes             INTEGER NOT NULL DEFAULT 0,
    -- Why it couldn't be made: `unreadable` (the transcoder couldn't read
    -- the video), `refused` (it wouldn't make them: no video, no length),
    -- `answer_unreadable`; and the transcoder's own words. NULL when made.
    error_code        TEXT,
    error             TEXT,
    -- The file it failed for, for the list of failures (any file with the
    -- fingerprint stands for it).
    failed_file       BLOB,
    PRIMARY KEY (fingerprint, size)
) WITHOUT ROWID;

CREATE INDEX previews_failed ON previews (made) WHERE error_code IS NOT NULL;

CREATE INDEX previews_by_time ON previews (made) WHERE error_code IS NULL;


-- The box set a work is in, as its provider says (TMDB's
-- `belongs_to_collection`), written with the work's metadata. A movie
-- library's box sets are made from these, unless it has "Make
-- collections from TMDB" off.
CREATE TABLE work_box_sets (
    work_id           BLOB NOT NULL REFERENCES works (id) ON DELETE CASCADE,
    provider          TEXT NOT NULL,
    value             TEXT NOT NULL,
    title             TEXT NOT NULL,
    PRIMARY KEY (work_id, provider)
) WITHOUT ROWID;

CREATE INDEX work_box_sets_by_value ON work_box_sets (provider, value);


-- The works a provider relates a movie or show to (catalog.md#more-like-this):
-- TMDB's recommendations (`recommended`) and similar titles (`similar`), each
-- list in TMDB's order from 0, by TMDB's own ids. They're kept by id, not by
-- work, so one added to the library later is found through `work_ids`
-- without asking TMDB again.
CREATE TABLE work_related (
    work_id           BLOB NOT NULL REFERENCES works (id) ON DELETE CASCADE,
    list              TEXT NOT NULL CHECK (list IN ('recommended', 'similar')),
    position          INTEGER NOT NULL,
    provider          TEXT NOT NULL,
    value             TEXT NOT NULL,
    PRIMARY KEY (work_id, list, position)
) WITHOUT ROWID;


-- Box sets (catalog.md#box-sets), TMDB's film series as their own kind of
-- thing, apart from collections.
--
-- A box set: one for the whole server for each set its movies are in,
-- whatever libraries they're in. Its name and summary are the provider's,
-- as given; `hidden` is an administrator's; `parts_fetched` is when its
-- parts were last read from the provider (NULL until then, when it lists
-- the films the server has), and `stale` asks for them again: raised as a
-- film's metadata is written, so its parts follow its films' refreshes,
-- and cleared only when what was read answers the mark it was read for.
CREATE TABLE box_sets (
    id                BLOB PRIMARY KEY,
    -- `tmdb`, and the provider's own id for the set.
    provider          TEXT NOT NULL,
    provider_id       TEXT NOT NULL,
    name              TEXT NOT NULL,
    sort_name         TEXT NOT NULL,
    summary           TEXT,
    hidden            INTEGER NOT NULL DEFAULT 0,
    parts_fetched     INTEGER,
    stale             INTEGER NOT NULL DEFAULT 1,
    created           INTEGER NOT NULL,
    seq               INTEGER NOT NULL,
    -- A box set's choice over TMDB's own: `automatic` (its films' cover, or its
    -- first film's backdrop), `none` (a backdrop only), or NULL: its chosen
    -- picture (a row of `artwork` from its owner), else TMDB's, else automatic.
    poster_choice TEXT,
    backdrop_choice TEXT
);

CREATE UNIQUE INDEX box_sets_by_provider ON box_sets (provider, provider_id);

CREATE INDEX box_sets_stale ON box_sets (id) WHERE stale > 0;

-- Box sets by name.
CREATE INDEX box_sets_by_name ON box_sets (sort_name, id);


-- Every film the provider lists in a box set, in release order (the
-- provider's where dates tie): its id there, title and release date. A
-- part the server has is found by `work_ids`; the rest are films it
-- doesn't have, kept without pictures.
CREATE TABLE box_set_parts (
    box_set_id        BLOB NOT NULL REFERENCES box_sets (id) ON DELETE CASCADE,
    position          INTEGER NOT NULL,
    provider_id       TEXT NOT NULL,
    title             TEXT NOT NULL,
    date              TEXT,
    PRIMARY KEY (box_set_id, position)
) WITHOUT ROWID;


-- The order every per-file background job goes in (scanning.md#the-order),
-- files most likely to be played next first. Kept, not worked out for each
-- page: ranked again as what it depends on changes (the triggers mark the
-- title), and all of it once a day.
--
-- Each file's place: its tier (1 Next up and Continue Watching, 2 My List,
-- 3 played in the last 30 days, 4 recently added, 5 the rest), and a key
-- that sorts in the order, within a location, as text: the tier, a time
-- (the newest file's for tier 4), the title, then its episodes in order.
-- A job reads past the last key it did, so it pages by keyset.
-- The title it was ranked with (NULL for a file in no copy), so a file
-- that leaves its title is ranked again with it.
CREATE TABLE file_ranks (
    file_id           BLOB PRIMARY KEY REFERENCES files (id) ON DELETE CASCADE,
    location_id       BLOB NOT NULL,
    root_id           BLOB,
    tier              INTEGER NOT NULL,
    key               TEXT NOT NULL
) WITHOUT ROWID;

CREATE INDEX file_ranks_in_order ON file_ranks (location_id, key);

CREATE INDEX file_ranks_by_root ON file_ranks (root_id) WHERE root_id IS NOT NULL;


-- Titles (works at the top of their tree, or a file in no copy, its own
-- title) whose files are to be ranked again: marked as they play, as My
-- List and watched marks change, and as their files come and go; the
-- `background.rank` job ranks them again.
--
-- The triggers mark with a plain INSERT guarded by NOT IN, not INSERT OR
-- IGNORE: a statement's own conflict clause (an UPSERT, INSERT OR
-- REPLACE) takes the place of a trigger's, so OR IGNORE wouldn't hold.
CREATE TABLE ranks_changed (
    root_id           BLOB PRIMARY KEY
) WITHOUT ROWID;


-- Each profile's watch state of each show, kept so browsing and sorting a
-- library of shows by what's watched doesn't count every episode
-- (catalog.md#a-shows-watch-state).
--
-- A row is what `catalog::watch_state`'s query works out for the profile
-- as the access it was worked out for sees the show (its libraries and
-- rules, as bound to queries), on the day `worked_out_on`. Readers use a
-- row only for that same access, on a day from `worked_out_on` up to the
-- day before `fresh_until` (when an episode with a copy here airs, which
-- changes the counts with no write); otherwise, or with no row, they work
-- the show out again in the same query. The triggers below remove a row
-- whenever something it was worked out from changes, so a row a reader
-- uses is always the answer it would work out; the `background.watch_states`
-- job fills the rows again (catalog.md#a-shows-watch-state).
CREATE TABLE show_watch (
    profile_id        BLOB NOT NULL,
    show_id           BLOB NOT NULL REFERENCES works (id) ON DELETE CASCADE,
    -- The access it was worked out for: NULL for every library, NULL for
    -- no rules.
    libraries         TEXT,
    rules             TEXT,
    -- The episodes of the show's run (its own, or its specials when it has
    -- none of its own here), and of them those watched; each of a double
    -- episode's two counts.
    episodes          INTEGER NOT NULL,
    episodes_watched  INTEGER NOT NULL,
    -- The run's episodes with a file of their own (a double episode's
    -- second is in its first's), and of them those watched.
    files             INTEGER NOT NULL,
    files_watched     INTEGER NOT NULL,
    -- Seasons with an episode counted, specials too.
    seasons           INTEGER NOT NULL,
    -- Of the run's files: times watched, added up.
    times_watched     INTEGER NOT NULL,
    -- Of the run's episodes: the last watched, the last place kept.
    last_watched      INTEGER,
    last_played       INTEGER,
    -- YYYY-MM-DD, as episodes' air dates are.
    worked_out_on     TEXT NOT NULL,
    fresh_until       TEXT,
    PRIMARY KEY (profile_id, show_id)
) WITHOUT ROWID;

CREATE INDEX show_watch_by_show ON show_watch (show_id);


-- The covers the server composes from works' posters: derived, so never
-- backed up (a backup empties this table in its copy) and safe to clear.
-- `key` is the layout's version and the posters' hashes, hashed; `posters`
-- the hashes, as a JSON array, to make it again; `blob` the picture made,
-- NULL until it's made; `seen` when a listing last named it (milliseconds,
-- to the day): one unseen for 30 days is forgotten, its picture with it.
CREATE TABLE composed_covers (
    key               TEXT PRIMARY KEY,
    posters           TEXT NOT NULL,
    blob              TEXT,
    seen              INTEGER NOT NULL DEFAULT 0,
    -- How the cover is laid out: `poster` (2:3, a collection's or a box
    -- set's) or `square` (a playlist's).
    shape             TEXT NOT NULL DEFAULT 'poster'
) WITHOUT ROWID;


-- Pictures in the blob store that nothing names, kept a while before they go
-- (catalog.md#artwork): one an administrator added and hasn't chosen yet,
-- and one the daily clear-up found nothing naming. Backups leave it empty: a
-- restored server starts each wait again.
CREATE TABLE pictures_waiting (
    -- Its SHA-256, as the blob store names it.
    hash    TEXT PRIMARY KEY,
    -- When an administrator last added or chose it, in milliseconds; NULL for
    -- one nobody added.
    added   INTEGER,
    -- Since when each clear-up has found nothing naming it; NULL when the last
    -- one found something, or none has looked yet.
    unnamed INTEGER
) STRICT, WITHOUT ROWID;


-- Titles that aren't here (automation.md#titles-that-arent-here) -------------

-- Movies and shows the server has no copy of, as TMDB's lists gave them (a
-- search, a work's recommendations, a person's credits) or their own
-- details, kept as references, not works, so browsing doesn't fill the
-- catalog (catalog.md#availability-and-wants). One per TMDB id and kind,
-- matched to works by `work_ids` first: one the server has is never shown
-- as one that isn't here. Kept a week from `fetched`, and fetched again
-- only when shown after that; one in someone's My List is kept until it's
-- taken out.
CREATE TABLE titles_not_here (
    kind              TEXT NOT NULL CHECK (kind IN ('movie', 'show')),
    tmdb              TEXT NOT NULL,
    title             TEXT NOT NULL,
    -- Its first release, YYYY-MM-DD; a show's first episode's.
    date              TEXT,
    year              INTEGER,
    overview          TEXT,
    -- Where TMDB keeps its poster, which only the server fetches.
    poster_url        TEXT,
    -- Its poster's hash in the blob store, once someone was shown it, and
    -- the address it was fetched from: the poster only while that's still
    -- `poster_url`, kept until the next is fetched so the old picture can
    -- go then.
    poster            TEXT,
    poster_from       TEXT,
    -- A show's season numbers as a JSON array, once its own details were
    -- fetched (a page opened); NULL before.
    seasons           TEXT,
    fetched           INTEGER NOT NULL,
    PRIMARY KEY (kind, tmdb)
) WITHOUT ROWID;

CREATE INDEX titles_not_here_by_fetched ON titles_not_here (fetched);


-- A person's other work: the titles their credits on TMDB name, fetched with
-- their details when their page is opened (catalog.md#people), each part
-- once, in TMDB's order. Those here are left out as they're read.
CREATE TABLE person_titles (
    person_id         BLOB NOT NULL REFERENCES people (id) ON DELETE CASCADE,
    kind              TEXT NOT NULL,
    tmdb              TEXT NOT NULL,
    role              TEXT NOT NULL,
    character         TEXT NOT NULL DEFAULT '',
    position          INTEGER NOT NULL,
    PRIMARY KEY (person_id, kind, tmdb, role, character),
    FOREIGN KEY (kind, tmdb) REFERENCES titles_not_here (kind, tmdb) ON DELETE CASCADE
) WITHOUT ROWID;

CREATE INDEX person_titles_by_title ON person_titles (kind, tmdb);


-- Titles that aren't here in a profile's My List (catalog.md#peoples-data),
-- since when. One that arrives, matched to a work by its TMDB id, becomes
-- that work in My List, keeping when it was added.
CREATE TABLE my_list_titles (
    profile_id        BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    kind              TEXT NOT NULL,
    tmdb              TEXT NOT NULL,
    added             INTEGER NOT NULL,
    PRIMARY KEY (profile_id, kind, tmdb),
    FOREIGN KEY (kind, tmdb) REFERENCES titles_not_here (kind, tmdb)
) WITHOUT ROWID;

CREATE INDEX my_list_titles_by_title ON my_list_titles (kind, tmdb);


-- Entries `my_list_titles_arrived` moved, until they're told to those
-- listening (Catalog::tell_my_list_moves): a scan or match tells them as it
-- ends.
CREATE TABLE my_list_moved (
    profile_id        BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    work_id           BLOB NOT NULL,
    seq               INTEGER NOT NULL
);


-- TMDB's lists that Requests' rows (catalog.md#requests-rows) and Home's
-- Coming soon (catalog.md#because-you-watched-and-coming-soon) are made
-- from, kept for the day.
CREATE TABLE tmdb_list_entries (
    -- `trending`, `popular` or `upcoming`.
    list              TEXT NOT NULL,
    position          INTEGER NOT NULL,
    -- `movie` or `show`, and TMDB's id.
    kind              TEXT NOT NULL CHECK (kind IN ('movie', 'show')),
    tmdb              TEXT NOT NULL,
    -- An upcoming film's release, YYYY-MM-DD.
    date              TEXT,
    PRIMARY KEY (list, position)
) WITHOUT ROWID;

CREATE INDEX tmdb_list_entries_by_title ON tmdb_list_entries (kind, tmdb);


-- When TMDB's lists were last fetched, and last asked for (fetched or
-- not), ms since 1970: one row.
CREATE TABLE tmdb_lists (
    id                INTEGER PRIMARY KEY CHECK (id = 0),
    fetched           INTEGER,
    asked             INTEGER
);

INSERT INTO tmdb_lists (id) VALUES (0);


-- ==========================================================================
-- Accounts (accounts.md)
-- ==========================================================================

-- Who can sign in, who is watching, and the web client's sessions
-- (accounts.md).
--
-- A way in: a sign-in name and a password.
CREATE TABLE accounts (
    id BLOB PRIMARY KEY NOT NULL,          -- UUIDv7
    name TEXT NOT NULL COLLATE NOCASE,     -- the sign-in name, unique whatever its case
    password_hash TEXT,                    -- Argon2id, as a PHC string; NULL for single sign-on only
    disabled INTEGER NOT NULL DEFAULT 0,
    created INTEGER NOT NULL,
    -- Home: the household living with the server, who cast to its network's
    -- devices (accounts.md#accounts-and-profiles). The owner's always is.
    home INTEGER NOT NULL DEFAULT 0,
    -- When it was disabled; NULL while it isn't. `disabled` stays the flag.
    disabled_at INTEGER,
    -- Set by an administrator's password (making the account, or a new
    -- password for it): the person chooses their own at their next sign-in.
    password_change_needed INTEGER NOT NULL DEFAULT 0,
    UNIQUE (name)
);


-- Who is watching: each account has a main profile, and more as its
-- household needs.
CREATE TABLE profiles (
    id BLOB PRIMARY KEY NOT NULL,          -- UUIDv7
    account_id BLOB NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    role INTEGER NOT NULL,                 -- 1 Owner, 2 Administrator, 3 Member
    main INTEGER NOT NULL DEFAULT 0,       -- 1 for the account holder's own
    created INTEGER NOT NULL,
    -- What a profile watches in (web.md#account): titles and summaries' language
    -- (NULL for the server's), audio's (NULL for a work's original), and when
    -- subtitles show: off, foreign (when the audio isn't the profile's
    -- language) or always, in subtitle_language (NULL for the profile's).
    language TEXT,
    audio_language TEXT,
    subtitles TEXT NOT NULL DEFAULT 'foreign',
    subtitle_language TEXT,
    -- A PIN of 4 to 6 digits, Argon2id like passwords; NULL without one.
    pin_hash TEXT,
    -- Wrong PINs in a row: at 100 the PIN stops working until it's set again.
    pin_wrong INTEGER NOT NULL DEFAULT 0,
    -- A profile's appearance (accounts.md#appearance), its own and set only
    -- by itself. The theme (bosh, tide, plum, cocoa, slate),
    -- the font set (bosh, plain, clear, marquee) and the text size (standard,
    -- larger), by name: the lists are the server's, fixed for a version. A name
    -- this version doesn't know (written by a newer one) reads as the first.
    -- Light or dark is each screen's, never kept here.
    theme TEXT NOT NULL DEFAULT 'bosh',
    fonts TEXT NOT NULL DEFAULT 'bosh',
    text_size TEXT NOT NULL DEFAULT 'standard',
    -- A profile's autoplay (playback.md#the-queue), in its
    -- `playing` settings: what's next in a session's queue plays after a
    -- 10-second count at the credits. Its own, set only by itself, as its
    -- appearance is; on by default.
    autoplay INTEGER NOT NULL DEFAULT 1,
    -- The language a profile reads Bosh in when Bosh
    -- has no translation for its own (web.md#languages). NULL: none chosen,
    -- so the browser's, then English. Bosh's own language comes first
    -- whenever it has a translation for it; this is only the fallback.
    interface_language TEXT
);

CREATE INDEX profiles_by_account ON profiles (account_id);

-- One main profile an account, and one owner a server.
CREATE UNIQUE INDEX profiles_main ON profiles (account_id) WHERE main = 1;

CREATE UNIQUE INDEX profiles_owner ON profiles (role) WHERE role = 1;


-- The web client's sign-ins, each one device's. The token itself is never
-- stored: only its SHA-256.
CREATE TABLE sessions (
    id BLOB PRIMARY KEY NOT NULL,          -- UUIDv7
    token_hash BLOB NOT NULL UNIQUE,
    account_id BLOB NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    profile_id BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    created INTEGER NOT NULL,              -- it ends a year after this, whatever its use
    last_used INTEGER NOT NULL,            -- and 30 days after this
    confirmed_until INTEGER NOT NULL DEFAULT 0, -- administration confirmed until
    user_agent TEXT NOT NULL DEFAULT '',
    address TEXT NOT NULL DEFAULT '',
    -- Which link (sign_in_links) signed the session in, if one did, so
    -- unlinking can sign those out; and whether administration was last
    -- confirmed through a provider, which is the only way an administrator
    -- by a provider's group confirms.
    link_id BLOB REFERENCES sign_in_links (id) ON DELETE SET NULL,
    confirmed_by_link INTEGER NOT NULL DEFAULT 0,
    -- Its sign-out hint (OpenID Connect's ID token), for signing out at the
    -- provider too: sealed with a key from secret.key (ops.md#keys), bound to
    -- the session, and kept only while its provider signs out there too.
    sign_out_hint_nonce BLOB,
    sign_out_hint_sealed BLOB,
    -- Whether the path at sign-in (tailnet, relay, proxy) was from home (1)
    -- or away (0); NULL where the address decides.
    path_home INTEGER,
    -- Only a fresh provider trip for Email grants one edit. Administration
    -- and profile switching never grant or extend it.
    email_until INTEGER NOT NULL DEFAULT 0,
    email_second INTEGER NOT NULL DEFAULT 0,
    sign_in_device BLOB                    -- the browser's row in sign_in_devices
);

CREATE INDEX sessions_by_account ON sessions (account_id);

CREATE INDEX sessions_by_link ON sessions (link_id);


-- Jellyfin tokens, which apps signed in through the Jellyfin-compatible API
-- hold (accounts.md#apps-and-tools). Each is for one
-- profile, and works on that API only. The token itself is never stored:
-- only its SHA-256.
CREATE TABLE jellyfin_tokens (
    id BLOB PRIMARY KEY NOT NULL,          -- UUIDv7
    token_hash BLOB NOT NULL UNIQUE,
    account_id BLOB NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    profile_id BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    app TEXT NOT NULL DEFAULT '',          -- as the app names itself ("Swiftfin")
    device TEXT NOT NULL DEFAULT '',       -- and its device ("Living room")
    device_id TEXT NOT NULL DEFAULT '',    -- the app's own id for the device
    version TEXT NOT NULL DEFAULT '',
    created INTEGER NOT NULL,
    last_used INTEGER NOT NULL,            -- it ends 180 days after this
    address TEXT NOT NULL DEFAULT '',      -- where it signed in from
    -- How a Jellyfin token was made, for Apps and devices ("Quick Connect, as
    -- Alex"): `password` (a name and password) or `quick_connect`, and for
    -- Quick Connect the profile whose session approved it.
    made_by TEXT NOT NULL DEFAULT 'password',
    approved_by BLOB REFERENCES profiles (id) ON DELETE SET NULL,
    -- The app password a Jellyfin token signed in with (`made_by`
    -- `app_password`): ending the app password ends its tokens.
    app_password_id BLOB REFERENCES app_passwords (id) ON DELETE CASCADE,
    -- What a Jellyfin app last said it can do (`/Sessions/Capabilities`), as
    -- the jellyfin part writes it (JSON), kept with its sign-in: a restart, or
    -- an app forgotten from memory, doesn't lose it until the app says it again.
    capabilities TEXT,
    path_home INTEGER,                     -- as sessions' is
    sign_in_device BLOB                    -- the app's device's row in sign_in_devices
);

CREATE INDEX jellyfin_tokens_by_profile ON jellyfin_tokens (profile_id, last_used);

CREATE INDEX jellyfin_tokens_by_account ON jellyfin_tokens (account_id);

CREATE INDEX jellyfin_tokens_by_app_password ON jellyfin_tokens (app_password_id);


-- The server's name, as people see it signing in and
-- on invitations (web.md#signing-in). NULL until setup or Settings names
-- it. One row.
CREATE TABLE server_name (
    id   INTEGER PRIMARY KEY CHECK (id = 1),
    name TEXT,
    -- Whether sign-in shows a picture from the libraries. Anyone who can
    -- reach sign-in can see it, so it takes an explicit choice.
    sign_in_art INTEGER NOT NULL DEFAULT 0 CHECK (sign_in_art IN (0, 1))
);

INSERT INTO server_name (id, name) VALUES (1, NULL);


-- A profile's picture, as uploaded (PNG, JPEG or WebP, checked by its
-- first bytes, at most 1 MiB).
CREATE TABLE profile_pictures (
    profile_id BLOB PRIMARY KEY NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    bytes BLOB NOT NULL,
    content_type TEXT NOT NULL,
    updated INTEGER NOT NULL
);


-- Invitations (accounts.md#invitations): each makes one account. The code
-- itself is never stored, only its SHA-256.
CREATE TABLE invitations (
    id BLOB PRIMARY KEY NOT NULL,          -- UUIDv7
    code_hash BLOB NOT NULL UNIQUE,
    made_by BLOB REFERENCES profiles (id) ON DELETE SET NULL,
    note TEXT NOT NULL DEFAULT '',         -- who it's for, for administrators
    role INTEGER NOT NULL,                 -- 2 Administrator, 3 Member
    home INTEGER NOT NULL DEFAULT 0,       -- the new account lives here
    -- The new main profile's limits, as JSON (accounts::InvitationLimits):
    -- given to the limits' part when the invitation is accepted.
    limits TEXT NOT NULL DEFAULT '{}',
    created INTEGER NOT NULL,
    expires INTEGER NOT NULL,
    used INTEGER,                          -- when it made its account
    account_id BLOB REFERENCES accounts (id) ON DELETE SET NULL,
    used_by TEXT,                          -- that account's sign-in name, kept if it goes
    withdrawn INTEGER,                     -- when an administrator withdrew it
    recipient TEXT,                        -- the email address it was sent to, if one
    prefill_hash BLOB,                     -- of the key in the email's link, which fills in that address
    delivery TEXT CHECK (delivery IN ('failed','limited','unknown','sent')),
    number INTEGER                         -- for unlabeled invitations; unlike rowid it survives VACUUM
);

CREATE INDEX invitations_by_time ON invitations (created DESC);

CREATE UNIQUE INDEX invitation_number ON invitations(number);

CREATE INDEX invitation_recipient_expiry ON invitations(expires) WHERE recipient IS NOT NULL;


-- The server's time zone (ops.md#the-servers-time-zone): an IANA name, set
-- in setup or Settings → Server. NULL follows the host's (`TZ`, else the
-- system's, else UTC).
CREATE TABLE server_time_zone (
    id    INTEGER PRIMARY KEY CHECK (id = 1),
    name  TEXT
);

INSERT INTO server_time_zone (id, name) VALUES (1, NULL);


-- How far setup's later steps got (web.md#first-run-setup), so setup
-- resumes from any browser: the step last open, those done and skipped (as
-- JSON arrays of step names), and whether it finished. No row until the
-- owner's account is made.
CREATE TABLE setup_progress (
    id        INTEGER PRIMARY KEY CHECK (id = 1),
    at        TEXT NOT NULL,
    done      TEXT NOT NULL,
    skipped   TEXT NOT NULL,
    finished  INTEGER NOT NULL
);


-- Sessions that ended without the person signing out, and why, so the web
-- client's sign-in page can say (accounts.md#sessions). Only the token's
-- SHA-256, as the sessions keep it; kept until the session would have
-- ended anyway (30 days after it was last used, a year after it began).
-- Never in a backup.
--
CREATE TABLE ended_sessions (
    token_hash BLOB PRIMARY KEY NOT NULL,
    reason TEXT NOT NULL,                  -- 'server_restored'
    created INTEGER NOT NULL,              -- the session's beginning
    last_used INTEGER NOT NULL             -- and its last use
) WITHOUT ROWID;


-- Jellyfin's Quick Connect (jellyfin.md#quick-connect,
-- accounts.md#quick-connect-approval). A Jellyfin app asks for a code, a
-- signed-in person approves it in the web client as one of the account's
-- profiles, and the app signs in with its secret. Only the secret's SHA-256
-- is kept. A request lasts 10 minutes and is used once. Never in a backup.
CREATE TABLE quick_connect_requests (
    id BLOB PRIMARY KEY NOT NULL,          -- UUIDv7
    code TEXT NOT NULL UNIQUE,             -- the 6 digits the app shows
    secret_hash BLOB NOT NULL UNIQUE,
    app TEXT NOT NULL DEFAULT '',          -- as the app's `Authorization` header names it
    device TEXT NOT NULL DEFAULT '',
    device_id TEXT NOT NULL,               -- only this device signs in with the secret
    version TEXT NOT NULL DEFAULT '',
    address TEXT NOT NULL DEFAULT '',      -- where it was asked from
    created INTEGER NOT NULL,
    expires INTEGER NOT NULL,
    -- Once approved: the profile it signs in as, and who approved it.
    account_id BLOB REFERENCES accounts (id) ON DELETE CASCADE,
    profile_id BLOB REFERENCES profiles (id) ON DELETE CASCADE,
    approved_by BLOB REFERENCES profiles (id) ON DELETE CASCADE,
    approved INTEGER,
    -- The network a Quick Connect code was asked from (an IPv4 address's /24,
    -- an IPv6 address's /48; empty when unknown): codes waiting are bounded
    -- per network, so a flood from one can't use up everyone's.
    network TEXT NOT NULL DEFAULT '',
    -- Asked from away from home (not a local network's address): only these
    -- count toward the bound on codes waiting in all.
    away INTEGER NOT NULL DEFAULT 1,
    path_home INTEGER                      -- as sessions' is, for the token it gives
);

CREATE INDEX quick_connect_requests_by_expiry ON quick_connect_requests (expires);

CREATE INDEX quick_connect_requests_by_network ON quick_connect_requests (network);


-- The Jellyfin-compatible API's settings (Settings → Other apps): Quick
-- Connect, on by default.
CREATE TABLE jellyfin_settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    quick_connect INTEGER NOT NULL DEFAULT 1,
    -- Answering Jellyfin apps that look for servers on the local network
    -- (jellyfin.md#discovery), on UDP 7359: on by default, turned off in
    -- Settings → Other apps.
    discovery INTEGER NOT NULL DEFAULT 1
);

INSERT INTO jellyfin_settings (id) VALUES (1);


-- App passwords (accounts.md#apps-and-tools). A
-- profile makes one for itself in the web client, named for the app it's
-- for ("Home Assistant"); typed as the password in a Jellyfin app's
-- name-and-password sign-in, it signs in to a Jellyfin token for that
-- profile. The password is shown once: only its SHA-256 is kept (it is 120
-- random bits, so a slow hash adds nothing). Kept in backups, as accounts'
-- passwords are; the tokens it signed in to aren't.
CREATE TABLE app_passwords (
    id BLOB PRIMARY KEY NOT NULL,          -- UUIDv7
    password_hash BLOB NOT NULL UNIQUE,
    account_id BLOB NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    profile_id BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    name TEXT NOT NULL,                    -- what it's for, as its profile named it
    created INTEGER NOT NULL,
    last_used INTEGER                      -- its last sign-in; none before the first
);

CREATE INDEX app_passwords_by_account ON app_passwords (account_id);

CREATE INDEX app_passwords_by_profile ON app_passwords (profile_id);


-- Single sign-on (accounts.md#the-identity-layer) ----------------------------
--
-- The providers people sign in through, and the links from each provider's
-- people to accounts here. The settings show one provider of each kind;
-- the schema allows several.

-- A way in besides a password: its kind (`oidc`; `tailscale` later) and its
-- settings. A provider is code in Bosh: there are no plugins.
CREATE TABLE sign_in_providers (
    id BLOB PRIMARY KEY NOT NULL,          -- UUIDv7; a new issuer is a new provider
    kind TEXT NOT NULL,                    -- 'oidc'
    name TEXT NOT NULL,                    -- for its button: "Sign in with <name>"
    enabled INTEGER NOT NULL DEFAULT 1,    -- off keeps the settings and the links
    -- The kind's own settings, as JSON (an OpenID Connect provider's issuer
    -- and client id).
    settings TEXT NOT NULL DEFAULT '{}',
    -- This server's saved address, where sign-ins through it start and end
    -- and where linking and confirming happen (accounts.md#openid-connect).
    address TEXT NOT NULL DEFAULT '',
    -- Its client secret, a secret of the server's, sealed with a key from
    -- secret.key (ops.md#keys); never shown again.
    secret_nonce BLOB,
    secret_sealed BLOB,
    -- Who gets an account at a first sign-in: 'nobody', 'anyone' or 'group'
    -- (new_accounts_group), and what they start with, as JSON
    -- (accounts::sso::StartingLimits). Always members.
    new_accounts TEXT NOT NULL DEFAULT 'nobody',
    new_accounts_group TEXT,
    new_accounts_limits TEXT NOT NULL DEFAULT '{}',
    -- People in this group are administrators while it says so: a grant
    -- of 4 hours from its last answer, never a stored role.
    admin_group TEXT,
    -- Signing out of Bosh signs out at the provider too, where it can.
    sign_out_there INTEGER NOT NULL DEFAULT 0,
    -- How it last answered: 'working', 'unreachable' or 'turned_down', and when.
    state TEXT,
    state_at INTEGER,
    created INTEGER NOT NULL,
    -- The server's environment can set the provider
    -- (accounts.md#from-the-environment). Links belong to a provider's row,
    -- so one it sets has a row too, without its client secret. `saved` is 1
    -- when Settings saved the provider, 0 when only the environment ever set
    -- it. `in_use` is 0 while another provider of its kind is used instead:
    -- its links are kept, and sign nobody in.
    saved INTEGER NOT NULL DEFAULT 1,
    in_use INTEGER NOT NULL DEFAULT 1
);


-- An identity at a provider, linked to one account. The subject is the
-- provider's stable id for the person (OpenID Connect's `sub`), never an
-- email address or a name.
CREATE TABLE sign_in_links (
    id BLOB PRIMARY KEY NOT NULL,          -- UUIDv7
    provider_id BLOB NOT NULL REFERENCES sign_in_providers (id) ON DELETE CASCADE,
    subject TEXT NOT NULL,
    account_id BLOB NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    name TEXT NOT NULL DEFAULT '',         -- the provider's name for them, as last said ("Linked as priya")
    created INTEGER NOT NULL,
    last_used INTEGER,
    -- Administration by the provider's group: until when it lasts.
    admin_until INTEGER,
    -- Whether the provider's last sign-in used a second factor (its `amr`):
    -- kept, and not read yet.
    second_factor INTEGER NOT NULL DEFAULT 0,
    UNIQUE (provider_id, subject),
    UNIQUE (provider_id, account_id)
);

CREATE INDEX sign_in_links_by_account ON sign_in_links (account_id);


-- Two-step sign-in (accounts.md#two-step-sign-in) and passkeys ---------------

-- An account's two-step sign-in: a row while it's on. The authenticator
-- app's secret is sealed with a key from secret.key (ops.md#keys), bound
-- to the account; a code works once (the step of the last one taken is
-- kept). Its columns are NULL for an account whose second steps are its
-- passkeys alone.
CREATE TABLE two_step (
    account_id BLOB PRIMARY KEY NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    created INTEGER NOT NULL,              -- when it was turned on
    app_nonce BLOB,
    app_sealed BLOB,
    app_added INTEGER,                     -- when the app was set up
    app_last_step INTEGER NOT NULL DEFAULT -1,
    -- Wrong codes in a row: at 100 the app's codes stop, until an app is
    -- set up again, and only a recovery code (or a passkey) follows the
    -- password.
    wrong_in_a_row INTEGER NOT NULL DEFAULT 0,
    -- Turned on by Require, with its passkeys as its second step: its ten
    -- recovery codes are made and shown at its next sign-in.
    recovery_codes_due INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;


-- Ten recovery codes while two-step is on, each used once: only their
-- SHA-256 (with the account's id), as they're 80 random bits.
CREATE TABLE recovery_codes (
    account_id BLOB NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    code_hash BLOB NOT NULL,
    PRIMARY KEY (account_id, code_hash)
) WITHOUT ROWID;


-- How people sign in, server-wide: two-step sign-in required of every
-- account with a password, and whether passwords sign in to the web
-- client (off only while single sign-on is on). One row.
CREATE TABLE sign_in_settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    two_step_required INTEGER NOT NULL DEFAULT 0,
    password_sign_in INTEGER NOT NULL DEFAULT 1,
    -- Where passkeys belong (accounts.md#passkeys): the address they're made
    -- and used at, and its name (the WebAuthn relying party's id). None until
    -- one is chosen, or Bosh has an address (away_address).
    passkeys_address TEXT,
    passkeys_rp_id TEXT,
    -- 1 when the owner chose another address for passkeys than Bosh's: they
    -- stay at it when Bosh's changes.
    passkeys_own_address INTEGER NOT NULL DEFAULT 0
);

INSERT INTO sign_in_settings (id) VALUES (1);


-- An account's passkeys, at most 10 each. What's kept is webauthn-rs's
-- record of it (its public key, its counter and its flags), never anything
-- that could sign in by itself. A passkey works only at the name it was
-- made at (`rp_id`): one made at a name passkeys no longer belong to stays
-- listed, so it can be removed, and signs in nowhere.
CREATE TABLE passkeys (
    id BLOB PRIMARY KEY NOT NULL,
    account_id BLOB NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    -- The authenticator's id for it: one account's only.
    credential_id BLOB NOT NULL UNIQUE,
    rp_id TEXT NOT NULL,
    name TEXT NOT NULL,
    credential TEXT NOT NULL,              -- webauthn-rs's Passkey, as JSON
    added INTEGER NOT NULL,
    last_used INTEGER,
    -- The session it last signed in, for "used to sign in here".
    last_session BLOB
) WITHOUT ROWID;

CREATE INDEX passkeys_by_account ON passkeys (account_id);


-- The devices an account has signed in on, so a sign-in on another is told
-- of (notifications.md#security-notifications). Forgetting a session mustn't make its
-- next sign-in look like a new browser. Only a hash of the browser cookie
-- or app's device id is kept.
CREATE TABLE sign_in_devices (
    account BLOB NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    device BLOB NOT NULL,
    seen INTEGER NOT NULL,
    PRIMARY KEY(account, device)
);

CREATE INDEX sign_in_devices_age ON sign_in_devices(seen);


-- An account's email address (accounts.md#account-email), private to its main
-- profile. Every new pending address replaces its link.
CREATE TABLE account_email (
    account_id BLOB PRIMARY KEY NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    verified TEXT,
    pending TEXT,
    digest BLOB,
    expires INTEGER,
    failed INTEGER NOT NULL DEFAULT 0
);


-- ==========================================================================
-- Limits (accounts.md#limits)
-- ==========================================================================

-- Each profile's limits (accounts.md#limits), as the
-- administrator or the account's main profile set them. Read whole for a
-- profile and turned into what the catalog's queries filter on, so the
-- limits themselves are a JSON value: nothing filters or sorts on them.
-- No row is no limits. Administrators' profiles have none, whatever a
-- row says.
CREATE TABLE profile_limits (
    profile_id        BLOB PRIMARY KEY NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    -- {"libraries": [...] | null, "age": {...} | null, "unrated": bool,
    --  "hidden": [...], "shown": [...], "show": "as_well" | "instead", ...}
    limits            TEXT NOT NULL,
    updated           INTEGER NOT NULL
) WITHOUT ROWID;


-- ==========================================================================
-- Playback (playback.md)
-- ==========================================================================

-- The quality a profile last chose on each of its devices
-- (playback.md#quality). A device without one plays at Automatic. The
-- profile and the device are plain columns, as the catalog's people's
-- data is: the device id is the player's own word.
CREATE TABLE playback_qualities (
    profile_id BLOB NOT NULL,
    device_id BLOB NOT NULL,
    quality TEXT NOT NULL,      -- original, auto, 30m, 15m, 20m, 12m, 8m, 4m, 2m
    chosen INTEGER NOT NULL,    -- unix seconds
    PRIMARY KEY (profile_id, device_id)
) WITHOUT ROWID;

CREATE INDEX playback_qualities_by_time ON playback_qualities (profile_id, chosen);


-- The server's playback settings (web.md#administration,
-- Settings → Playback). One row.
CREATE TABLE playback_settings (
    id                INTEGER PRIMARY KEY CHECK (id = 1),
    -- The limits an administrator set; NULL follows the transcoder's
    -- hardware (playback.md#the-transcoder).
    video_conversions INTEGER,
    streams           INTEGER,
    -- Whether video is converted for devices that can't play it (0 or 1).
    convert_video     INTEGER NOT NULL DEFAULT 1,
    -- Picture subtitles a player can't draw: `burn` or `off`.
    picture_subtitles TEXT NOT NULL DEFAULT 'burn',
    -- The disk budget for converted downloads' `conversions/`
    -- (playback.md#converted-downloads, Settings → Playback), in GB
    -- (1,000,000,000 bytes). Past it, a new conversion first evicts the
    -- oldest file no device is collecting.
    conversions_budget_gb INTEGER NOT NULL DEFAULT 50,
    -- When a disk counts as low (ops.md#disk-space): less free than this many
    -- GB (1,000,000,000 bytes), or than this share of it in percent,
    -- whichever is less.
    low_disk_gb INTEGER NOT NULL DEFAULT 5,
    low_disk_percent INTEGER NOT NULL DEFAULT 5
);

INSERT INTO playback_settings (id) VALUES (1);


-- The devices plays are on, as the app that asked to play named them,
-- written as each play is asked for: what History's rows say. Kept for each
-- profile a device plays as, not by its id alone: browsers of two accounts
-- may say the same id.
CREATE TABLE play_devices (
    profile_id BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    id BLOB NOT NULL,                      -- playback's id for the device
    kind TEXT NOT NULL,                    -- browser, jellyfin, cast, airplay
    name TEXT NOT NULL,
    app TEXT NOT NULL DEFAULT '',
    app_version TEXT NOT NULL DEFAULT '',
    seen INTEGER NOT NULL,
    PRIMARY KEY (profile_id, id)
) WITHOUT ROWID;


-- How long plays are kept: 3, 12 or 24 months, or NULL for good. One
-- row; none is a year.
CREATE TABLE history_settings (
    id INTEGER PRIMARY KEY NOT NULL CHECK (id = 1),
    keep_months INTEGER CHECK (keep_months IS NULL OR keep_months IN (3, 12, 24))
);


-- The dashboard's minutes (ops.md#metrics). What Bosh sent is kept for each
-- minute whether or not the processor and memory could be read in it: on a
-- computer where they can't, the network chart still fills.
CREATE TABLE server_minutes (
    minute INTEGER PRIMARY KEY NOT NULL,   -- the minute's start
    cpu_computer REAL,                     -- 0 to 100, a share of every core; NULL unread
    cpu_bosh REAL,
    memory_used INTEGER,                   -- bytes
    memory_total INTEGER,
    memory_bosh INTEGER,
    streams INTEGER NOT NULL,              -- sessions through the transcoder, at most
    video INTEGER NOT NULL,                -- of them converting video, at most
    hardware INTEGER NOT NULL,             -- of those, with the hardware, at most
    sent_home INTEGER,                     -- bytes sent at home and away
    sent_away INTEGER
) WITHOUT ROWID;


-- When background work that can wait runs
-- (scanning.md#background-work, Settings → Libraries → Background work).
-- One row, for the whole server.
CREATE TABLE quiet_hours (
    id                INTEGER PRIMARY KEY CHECK (id = 1),
    -- The administrator's own hours, from and to, on the server's clock
    -- (0 to 23, `to` not included); both NULL while they're learned from
    -- when things play.
    from_hour         INTEGER CHECK (from_hour BETWEEN 0 AND 23),
    to_hour           INTEGER CHECK (to_hour BETWEEN 0 AND 23),
    CHECK ((from_hour IS NULL) = (to_hour IS NULL))
);

INSERT INTO quiet_hours (id) VALUES (1);


-- An account's devices (playback.md#an-accounts-devices): every signed-in
-- browser, as it connects, and each Jellyfin app, and which of them keep
-- downloads (`keeps`): a browser's web client on a secure address with its
-- service worker, later a native app. Keyed by the account and the device's
-- own id, the one it plays with, so one account's word about a device never
-- reaches another's. Its one name, the one the person gave it (`chosen`), is
-- shown wherever it's listed: the cast menu, Downloads, Activity and the
-- queue.
CREATE TABLE account_devices (
    account_id BLOB NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    id BLOB NOT NULL,
    name TEXT NOT NULL,                    -- as the person sees it: "iPhone, Safari"
    keeps INTEGER NOT NULL,                -- 1 while it says it can keep downloads
    seen INTEGER NOT NULL,                 -- its last check-in, or when it said so
    -- The name the person gave a device, kept apart from the one it sends of
    -- itself (`name`), which never replaces it; NULL for its own.
    chosen TEXT,
    -- 1 when the device removes a download once it's watched there.
    remove_watched INTEGER NOT NULL DEFAULT 0,
    -- A Jellyfin app's device (jellyfin.md#downloads): the app, as it names
    -- itself ("Swiftfin"); NULL for a browser. One a profile's downloads may be
    -- limited to, which never collects converted downloads (`keeps` is 0).
    app TEXT,
    -- The app's own `DeviceId`, as it signs in with it: removing the device
    -- signs the app out there (jellyfin.md#downloads). NULL for a browser.
    app_device_id TEXT,
    -- The latest naming of it, from account_device_names.
    version INTEGER NOT NULL DEFAULT 0,
    -- The video a browser says it plays from a file it keeps, beyond the
    -- H.264 every one does (playback.md#converted-downloads): a JSON array of
    -- `hevc` and `hevc10`. NULL where it hasn't said: none.
    decodes TEXT,
    PRIMARY KEY (account_id, id)
) WITHOUT ROWID;


-- Which naming of an account's device is the latest
-- (playback.md#an-accounts-devices): each time the person names a device,
-- or removes one, takes the next version here, and a device's record holds
-- its latest. The names shown while devices are connected go by it, so an
-- older one arriving late never replaces a newer. Kept apart from the
-- records so it never goes back: a device removed, then recorded and named
-- again, goes on from here.
CREATE TABLE account_device_names (
    id INTEGER PRIMARY KEY NOT NULL CHECK (id = 1),
    version INTEGER NOT NULL
);

INSERT INTO account_device_names (id, version) VALUES (1, 0);


-- Converted downloads and the download queue
-- (playback.md#converted-downloads). Nothing here is in backups' interest:
-- files are made again on request.
--
-- A converted file, shared by every download of the same copy at the
-- same size with the same audio track and picture subtitle burned in.
-- Kept in `conversions/` as `{id}.mp4`, its text subtitles beside as
-- `{id}.{track}.vtt`.
CREATE TABLE download_files (
    id BLOB PRIMARY KEY NOT NULL,
    copy_id BLOB NOT NULL,                 -- no reference: a copy gone fails a conversion not yet made
    size TEXT NOT NULL,                    -- the ladder's rung: 1080p, 720p, 540p, 360p
    audio INTEGER NOT NULL,                -- the copy's audio stream, by index
    burned INTEGER NOT NULL,               -- the picture subtitle burned in, by index; -1 for none
    -- queued, converting, ready or failed.
    state TEXT NOT NULL,
    progress REAL NOT NULL DEFAULT 0,      -- 0 to 1, while converting
    bytes INTEGER,                         -- once ready
    chunks TEXT,                           -- once ready: a JSON array of each 8 MiB chunk's SHA-256, in hex
    subtitles TEXT NOT NULL DEFAULT '[]',  -- once ready: a JSON array of the text tracks beside it
    error TEXT,                            -- why it failed
    created INTEGER NOT NULL,
    ready INTEGER,
    -- The profile whose turn queued its conversion, as Upkeep
    -- (playback.md#converted-downloads); NULL for one queued as Waiting.
    turn_of BLOB,
    -- Since when a conversion waits for a disk that can't hold its file even
    -- with every other converted file gone; it fails after a day of it.
    no_room_since INTEGER,
    -- A converted file is kept once no download needs it, so another
    -- download of the same kind, for another device, takes it without a
    -- second conversion: this is when the last download that needed it reached its device or
    -- ended; NULL while one needs it. A kept file goes first to keep to the
    -- budget or for disk space, oldest kept first, and after 30 days.
    kept INTEGER,
    -- The copy's file it was made from, as it was then: its id, size and
    -- time, `{file}:{size}:{modified}`. A kept file whose copy's file is no
    -- longer so (replaced, or written again) isn't taken, and goes.
    source TEXT,
    -- When a download's file was first seen converting, this time (ms since
    -- 1970), and how far it had come then, so how long it has left is said
    -- from the rate it has gone at since (playback.md#converted-downloads);
    -- NULL until the transcoder says it has begun.
    started INTEGER,
    started_progress REAL,
    -- What a converted file's video needs of its device, named as in
    -- `account_devices.decodes`, where it was copied as it is: NULL for H.264.
    video TEXT,
    UNIQUE (copy_id, size, audio, burned)
);

-- Files by when they were made, for the grace period and the budget.
CREATE INDEX download_files_by_ready ON download_files (state, ready);

CREATE INDEX download_files_by_kept ON download_files (kept) WHERE kept IS NOT NULL;


-- A download: one profile's request for a converted file, for a device.
CREATE TABLE downloads (
    id BLOB PRIMARY KEY NOT NULL,
    account_id BLOB NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    profile_id BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    device_id BLOB,                        -- the device it's for; NULL for any of the account's
    work_id BLOB NOT NULL,                 -- no reference: a work gone is removed from its device
    copy_id BLOB NOT NULL,
    size TEXT NOT NULL,
    audio INTEGER NOT NULL,
    burned INTEGER NOT NULL,
    subtitles TEXT NOT NULL DEFAULT '[]',  -- the text tracks asked for beside it, by index
    file_id BLOB REFERENCES download_files (id) ON DELETE SET NULL,
    -- queued, converting, ready, collecting, on_device, expired, waiting
    -- or failed.
    state TEXT NOT NULL,
    error TEXT,                            -- failed: conversion, copy_gone, not_allowed, device
    remove INTEGER NOT NULL DEFAULT 0,     -- 1 when its device is to remove it at its next check-in
    asked INTEGER NOT NULL,
    ready INTEGER,
    collected INTEGER,
    fetched INTEGER,                       -- when its device last asked for a chunk
    fetched_to INTEGER NOT NULL DEFAULT 0, -- the furthest byte its device has asked for
    seen INTEGER,                          -- last renewed by its device's check-in
    ended INTEGER,                         -- when it expired or failed
    bytes INTEGER,                         -- the file's size, kept once it's on the device
    -- Whether a download holds something on the server
    -- (playback.md#converted-downloads): queued, converting, ready, collecting
    -- or waiting. Counted against a profile's downloads, and keeping its file.
    -- Said once here for every query that asks, as `State::holds` says it in
    -- the code.
    holds INTEGER NOT NULL
    GENERATED ALWAYS AS (state IN ('queued', 'converting', 'ready', 'collecting', 'waiting')) VIRTUAL,
    -- What it was asked with, for Try again to ask the same
    -- (playback.md#converted-downloads). The columns above say what it was
    -- made of, which can be less: the usual tracks, a smaller size, a copy
    -- the server chose.
    ask_size TEXT,
    ask_copy BLOB,                         -- where one was named; NULL where the server chose
    ask_audio TEXT,                        -- the language; NULL for the profile's usual
    ask_subtitles TEXT                     -- the languages, a JSON array, empty for none; NULL for the usual
);

CREATE INDEX downloads_by_profile ON downloads (profile_id, asked);

CREATE INDEX downloads_by_file ON downloads (file_id);

-- Ended downloads, by when they ended: removed 30 days after.
CREATE INDEX downloads_by_ended ON downloads (ended) WHERE ended IS NOT NULL;


-- The keys a download's file is fetched at, one given at each check-in:
-- only each key's SHA-256, with when it ends. They open the file only
-- while the download is ready or being collected.
CREATE TABLE download_keys (
    hash BLOB PRIMARY KEY NOT NULL,
    download_id BLOB NOT NULL REFERENCES downloads (id) ON DELETE CASCADE,
    expires INTEGER NOT NULL
) WITHOUT ROWID;

CREATE INDEX download_keys_by_download ON download_keys (download_id);


-- ==========================================================================
-- Casting (casting.md)
-- ==========================================================================

-- Casting to Google Cast and AirPlay devices (casting.md).
--
-- Settings → Network. One row: casting is off until an administrator turns
-- it on.
CREATE TABLE cast_settings (
    id      INTEGER PRIMARY KEY CHECK (id = 1),
    casting INTEGER NOT NULL DEFAULT 0      -- 0 or 1
);

INSERT INTO cast_settings (id) VALUES (1);


-- Devices an administrator added by address, for networks mDNS doesn't
-- cross: checked as they were added, and kept until forgotten.
CREATE TABLE cast_devices (
    id        BLOB PRIMARY KEY NOT NULL,    -- UUIDv7
    address   TEXT NOT NULL UNIQUE,         -- the IP address and port it answered on
    protocol  TEXT NOT NULL,                -- 'cast' or 'airplay'
    device_id TEXT NOT NULL,                -- the id it announces
    name      TEXT NOT NULL,
    model     TEXT,
    added     INTEGER NOT NULL
);


-- The server's pairings with AirPlay devices: the device's pairing id and
-- public key, sealed (XChaCha20-Poly1305, under a key derived from
-- secret.key) and bound to the device's id. Kept until forgotten.
CREATE TABLE cast_airplay_pairings (
    device_id TEXT PRIMARY KEY NOT NULL,    -- the id the device announces
    name      TEXT NOT NULL,                -- its name when paired
    nonce     BLOB NOT NULL,
    sealed    BLOB NOT NULL,
    paired    INTEGER NOT NULL
);


-- ==========================================================================
-- Live TV (live.md)
-- ==========================================================================

-- Live TV's providers, groups, feeds and channels, its guides, and each
-- profile's favorites, pins and recently watched (live.md). A provider is a
-- connection (`connections`) with the LiveProvider role; its address and
-- credentials stay there, as secrets.
--
-- How Live TV uses each provider, in the administrators' order.
CREATE TABLE live_providers (
    connection_id BLOB PRIMARY KEY NOT NULL REFERENCES connections (id) ON DELETE CASCADE,
    position INTEGER NOT NULL,              -- the administrators' order
    connection_limit INTEGER,               -- set by hand; null: the provider's own
    reserve INTEGER NOT NULL DEFAULT 0,     -- connections kept for local viewers
    sort_groups INTEGER NOT NULL DEFAULT 0, -- Sort groups A to Z
    refresh_hours INTEGER NOT NULL DEFAULT 24,
    large INTEGER NOT NULL DEFAULT 0,       -- its first refresh was large
    choosing INTEGER NOT NULL DEFAULT 0,    -- large, and nothing chosen yet
    subscription TEXT,                      -- 'active', 'trial', 'expired', 'disabled'
    expires INTEGER,                        -- ms since 1970
    refreshed INTEGER,                      -- its lineup's last refresh, ms
    refresh_error TEXT,                     -- why the last refresh failed, an i18n key
    -- The XMLTV connection made for the guide its playlist names.
    header_guide BLOB REFERENCES connections (id) ON DELETE SET NULL,
    -- The playlist's guide was made once: one an administrator removes
    -- isn't made again.
    header_guide_offered INTEGER NOT NULL DEFAULT 0,
    added INTEGER NOT NULL,
    -- A provider whose feeds come from a tuner, as its capabilities say: its
    -- channels are matched to a guide's stations by number and call sign.
    -- Kept at each refresh; until then, the only tuner there is.
    tuner INTEGER NOT NULL DEFAULT 0,
    -- Refreshes that failed in a row, and when the last did: the next is
    -- tried later each time, not at every due check.
    failures INTEGER NOT NULL DEFAULT 0,
    failed INTEGER,
    -- The guide a playlist names that didn't open: how many times in a row,
    -- when it was last tried, and which address (the SHA-256, as hex, of its
    -- scheme, host, port and path: never its credentials or query). It's
    -- tried again later each time; a playlist that names another is tried at
    -- once.
    header_guide_failures INTEGER NOT NULL DEFAULT 0,
    header_guide_tried INTEGER,
    header_guide_tried_address TEXT
) STRICT;


-- Groups, as people see them: one for each cleaned name and region, from
-- any provider, until an administrator renames or merges them.
CREATE TABLE live_groups (
    id BLOB PRIMARY KEY NOT NULL,           -- UUIDv7
    name TEXT NOT NULL,                     -- cleaned of its region, or as renamed
    region TEXT,                            -- 'UK', from the prefix cleaned off
    renamed INTEGER NOT NULL DEFAULT 0,
    hidden INTEGER NOT NULL DEFAULT 0,
    is_new INTEGER NOT NULL DEFAULT 0,      -- a large provider's, since the choice
    start_here INTEGER NOT NULL DEFAULT 0,  -- where profiles without pins start
    admin_position INTEGER,                 -- the administrators' order, if dragged
    rank INTEGER NOT NULL DEFAULT 0,        -- its place in Group order
    channels INTEGER NOT NULL DEFAULT 0     -- its shown channels
) STRICT;

CREATE INDEX live_groups_rank ON live_groups (rank);


-- Each provider's group names, and the group each is part of.
CREATE TABLE live_group_sources (
    provider BLOB NOT NULL REFERENCES live_providers (connection_id) ON DELETE CASCADE,
    source_name TEXT NOT NULL,              -- as the provider names it, '' for none
    group_id BLOB NOT NULL REFERENCES live_groups (id) ON DELETE CASCADE,
    position INTEGER NOT NULL,              -- in the provider's order
    missing_since INTEGER,
    -- A large provider's group left out of its choice, though another
    -- provider lists it too: the group stays as it was for the other, and this
    -- provider's feeds in it aren't shown.
    left_out INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (provider, source_name)
) STRICT;

CREATE INDEX live_group_sources_group ON live_group_sources (group_id);


-- Channels: one or more feeds of one channel, with one name, number, logo,
-- group and guide. `name`, `number`, `group_id` and `logo_*` are what
-- applies, from the first feed or as set by hand (`set_*`).
CREATE TABLE live_channels (
    id BLOB PRIMARY KEY NOT NULL,           -- UUIDv7
    name TEXT NOT NULL,
    number TEXT,
    number_key INTEGER,                     -- the number, to sort by
    group_id BLOB REFERENCES live_groups (id) ON DELETE SET NULL,
    set_name TEXT,
    set_number TEXT,
    set_group BLOB REFERENCES live_groups (id) ON DELETE SET NULL,
    hidden INTEGER NOT NULL DEFAULT 0,      -- by hand
    -- The guide chosen by hand, and the one that applies.
    set_guide BLOB REFERENCES connections (id) ON DELETE SET NULL,
    set_guide_channel TEXT,
    guide BLOB REFERENCES connections (id) ON DELETE SET NULL,
    guide_channel TEXT,
    logo_provider BLOB,                     -- whose feed's logo it shows
    logo_url TEXT,                          -- that logo, fetched through its provider
    logo_hash TEXT,                         -- in blobs/, once fetched and checked
    quality TEXT,                           -- the best of its feeds'
    shown INTEGER NOT NULL DEFAULT 0,       -- not hidden, in a shown group, with a feed
    offline INTEGER NOT NULL DEFAULT 0,     -- every feed missing or offline
    rank INTEGER NOT NULL DEFAULT 0,        -- its place: group, number, name
    created INTEGER NOT NULL,
    -- For searching channels by name (jellyfin.md#live-tv): the name in
    -- lower case as Rust writes it, so capitals beyond ASCII match, which
    -- SQLite's lower() leaves as they are.
    search_name TEXT,
    -- Channels' names cleaned of their region, as groups' are
    -- (live.md#channels-and-feeds): "CA| A&E HD" is "A&E HD", region CA. The
    -- provider's own name stays on the feeds (`live_feeds.name`), and matching
    -- and search read that.
    -- 'CA', from the prefix cleaned off; NULL when renamed
    region TEXT,
    -- Another shown channel has the same name from another region ("BBC 1 HD"
    -- from UK and from CA): people are shown the region beside it.
    twin INTEGER NOT NULL DEFAULT 0,
    -- The plate a channel's logo sits on (live.md#logos), read from the logo's
    -- outer edge once it's fetched: 'dark', 'light', 'panel' or 'mid'. NULL
    -- until it's fetched.
    logo_plate TEXT
) STRICT;

CREATE INDEX live_channels_rank ON live_channels (shown, rank);

CREATE INDEX live_channels_group ON live_channels (group_id, rank);

-- The lineup editor's list (live.md#the-lineup), quick on
-- a large lineup. Every channel in lineup order, a page read without
-- sorting them all; a provider's channels, found from its feeds; and how
-- many channels of each state, counted from an index rather than the
-- channels' rows.
CREATE INDEX live_channels_order ON live_channels (rank);

CREATE INDEX live_channels_state ON live_channels (shown, offline, guide);


-- Feeds: one provider's stream of one channel. Kept by the provider's own
-- id, so choices by hand survive refreshes.
CREATE TABLE live_feeds (
    provider BLOB NOT NULL REFERENCES live_providers (connection_id) ON DELETE CASCADE,
    feed_id TEXT NOT NULL,
    name TEXT NOT NULL,
    number TEXT,
    source_group TEXT NOT NULL DEFAULT '',
    logo TEXT,
    guide_id TEXT,
    quality TEXT,
    divider INTEGER NOT NULL DEFAULT 0,
    position INTEGER NOT NULL,
    missing_since INTEGER,
    offline_since INTEGER,
    channel_id BLOB REFERENCES live_channels (id) ON DELETE SET NULL,
    -- Put in its channel by hand (merged, split off, kept apart): never
    -- moved by a refresh.
    pinned INTEGER NOT NULL DEFAULT 0,
    -- When a feed was tuned and gave nothing (no answer, a 404, no data):
    -- offline until it plays, tried again in the background. Apart from
    -- `offline_since`, which a lapsed account sets and a refresh clears.
    unplayable_since INTEGER,
    -- When a feed that didn't play was last tried again in the background.
    unplayable_tried INTEGER,
    PRIMARY KEY (provider, feed_id)
) STRICT;

CREATE INDEX live_feeds_channel ON live_feeds (channel_id);

CREATE INDEX live_feeds_group ON live_feeds (provider, source_group);

CREATE INDEX live_feeds_provider_channel ON live_feeds (provider, channel_id);


-- Channels kept apart for good, for the lineup editor to show and undo.
CREATE TABLE live_apart (
    channel_a BLOB NOT NULL REFERENCES live_channels (id) ON DELETE CASCADE,
    channel_b BLOB NOT NULL REFERENCES live_channels (id) ON DELETE CASCADE,
    PRIMARY KEY (channel_a, channel_b)
) STRICT;


-- Guides: every connection with the GuideSource role Live TV reads.
CREATE TABLE live_guides (
    connection_id BLOB PRIMARY KEY NOT NULL REFERENCES connections (id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    refreshed INTEGER,
    refresh_error TEXT,
    failures INTEGER NOT NULL DEFAULT 0,
    failed INTEGER
) STRICT;


CREATE TABLE live_guide_channels (
    guide BLOB NOT NULL REFERENCES live_guides (connection_id) ON DELETE CASCADE,
    channel TEXT NOT NULL,                  -- the guide's own id
    name TEXT NOT NULL,
    match_key TEXT NOT NULL,                -- its name, for matching feeds by name
    call_sign TEXT,                         -- a broadcast station's: "WLS"
    numbers TEXT NOT NULL DEFAULT '[]',     -- JSON: the numbers it's on, "7.1"
    affiliate TEXT,
    -- A guide channel's other names (an XMLTV channel's other display names),
    -- as match keys, JSON: they match feeds by name too.
    other_keys TEXT NOT NULL DEFAULT '[]',
    PRIMARY KEY (guide, channel)
) STRICT;

CREATE INDEX live_guide_channels_key ON live_guide_channels (match_key);


CREATE TABLE live_programs (
    guide BLOB NOT NULL REFERENCES live_guides (connection_id) ON DELETE CASCADE,
    channel TEXT NOT NULL,
    start INTEGER NOT NULL,
    stop INTEGER NOT NULL,
    title TEXT NOT NULL,
    subtitle TEXT,
    description TEXT,
    categories TEXT NOT NULL DEFAULT '[]',  -- JSON
    season INTEGER,
    episode INTEGER,
    year INTEGER,
    series_id TEXT,
    episode_id TEXT,
    original_air_date TEXT,
    new INTEGER NOT NULL DEFAULT 0,
    live INTEGER NOT NULL DEFAULT 0,
    rating TEXT,
    -- The refresh that last read it: older ones go when a refresh ends.
    seen INTEGER NOT NULL DEFAULT 0,
    -- The work a program is of (catalog.md#works), where matching found one
    -- (a plain column: works are the catalog's);
    -- `matched` is the refresh it was last tried in, so a program the guide
    -- changes is tried again.
    work_id BLOB,
    matched INTEGER NOT NULL DEFAULT 0,
    -- The title in lower case as Rust writes it, as channels' `search_name`.
    search_title TEXT,

    PRIMARY KEY (guide, channel, start)
) STRICT, WITHOUT ROWID;

-- A series rule finds its airings by title or by the guide's series id.
CREATE INDEX live_programs_title ON live_programs (title COLLATE NOCASE);

CREATE INDEX live_programs_series ON live_programs (series_id) WHERE series_id IS NOT NULL;


-- Live TV's settings: one row.
CREATE TABLE live_settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    days_ahead INTEGER NOT NULL DEFAULT 7,
    -- The pause buffer every tuner keeps (live.md#tuning): 1 to 60 minutes, held on disk in
    -- the cache, at most this many megabytes a tuner.
    buffer_minutes INTEGER NOT NULL DEFAULT 5,
    buffer_megabytes INTEGER NOT NULL DEFAULT 4096,
    -- Where recordings are written; null for `recordings` in the data folder.
    recordings_folder TEXT,
    -- For Jellyfin's apps (jellyfin.md#live-tv): which
    -- channels they list, set in Settings → Live TV. 'all': every channel the
    -- profile may watch; 'favorites_and_pins': only its Favorites and the
    -- channels of its pinned groups (or, until it pins any, of the groups its
    -- administrators picked to start on).
    jellyfin_channels TEXT NOT NULL DEFAULT 'all'
    CHECK (jellyfin_channels IN ('all', 'favorites_and_pins'))
) STRICT;

INSERT INTO live_settings (id) VALUES (1);

-- Each profile's own: kept with its other data, gone with it.
CREATE TABLE live_favorites (
    profile_id BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    channel_id BLOB NOT NULL REFERENCES live_channels (id) ON DELETE CASCADE,
    added INTEGER NOT NULL,
    PRIMARY KEY (profile_id, channel_id)
) STRICT;


CREATE TABLE live_pins (
    profile_id BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    group_id BLOB NOT NULL REFERENCES live_groups (id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    PRIMARY KEY (profile_id, group_id)
) STRICT;


CREATE TABLE live_recent (
    profile_id BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    channel_id BLOB NOT NULL REFERENCES live_channels (id) ON DELETE CASCADE,
    watched INTEGER NOT NULL,
    PRIMARY KEY (profile_id, channel_id)
) STRICT;


-- Recording rules: each a profile's, recording into one of its libraries.
CREATE TABLE live_rules (
    id BLOB PRIMARY KEY NOT NULL,           -- UUIDv7
    profile_id BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    library_id BLOB NOT NULL,               -- the catalog's: where copies go
    kind TEXT NOT NULL,                     -- 'program', 'series', 'new', 'movie'
    title TEXT NOT NULL,                    -- the program's or series' title, as the guide had it
    -- What it records: a series by the guide's series id, else by its
    -- title's match key; one program or movie by its key across airings.
    series_id TEXT,
    program_key TEXT,
    -- The airing it was made from: tried first.
    channel_id BLOB,
    start INTEGER,
    -- A series only on this channel; null for any channel.
    only_channel BLOB,
    padding_before INTEGER NOT NULL DEFAULT 0, -- ms
    padding_after INTEGER NOT NULL DEFAULT 0,  -- ms
    keep TEXT NOT NULL DEFAULT 'all',       -- 'all', 'latest', 'watched'
    keep_count INTEGER,                     -- for 'latest'
    priority INTEGER NOT NULL DEFAULT 0,    -- -2 lowest to 2 highest; 0 normal
    created INTEGER NOT NULL,
    -- What a rule records, as its profile can have it once: one program or
    -- movie by its program key, whatever its kind; a series, or its new
    -- episodes, by the guide's series id, else by its title (ASCII's case
    -- aside, as the schedule compares titles). With `only_channel`, the
    -- unique index below.
    rule_key TEXT NOT NULL DEFAULT '',
    -- When a one-program or movie rule with nothing left to record was asked
    -- for again, from another airing, and took it up (ms). What it recorded,
    -- deleted or had taken off before then no longer keeps it from recording
    -- the program again (live.md#as-built-recordings).
    picked_up INTEGER
) STRICT;

CREATE INDEX live_rules_profile ON live_rules (profile_id);

CREATE UNIQUE INDEX live_rules_one ON live_rules (profile_id, rule_key, IFNULL(only_channel, X''));


-- Recordings: what the rules want to record, scheduled ahead from the
-- guide, and what each became.
CREATE TABLE live_recordings (
    id BLOB PRIMARY KEY NOT NULL,           -- UUIDv7
    rule_id BLOB REFERENCES live_rules (id) ON DELETE SET NULL,
    profile_id BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    library_id BLOB NOT NULL,
    program_key TEXT NOT NULL,
    -- The catalog's work and the want the rule made of it.
    work_id BLOB,
    want_id BLOB,
    -- The airing: its channel and program, and the times recorded, padding
    -- included (ms since 1970).
    channel_id BLOB NOT NULL,
    channel_name TEXT NOT NULL,
    program_start INTEGER NOT NULL,
    program_stop INTEGER NOT NULL,
    start INTEGER NOT NULL,
    stop INTEGER NOT NULL,
    title TEXT NOT NULL,
    subtitle TEXT,
    description TEXT,
    season INTEGER,
    episode INTEGER,
    year INTEGER,
    -- 'scheduled', 'conflict' (it won't get a connection), 'recording',
    -- 'recorded', 'missed', 'failed', 'canceled', 'deleted'.
    state TEXT NOT NULL,
    -- Why it was missed, failed or is in conflict: an i18n key's last part.
    reason TEXT,
    -- The recordings that took its connections, as JSON ids.
    conflicts TEXT NOT NULL DEFAULT '[]',
    -- Another recording of the same work, which records it for both.
    shares BLOB,
    -- The airing it was moved from by a conflict.
    moved_from INTEGER,
    -- Its feed failed and part of it is missing.
    incomplete INTEGER NOT NULL DEFAULT 0,
    -- The file while it records (in the folder's `.partial`), then where
    -- it was imported, with the catalog's copy.
    path TEXT,
    size INTEGER,
    copy_id BLOB,
    started INTEGER,
    ended INTEGER,
    created INTEGER NOT NULL,
    -- Its program's categories from the guide, as JSON, so what it became
    -- can still be found by kind (news, kids, sports) once the guide moves on.
    categories TEXT NOT NULL DEFAULT '[]'
) STRICT;

CREATE INDEX live_recordings_rule ON live_recordings (rule_id, program_key);

CREATE INDEX live_recordings_state ON live_recordings (state, start DESC, id DESC);

CREATE INDEX live_recordings_profile ON live_recordings (profile_id, start DESC, id DESC);

CREATE INDEX live_recordings_work ON live_recordings (work_id) WHERE work_id IS NOT NULL;


-- How often each channel was watched in the home, a day at a time, for the
-- first look's "Watched most in your home this week" (live.md#a-large-lineup).
-- Not whose: only the home's count. Days are counted from 1970
-- (milliseconds / 86,400,000); those past a week go.
CREATE TABLE live_plays (
    channel_id BLOB NOT NULL REFERENCES live_channels (id) ON DELETE CASCADE,
    day INTEGER NOT NULL,
    plays INTEGER NOT NULL,
    PRIMARY KEY (channel_id, day)
) STRICT;


-- ==========================================================================
-- Integrations (integrations.md)
-- ==========================================================================

-- Connections to what's outside the server, their settings, and their
-- secrets, sealed with a key derived from secret.key
-- (integrations.md#settings-and-secrets).
--
-- One configured use of an integration: these settings, these secrets.
CREATE TABLE connections (
    id BLOB PRIMARY KEY NOT NULL,   -- UUIDv7
    integration TEXT NOT NULL,      -- 'local', 'xtream', 'tmdb'
    name TEXT NOT NULL,             -- what the owner calls it
    roles TEXT NOT NULL,            -- JSON array of the roles turned on
    config TEXT NOT NULL,           -- JSON object: the settings that aren't secret
    created INTEGER NOT NULL,
    updated INTEGER NOT NULL
);


-- Each secret setting, sealed (XChaCha20-Poly1305) under the connection's id
-- and the setting's name, so a sealed value can't be moved to another.
CREATE TABLE connection_secrets (
    connection_id BLOB NOT NULL REFERENCES connections (id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    nonce BLOB NOT NULL,
    sealed BLOB NOT NULL,
    PRIMARY KEY (connection_id, name)
);


-- ==========================================================================
-- Automation (automation.md)
-- ==========================================================================

-- Each Radarr or Sonarr connection's webhook key (automation.md#security):
-- 128 bits the server made, in the address the service calls. Made when an
-- administrator first asks for the address, and again when they ask for a
-- new one; it goes with its connection.
CREATE TABLE automation_hooks (
    connection_id BLOB PRIMARY KEY NOT NULL REFERENCES connections (id) ON DELETE CASCADE,
    key BLOB NOT NULL,
    made INTEGER NOT NULL
) WITHOUT ROWID;


-- Requests through Radarr and Sonarr
-- (automation.md#phase-7-requests-through-radarr-and-sonarr) ------------------

-- A profile's request: a movie, or a show's seasons, all of it or its
-- coming episodes, into a library. Its wants are the movie's, or the
-- show's episodes', shared with others who asked for them into the same
-- library (`want_requests`). One a profile, work and library: asking again
-- widens it. Its work has no foreign key: the catalog moves the requests of
-- a work it merges to the one they go to (requests_merged.rs), and
-- `requests_work_goes` takes those of one removed any other way.
CREATE TABLE requests (
    id                BLOB PRIMARY KEY,
    profile_id        BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    -- The movie or show asked for.
    work_id           BLOB NOT NULL,
    library_id        BLOB NOT NULL REFERENCES libraries (id) ON DELETE CASCADE,
    -- The Radarr or Sonarr connection it was sent to: the library's import
    -- target then. No foreign key: one removed leaves it to be removed in
    -- Bosh alone.
    connection_id     BLOB NOT NULL,
    -- all (a movie, or the whole show), coming, seasons
    episodes          TEXT NOT NULL,
    -- With `seasons`: the season numbers, as a JSON array.
    seasons           TEXT,
    made              INTEGER NOT NULL,
    seq               INTEGER NOT NULL,
    -- When it first asked for a show's coming episodes (or all of it):
    -- "coming" counts from then, not from when the request was first made,
    -- so widening a request for some seasons to its coming episodes doesn't
    -- want the episodes that aired in between.
    coming_since      INTEGER,
    -- The Radarr or Sonarr title it was sent to: requests for two works of
    -- one title (kept apart until the catalog merges them) count as one
    -- another's when either is removed.
    title_id          INTEGER
);

CREATE UNIQUE INDEX requests_one ON requests (profile_id, work_id, library_id);

CREATE INDEX requests_by_work ON requests (work_id, library_id);

CREATE INDEX requests_by_library ON requests (library_id);

CREATE INDEX requests_by_title ON requests (connection_id, title_id) WHERE title_id IS NOT NULL;

-- Requests are listed a page at a time, newest first, a profile's or
-- everyone's.
CREATE INDEX requests_by_made ON requests (made DESC, id);

CREATE INDEX requests_by_profile_made ON requests (profile_id, made DESC, id);


-- Which requests a want is for: its `by` is their profiles.
CREATE TABLE want_requests (
    want_id           BLOB NOT NULL REFERENCES wants (id) ON DELETE CASCADE,
    request_id        BLOB NOT NULL REFERENCES requests (id) ON DELETE CASCADE,
    PRIMARY KEY (want_id, request_id)
) WITHOUT ROWID;

CREATE INDEX want_requests_by_request ON want_requests (request_id, want_id);


-- What requests did to a Radarr or Sonarr title, so removing the last of
-- them undoes only that: whether a request added it (taken out once its last
-- want goes, while it has no file), and what it monitored before any request
-- (never unmonitored), as JSON: {"monitored": bool, "seasons": [n, ...]}.
-- Episodes Sonarr didn't list yet, to monitor once it does, as JSON
-- [[season, number], ...].
CREATE TABLE automation_titles (
    connection_id     BLOB NOT NULL REFERENCES connections (id) ON DELETE CASCADE,
    title_id          INTEGER NOT NULL,
    added             INTEGER NOT NULL CHECK (added IN (0, 1)),
    prior             TEXT NOT NULL DEFAULT '{}',
    pending           TEXT,
    PRIMARY KEY (connection_id, title_id)
) WITHOUT ROWID;


-- How far each connection's history has been read.
CREATE TABLE automation_reads (
    connection_id     BLOB PRIMARY KEY NOT NULL REFERENCES connections (id) ON DELETE CASCADE,
    history_since     INTEGER NOT NULL
) WITHOUT ROWID;


-- Requests that went with their profile, their library or their work, still
-- to be taken back in Radarr or Sonarr as removing them would have (the
-- reads do it, each through its connection): what each asked, of which
-- title, and the ids its work had then, as the work may go too.
CREATE TABLE requests_released (
    id                INTEGER PRIMARY KEY,
    connection_id     BLOB NOT NULL REFERENCES connections (id) ON DELETE CASCADE,
    title_id          INTEGER,
    work_id           BLOB NOT NULL,
    episodes          TEXT NOT NULL,
    seasons           TEXT,
    tmdb              TEXT,
    tvdb              TEXT,
    imdb              TEXT,
    -- One whose service answers something that can't be read is tried again
    -- later, each time twice as long after (`retry_at`, in milliseconds), and
    -- let go after its last try (`tries`).
    tries             INTEGER NOT NULL DEFAULT 0,
    retry_at          INTEGER
);

CREATE INDEX requests_released_by_connection ON requests_released (connection_id);


-- A merge can widen a request sent to another Sonarr. Keep the extra
-- parts until that Sonarr has monitored and searched for them, or the
-- request goes away. A new merge gets its own row even during a read.
CREATE TABLE requests_to_send (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    request_id BLOB NOT NULL REFERENCES requests (id) ON DELETE CASCADE,
    episodes TEXT NOT NULL,
    seasons TEXT NOT NULL,
    -- Tried again as a released request is.
    tries INTEGER NOT NULL DEFAULT 0,
    retry_at INTEGER,
    -- The open wants the merge gave the request, as a JSON array of ids: its
    -- service may not have been asked for them by any part of it (episodes
    -- coming when they were asked for, and out since).
    wants TEXT NOT NULL DEFAULT '[]'
);

CREATE INDEX requests_to_send_by_request ON requests_to_send (request_id);


-- ==========================================================================
-- Moving in (moving-in.md)
-- ==========================================================================

-- Moving in from Plex (moving-in.md). The Plex token is never here: it's
-- kept in memory only, for the move (moving-in.md#security).
--
-- Each run of the move: the first, a catch-up (Move in again), each with
-- the choices it was started with, where it is, the backup made before it
-- and, once it ends, its report (kept a week).
CREATE TABLE moving_in_runs (
    id                BLOB PRIMARY KEY,
    -- first, catch_up
    kind              TEXT NOT NULL,
    -- running, stopped, finished
    state             TEXT NOT NULL,
    -- The step it's on, by name (backup, libraries, people, reading,
    -- finding, report; more as the move brings more).
    step              TEXT NOT NULL,
    -- The Plex server: its machine identifier, its name, and the address
    -- it's reached at.
    server_id         TEXT NOT NULL,
    server_name       TEXT NOT NULL,
    address           TEXT NOT NULL,
    -- The administrator moving in: their account and profile.
    account_id        BLOB NOT NULL,
    profile_id        BLOB NOT NULL,
    -- The choices, as the API took them, without PINs (their hashes only).
    choices           TEXT NOT NULL,
    -- The backup made before it: its file's name, once made.
    backup            TEXT,
    -- Why it stopped, as a code; NULL while it runs or when it finished.
    why               TEXT,
    -- Each step's progress and what it brought, as the API shows it.
    progress          TEXT NOT NULL DEFAULT '{}',
    -- What came over and what didn't, once it ended; cleared after a week.
    report            TEXT,
    started           INTEGER NOT NULL,
    ended             INTEGER
);

CREATE INDEX moving_in_runs_by_start ON moving_in_runs (started DESC);


-- What a run read of Plex's titles, to find each among the server's works:
-- by its files, then by its ids. Cleared once the run ends.
CREATE TABLE moving_in_titles (
    run_id            BLOB NOT NULL REFERENCES moving_in_runs (id) ON DELETE CASCADE,
    -- Plex's ratingKey.
    rating_key        TEXT NOT NULL,
    -- Plex's library section (its key).
    section           TEXT NOT NULL,
    -- movie, episode, track
    kind              TEXT NOT NULL,
    title             TEXT NOT NULL,
    year              INTEGER,
    -- Provider ids, as `provider:value` (tmdb, tvdb, imdb), in a JSON list;
    -- an episode's show's too.
    ids               TEXT NOT NULL DEFAULT '[]',
    show_ids          TEXT NOT NULL DEFAULT '[]',
    show_title        TEXT,
    season            INTEGER,
    episode           INTEGER,
    -- Its files as this server sees them (mapped), with their sizes:
    -- [[path, size], …].
    files             TEXT NOT NULL DEFAULT '[]',
    -- pending, found, not_found
    found             TEXT NOT NULL DEFAULT 'pending',
    -- file, ids: how it was found.
    how               TEXT,
    work_id           BLOB,
    copy_id           BLOB,
    -- An episode's show and season, by Plex's rating keys, so a collection or
    -- an edit of a show or a season finds its work through the episodes found.
    show_key TEXT,
    season_key TEXT,
    -- Whether its date came over, and how many markers were written, kept
    -- until the report is made: a section may be read again after some of its
    -- dates and markers have already been written.
    date_moved INTEGER NOT NULL DEFAULT 0,
    markers_written INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (run_id, rating_key)
) WITHOUT ROWID;

CREATE INDEX moving_in_titles_pending ON moving_in_titles (run_id, found);

CREATE INDEX moving_in_titles_by_show ON moving_in_titles (run_id, show_key);

CREATE INDEX moving_in_titles_by_season ON moving_in_titles (run_id, season_key);


-- Each person's watch state on Plex's titles, as read, until it's
-- brought: watched (how many times, and when last), a resume point, a
-- rating (1 to 10).
CREATE TABLE moving_in_states (
    run_id            BLOB NOT NULL REFERENCES moving_in_runs (id) ON DELETE CASCADE,
    rating_key        TEXT NOT NULL,
    -- The Plex user's id.
    person            TEXT NOT NULL,
    views             INTEGER NOT NULL DEFAULT 0,
    last_viewed       INTEGER,
    position          INTEGER,
    rating            INTEGER,
    brought           INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (run_id, rating_key, person)
) WITHOUT ROWID;

CREATE INDEX moving_in_states_by_person ON moving_in_states (run_id, person);


-- Who each Plex user became, so moving in again finds them again: per
-- Plex server, the user's id and the profile (and its account).
CREATE TABLE moving_in_people (
    server_id         TEXT NOT NULL,
    plex_user         TEXT NOT NULL,
    account_id        BLOB NOT NULL,
    profile_id        BLOB NOT NULL,
    PRIMARY KEY (server_id, plex_user)
) WITHOUT ROWID;


-- Which library each Plex library went into, so moving in again finds it.
CREATE TABLE moving_in_libraries (
    server_id         TEXT NOT NULL,
    section           TEXT NOT NULL,
    library_id        BLOB NOT NULL REFERENCES libraries (id) ON DELETE CASCADE,
    PRIMARY KEY (server_id, section)
) WITHOUT ROWID;


-- What a move brought from a Plex server, so moving in again finds it and
-- brings nothing twice: per Plex server, what it was (`collection`,
-- `playlist`, `edit`, `picture`, `collection_picture`, `rule`), Plex's key
-- for it (a rating key, or a work and a field), what it became here, and
-- the value brought, where an override made here since must stay.
CREATE TABLE moving_in_brought (
    server_id         TEXT NOT NULL,
    kind              TEXT NOT NULL,
    plex_key          TEXT NOT NULL,
    -- The collection, playlist, work or recording rule here.
    target            BLOB,
    -- The value brought (an edit's, as JSON; a picture's hash).
    value             TEXT,
    PRIMARY KEY (server_id, kind, plex_key)
) WITHOUT ROWID;


-- ==========================================================================
-- Notifications (notifications.md)
-- ==========================================================================

-- Web push (notifications.md#channels, notifications.md#downloads-by-web-push).
-- Keys and subscriptions are sealed with a key derived from `secret.key`
-- (ops.md#keys): without it they can't be read, and browsers turn push on
-- again.
--
-- The server's VAPID key pair (RFC 8292): its P-256 private key, sealed.
-- One row, made at first need.
CREATE TABLE push_keys (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    nonce BLOB NOT NULL,
    sealed BLOB NOT NULL,
    created INTEGER NOT NULL
);


-- A browser's push subscription, one per profile and device: its endpoint
-- and keys, sealed and bound to the pair. The device is one of the
-- account's download devices (playback's, a plain id): one forgotten there
-- has its subscriptions dropped (`forget_notification_device`). With what
-- the device was last told, for the rules in notifications.md.
CREATE TABLE push_subscriptions (
    profile_id BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    device_id BLOB NOT NULL,
    nonce BLOB NOT NULL,
    sealed BLOB NOT NULL,                  -- the endpoint, p256dh and auth, as JSON
    created INTEGER NOT NULL,
    seen INTEGER NOT NULL DEFAULT 0,       -- the profile's last check-in on the device
    ready_told INTEGER NOT NULL DEFAULT 0, -- ready downloads up to this time were told
    failed_told INTEGER NOT NULL DEFAULT 0,-- failed downloads up to this time were told
    sent INTEGER NOT NULL DEFAULT 0,       -- when anything was last sent
    nudged INTEGER NOT NULL DEFAULT 0,     -- when the last nudge was sent
    -- The session each push subscription was made with, or its profile last
    -- checked in with on the device (notifications.md#downloads-by-web-push).
    -- Once that session ends (signed out there or from another device, or
    -- expired), the subscription goes with it, so a browser no one is signed
    -- in on is told nothing. One made by a sign-in that isn't a session has
    -- none, and stays.
    session_id BLOB REFERENCES sessions (id) ON DELETE CASCADE,
    downloads INTEGER NOT NULL DEFAULT 1,  -- whether it's told of the device's downloads
    PRIMARY KEY (profile_id, device_id)
) WITHOUT ROWID;

CREATE INDEX push_subscriptions_by_session ON push_subscriptions (session_id) WHERE session_id IS NOT NULL;


-- Events are recorded with the change, including changes made outside the
-- web API. Rendering, access checks and network I/O belong to the worker.
CREATE TABLE notification_events (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    profile BLOB NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    subject BLOB,
    detail TEXT NOT NULL DEFAULT '',
    since INTEGER
);

CREATE INDEX notification_pending ON notification_events(profile, kind, subject);


-- Each profile's choices of what it's told and where, as JSON; no row for the
-- usual ones.
CREATE TABLE notification_settings (
    profile BLOB PRIMARY KEY REFERENCES profiles(id) ON DELETE CASCADE,
    choices TEXT NOT NULL
);


-- What each profile was told, or is to be.
CREATE TABLE notifications (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    profile BLOB NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    subject BLOB,
    detail TEXT NOT NULL,
    created INTEGER NOT NULL,
    changed INTEGER NOT NULL,
    amount INTEGER NOT NULL,
    seen INTEGER NOT NULL DEFAULT 0,
    bell INTEGER NOT NULL,
    urgent INTEGER NOT NULL,
    failed INTEGER NOT NULL DEFAULT 0,
    channel TEXT
);

CREATE INDEX notification_history ON notifications(profile, created DESC, id DESC);

CREATE INDEX notification_age ON notifications(created);


-- Pushes waiting to be sent. Queued pushes are forgotten along with the story
-- or the subscription.
CREATE TABLE notification_push (
    story INTEGER NOT NULL REFERENCES notifications(id) ON DELETE CASCADE,
    profile BLOB NOT NULL,
    device BLOB NOT NULL,
    due INTEGER NOT NULL,
    held INTEGER NOT NULL DEFAULT 0,
    tries INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(story, device),
    FOREIGN KEY(profile, device) REFERENCES push_subscriptions(profile_id, device_id) ON DELETE CASCADE
);

CREATE INDEX notification_due ON notification_push(due);

CREATE INDEX notification_subscription ON notification_push(profile, device);


-- When pushes were sent, for how many a profile gets.
CREATE TABLE notification_sends (
    profile BLOB NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    sent INTEGER NOT NULL,
    test INTEGER NOT NULL
);

CREATE INDEX notification_recent ON notification_sends(sent);


-- Failures administrators were told of, so their end is told too.
CREATE TABLE notification_failures (
    kind TEXT NOT NULL,
    subject BLOB NOT NULL,
    since INTEGER NOT NULL,
    told INTEGER NOT NULL,
    PRIMARY KEY(kind, subject)
);


-- Whether to look for a newer version of Bosh, when one was last looked
-- for, and the one last told of. One row.
CREATE TABLE notification_updates (
    id INTEGER PRIMARY KEY CHECK(id = 1),
    enabled INTEGER NOT NULL DEFAULT 0,
    checked INTEGER,
    announced TEXT
);

INSERT INTO notification_updates(id) VALUES(1);


-- The mail audience survives disconnecting SMTP. The other audiences
-- and origins live in the corresponding connection's public settings.
CREATE TABLE notification_mail (
    audience TEXT NOT NULL,
    -- A mail server the server's environment sets has no row in
    -- `connections`: a start that finds it set writes its id here, and one
    -- that doesn't clears it. Notifications then go through it rather than
    -- the one saved.
    configured BLOB
);

INSERT INTO notification_mail (audience) VALUES ('off');


-- Where a service (ntfy, Discord) sends: a profile's own target, or the
-- household's (no profile), sealed.
CREATE TABLE notification_targets (
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 service TEXT NOT NULL,
 profile BLOB REFERENCES profiles(id) ON DELETE CASCADE,
 nonce BLOB NOT NULL, sealed BLOB NOT NULL,
 failed INTEGER NOT NULL DEFAULT 0
);

CREATE UNIQUE INDEX notification_owner ON notification_targets(service,ifnull(profile,x''));


-- Stories waiting to go out through a service.
CREATE TABLE notification_outbox (
 story INTEGER NOT NULL REFERENCES notifications(id) ON DELETE CASCADE,
 service TEXT NOT NULL,
 shared INTEGER NOT NULL,
 due INTEGER NOT NULL, tries INTEGER NOT NULL DEFAULT 0, held INTEGER NOT NULL DEFAULT 0,
 PRIMARY KEY(story,service,shared)
);


-- When each service was last sent to, for how often it may be.
CREATE TABLE notification_attempts (service TEXT NOT NULL, sent INTEGER NOT NULL);

CREATE INDEX notification_attempt_age ON notification_attempts(sent);


-- ==========================================================================
-- Places (ops.md#places-for-addresses)
-- ==========================================================================

-- Places for addresses (ops.md#places-for-addresses). One row: off until
-- an administrator turns it on, in Settings → Network. No address and no place is kept:
-- each is looked up when an answer is made.
CREATE TABLE places_settings (
    id             INTEGER PRIMARY KEY CHECK (id = 1),
    places         INTEGER NOT NULL DEFAULT 0,       -- 0 or 1
    source         TEXT NOT NULL DEFAULT 'dbip'      -- DB-IP's list, downloaded, or a file on the server
                   CHECK (source IN ('dbip', 'file')),
    file           TEXT,                             -- the file's path, with 'file'
    month          TEXT,                             -- the downloaded list's month, 'YYYY-MM'
    updated        INTEGER,                          -- when it was swapped in
    failing_since  INTEGER,                          -- the first failed try since the last list came
    failure        TEXT,                             -- why the last try failed: a key the web client words
    next_try       INTEGER                           -- when to look again; none: at the next check
);

INSERT INTO places_settings (id) VALUES (1);


-- ==========================================================================
-- Seek previews (scanning.md#seek-previews)
-- ==========================================================================

-- Try again on a file seek previews couldn't be made for
-- (scanning.md#background-work): kept from when it's asked until what came
-- of it is known, and then what that was, so Activity → Tasks' failure row
-- and the copy's Seek previews say so in place rather than forgetting the
-- failure. One a set; kept 30 days after it ended, as runs are, and gone
-- with the last file that has its fingerprint.
CREATE TABLE preview_retries (
    -- The set's key, as `previews` has it.
    fingerprint BLOB NOT NULL,
    size        INTEGER NOT NULL,
    -- The file it was asked for.
    file        BLOB NOT NULL,
    -- When it first failed, why (a `previews.error_code`) and the
    -- transcoder's words: the failure's row keeps them, however often it's
    -- tried again.
    failed      INTEGER NOT NULL,
    error_code  TEXT NOT NULL,
    error       TEXT NOT NULL,
    -- When Try again was last asked (milliseconds since 1970).
    asked       INTEGER NOT NULL,
    -- When what came of it was known, and what: `made`, or `failed` again
    -- (the new reason is the set's in `previews`). NULL while it's tried.
    ended       INTEGER,
    outcome     TEXT CHECK (outcome IN ('made', 'failed')),
    -- While it's tried: the failure as it stood when Try again was asked
    -- (when, why, the words) and the try before (its file, when it was
    -- asked and what came of it), put back as they were if this one comes
    -- to nothing (skipped: offline, the transcoder away).
    before_file    BLOB,
    before_asked   INTEGER,
    before_made    INTEGER,
    before_code    TEXT,
    before_error   TEXT,
    before_ended   INTEGER,
    before_outcome TEXT CHECK (before_outcome IN ('made', 'failed')),
    PRIMARY KEY (fingerprint, size)
) WITHOUT ROWID;


-- ==========================================================================
-- Bosh's address (remote.md#one-address)
-- ==========================================================================

-- The one HTTPS address the household uses at home and away, how it's
-- reached, and the last result of each check (remote.md#the-check). One row,
-- Home only at first. The owner alone sets it.
CREATE TABLE away_address (
    id          INTEGER PRIMARY KEY CHECK (id = 1),
    way         TEXT NOT NULL,     -- home, home_https, tailscale, funnel or proxy
    name        TEXT,              -- `bosh.example.com`, a port where it needs one; none at Home only
    set_by      BLOB,              -- the profile that set it last
    set_at      INTEGER,
    away_check  TEXT,              -- the last check from away, as JSON
    home_check  TEXT,              -- the last check from home, as JSON
    home_public TEXT NOT NULL DEFAULT '[]', -- the home's public addresses, as the check from home found them (JSON)
    daily       TEXT,              -- the last daily check of its name
    prompts     INTEGER NOT NULL DEFAULT 0, -- the first occasions the owner was asked about watching away
    -- The address the server's environment set at the last start, as JSON;
    -- none when what's saved here was in use (remote.md#from-the-environment).
    -- The checks kept are of the address in use, so a start with another
    -- clears them.
    configured  TEXT
);

INSERT INTO away_address (id, way) VALUES (1, 'home');


-- ==========================================================================
-- Proxies (remote.md#named-proxies)
-- ==========================================================================

-- The reverse proxies the owner trusts, from Settings → Network
-- (remote.md#named-proxies). Unused when the config file, the environment
-- or a flag sets `trusted_proxies`.
CREATE TABLE proxies_trusted (
    network      TEXT PRIMARY KEY NOT NULL,  -- an address (`127.0.0.1`) or a network (`172.18.0.0/16`), its bits past the prefix zero
    added        INTEGER NOT NULL,
    confirmed_by BLOB,                       -- for one on the internet: the profile that confirmed it
    confirmed_at INTEGER
);


-- When a page on HTTPS last came from each address, in milliseconds since
-- 1970 and to within the hour (accounts.md#password-sign-in): where a proxy
-- is. Read as the server starts, then kept in memory and written back.
-- The latest 256, for 30 days. Never in a backup (ops.md#backups): they
-- belong to the network the server is on.
CREATE TABLE proxies_https (
    address TEXT PRIMARY KEY NOT NULL,
    at      INTEGER NOT NULL
) WITHOUT ROWID;


-- ==========================================================================
-- Backups (ops.md#backups)
-- ==========================================================================

-- When backups run, where they go and how many are kept; the server's keys
-- sealed with the backup passphrase; and how each backup went
-- (ops.md#backups).
--
-- The settings. One row.
CREATE TABLE backup_settings (
    id          INTEGER PRIMARY KEY CHECK (id = 1),
    -- When the daily backup runs: minutes after midnight, UTC.
    daily_at    INTEGER NOT NULL DEFAULT 180,
    -- The folder backups go to; NULL for `backups/` in the data folder.
    folder      TEXT,
    -- How many daily backups are kept, and after them one a week for how
    -- many weeks.
    keep_daily  INTEGER NOT NULL DEFAULT 7,
    keep_weekly INTEGER NOT NULL DEFAULT 4
);

INSERT INTO backup_settings (id) VALUES (1);


-- `identity.key` and `secret.key`, sealed together (XChaCha20-Poly1305) with
-- a key derived from the backup passphrase (Argon2id); the passphrase
-- itself is never kept. One row, or none while there's no passphrase. Each
-- backup carries it with its copy of the database.
CREATE TABLE backup_keys (
    id          INTEGER PRIMARY KEY CHECK (id = 1),
    salt        BLOB NOT NULL,
    -- Argon2id's memory (KiB), passes and lanes.
    memory_kib  INTEGER NOT NULL,
    passes      INTEGER NOT NULL,
    lanes       INTEGER NOT NULL,
    nonce       BLOB NOT NULL,
    sealed      BLOB NOT NULL,
    -- A SHA-256 of the keys sealed, so a backup tells keys replaced since
    -- from these.
    fingerprint BLOB NOT NULL,
    set_at      INTEGER NOT NULL
);


-- Each backup made or tried, for the last good one and the failures. The
-- newest 50 are kept.
CREATE TABLE backup_runs (
    id      BLOB PRIMARY KEY NOT NULL,     -- UUIDv7
    at      INTEGER NOT NULL,
    -- daily, manual, before_upgrade, before_restore
    kind    TEXT NOT NULL,
    ok      INTEGER NOT NULL,
    -- The backup's file name when it worked; why it didn't when it failed.
    file    TEXT,
    error   TEXT,
    -- Why a backup failed, as a code the client words (api.md#languages),
    -- with what goes in its words as a JSON object of text (`folder`, and
    -- `said`: what the system said), beside `error`, which keeps it in
    -- English for logs and tools. NULL for a run that worked.
    error_code TEXT,
    error_values TEXT
);

CREATE INDEX backup_runs_by_time ON backup_runs (at DESC);


-- The backups this database was restored from (ops.md#backups), noted in
-- it as each restore puts it in place, so what the server was doing as the
-- backup was made (a move from Plex at its own backup) can tell it was
-- restored, not stopped. `made` is when the backup was made, `kind` why
-- (`daily`, `before_moving_in`…), as its own table said.
CREATE TABLE restored_backups (
    made INTEGER NOT NULL,
    kind TEXT
);


-- ==========================================================================
-- Jobs (overview.md#work-and-the-scheduler)
-- ==========================================================================

-- The durable queue and the scheduler's runs
-- (overview.md#work-and-the-scheduler).
--
-- One row per job waiting or running: one step for one subject. A kind and
-- a subject are queued once; queuing them again raises the class, or, while
-- the job runs, marks it to run again after.
CREATE TABLE jobs (
    id BLOB PRIMARY KEY NOT NULL,          -- UUIDv7
    kind TEXT NOT NULL,                    -- what it does: 'scan.walk', 'metadata.identify'
    subject TEXT NOT NULL,                 -- what it's for: an id, a location's key
    class INTEGER NOT NULL,                -- 1 Waiting, 2 Live, 3 New, 4 Upkeep, 5 Idle
    soon INTEGER NOT NULL DEFAULT 0,       -- 1 when it's for what's likely to be watched soon
    queued INTEGER NOT NULL,               -- when it was queued: the oldest goes first
    class_since INTEGER NOT NULL,          -- when it reached its class: ageing counts from here
    not_before INTEGER NOT NULL DEFAULT 0, -- after a failure, when it may try again
    attempts INTEGER NOT NULL DEFAULT 0,   -- failures so far
    last_error TEXT,
    checkpoint BLOB,                       -- where a long job stopped, to go on from
    running INTEGER NOT NULL DEFAULT 0,
    again INTEGER NOT NULL DEFAULT 0,      -- queued again while it ran: it runs once more
    -- A job hurried while it ran (`Jobs::hurry`, what it waited for has come) doesn't wait
    -- out the `Done::After` or `Done::Held` its run ends with, but runs again
    -- at once. One that ends otherwise isn't run again for it.
    hurried INTEGER NOT NULL DEFAULT 0 CHECK (hurried IN (0, 1)),
    -- A job that failed for good, whose failure its handler couldn't record on
    -- its subject (overview.md#work-and-the-scheduler): how many times recording
    -- it has failed, 0 for a job that isn't giving up. The row stays, with the
    -- job's error in last_error, and the queue tries recording it again at
    -- not_before, in place of running the job. Queued again meanwhile, it runs
    -- as new instead.
    giving_up INTEGER NOT NULL DEFAULT 0,
    -- A job held in its class (`Done::HeldInClass`: a
    -- download waiting for room) keeps its turn, but asks no running job to
    -- stop for it, as what it waits for isn't what they hold
    -- (overview.md#work-and-the-scheduler). Cleared when it next runs.
    held INTEGER NOT NULL DEFAULT 0,
    UNIQUE (kind, subject)
);

-- The order jobs are picked in: by class, what's watched soon, then oldest.
CREATE INDEX jobs_order ON jobs (class, soon DESC, queued) WHERE running = 0;


-- Kinds an administrator has paused: their jobs wait.
CREATE TABLE job_kinds_paused (
    kind TEXT PRIMARY KEY NOT NULL,
    since INTEGER NOT NULL,
    -- The profile that paused it, for Activity → Tasks (web.md#activity);
    -- NULL when not known.
    paused_by BLOB
);


-- When each of the scheduler's runs last queued its job, so a run missed
-- while the server was off runs once after start.
CREATE TABLE schedule_runs (
    name TEXT PRIMARY KEY NOT NULL,
    last_run INTEGER NOT NULL
);


-- What background work did, for Activity → Tasks (web.md#activity). A row
-- per run of a job: one handler's go at it, from start to end, so a backlog
-- that stops at quiet hours' end and goes on the next night is two runs.
-- Kept 30 days, pruned by History's daily prune.
CREATE TABLE job_runs (
    id BLOB PRIMARY KEY NOT NULL,      -- UUIDv7
    job_id BLOB NOT NULL,              -- the queue's job it was a run of
    kind TEXT NOT NULL,
    subject TEXT NOT NULL,
    class INTEGER NOT NULL CHECK (class BETWEEN 1 AND 5),
    started INTEGER NOT NULL,
    ended INTEGER NOT NULL,
    -- finished; stopped (to go on later, `stopped_for` says why); waiting
    -- (it can't go on until what it needs comes); failed (to try again);
    -- gave_up (failed for good); canceled.
    outcome TEXT NOT NULL
        CHECK (outcome IN ('finished', 'stopped', 'waiting', 'failed', 'gave_up', 'canceled')),
    -- For `stopped`: quiet_hours (they ended), playback (something
    -- started playing) or asked (by the queue, for a job that goes first,
    -- or as the server stopped).
    stopped_for TEXT CHECK (stopped_for IN ('quiet_hours', 'playback', 'asked')),
    -- Items done, failed and left for later, as the job counted them
    -- (files probed, sets of seek previews made); 0 when it doesn't count.
    done INTEGER NOT NULL DEFAULT 0,
    failed INTEGER NOT NULL DEFAULT 0,
    skipped INTEGER NOT NULL DEFAULT 0,
    -- A short line on what it did, from the job; NULL when it says none.
    summary TEXT,
    -- For `failed` and `gave_up`, why.
    error TEXT,
    -- A run that only tried an item again (one file's seek previews, asked for
    -- by Try again) isn't listed in Activity → Tasks' Past runs: the item's own
    -- row says what came of it. Its numbers still count.
    tried_again INTEGER NOT NULL DEFAULT 0 CHECK (tried_again IN (0, 1)),
    -- What a run that ended `waiting` waits for, as its job names it (`files`, `plex`,
    -- `sign_in`, `backup`, `provider`, `sources`), for History to say so
    -- (web.md#activity). NULL where it named none, and for other outcomes.
    waiting_for TEXT
) WITHOUT ROWID;

-- History, newest first, and by kind; pruning by when runs ended.
CREATE INDEX job_runs_by_end ON job_runs (ended, id);

CREATE INDEX job_runs_by_kind ON job_runs (kind, ended, id);

-- Failures only: runs that failed, and runs with items that failed (a
-- backup that couldn't be made, a set of seek previews).
CREATE INDEX job_runs_failures ON job_runs (ended, id) WHERE outcome IN ('failed', 'gave_up') OR failed > 0;


-- Runs that found nothing to do (a frequent check with no work) aren't
-- kept as runs: each kind's last such check is.
CREATE TABLE job_kind_checks (
    kind TEXT PRIMARY KEY NOT NULL,
    last_checked INTEGER NOT NULL
) WITHOUT ROWID;


-- The items a run named (the files it made seek previews for, or
-- couldn't), 500 of those done and 500 of those that failed at most, in the
-- order it named them. Pruned with their run.
CREATE TABLE job_run_items (
    run_id BLOB NOT NULL REFERENCES job_runs (id) ON DELETE CASCADE,
    item BLOB NOT NULL,                -- what it was: a file's id
    n INTEGER NOT NULL,                -- its place in the run's order
    error TEXT,                        -- why it couldn't be done; NULL for one done
    retried INTEGER NOT NULL DEFAULT 0 CHECK (retried IN (0, 1)), -- asked to try again since
    PRIMARY KEY (run_id, item)
) WITHOUT ROWID;


-- How many checks each kind made that found nothing to do, by the day
-- (its midnight in the server's time zone, milliseconds since 1970).
-- Pruned with the runs.
CREATE TABLE job_kind_check_days (
    kind TEXT NOT NULL,
    day INTEGER NOT NULL,
    checks INTEGER NOT NULL,
    PRIMARY KEY (kind, day)
) WITHOUT ROWID;


-- ==========================================================================
-- Catalog (catalog.md): triggers and views
-- ==========================================================================

-- Search's indexes follow the names.
CREATE TRIGGER search_names_added AFTER INSERT ON search_names BEGIN
    INSERT INTO search_words (rowid, words) VALUES (new.rowid, new.words);
    INSERT INTO search_chars (rowid, words) VALUES (new.rowid, new.words);
END;


CREATE TRIGGER search_names_removed AFTER DELETE ON search_names BEGIN
    INSERT INTO search_words (search_words, rowid, words) VALUES ('delete', old.rowid, old.words);
    INSERT INTO search_chars (search_chars, rowid, words) VALUES ('delete', old.rowid, old.words);
END;


CREATE TRIGGER search_names_changed AFTER UPDATE OF name ON search_names BEGIN
    INSERT INTO search_words (search_words, rowid, words) VALUES ('delete', old.rowid, old.words);
    INSERT INTO search_chars (search_chars, rowid, words) VALUES ('delete', old.rowid, old.words);
    INSERT INTO search_words (rowid, words) VALUES (new.rowid, new.words);
    INSERT INTO search_chars (rowid, words) VALUES (new.rowid, new.words);
END;


-- The copies that count as none (catalog.md#when-works-go): one of their
-- files is missing from a location that isn't holding, and isn't held with
-- its drive. What's listed, offered to play, counted and taken as here for
-- requests leaves them out. Found from the missing files, which are few, by
-- their index: left to choose, SQLite reads every copy's parts instead while
-- it has no statistics, as during a first scan, some 400 ms for each page of
-- a large library. CROSS JOIN keeps the order written.
CREATE VIEW hidden_copies (copy_id) AS
SELECT DISTINCT p.copy_id FROM files f
CROSS JOIN locations l ON l.id = f.location_id
CROSS JOIN copy_parts p ON p.file_id = f.id
WHERE f.missing_since IS NOT NULL AND f.drive_id IS NULL AND l.holding = 0;


-- The copies that count: all but the hidden ones. A query of what's
-- listed, offered to play or counted reads these in place of `copies`, so
-- none forgets to leave the hidden ones out.
CREATE VIEW visible_copies AS
SELECT * FROM copies WHERE id NOT IN (SELECT copy_id FROM hidden_copies);


-- Where each copy that has played is, as its work's or as another's: one
-- with its files offline or just gone too.
CREATE VIEW arrived_copies (work_id, library_id, arrived_as, added) AS
SELECT c.work_id, l.library_id, c.arrived_as, c.added FROM copies c
JOIN copy_parts p ON p.copy_id = c.id
JOIN files f ON f.id = p.file_id
JOIN locations l ON l.id = f.location_id
WHERE c.arrived_as IS NOT NULL;


-- Where each profile is in each edition, with how long it lasts: the
-- duration recorded as it played or, when that's missing, the saved copy's,
-- only while the copy is still of the same work and edition
-- (catalog.md#peoples-data). The one place that rule is written. A subquery
-- rather than a join: a copy is read only when the duration is missing, and
-- only for the rows a query keeps.
CREATE VIEW resume_places AS
SELECT p.profile_id, p.work_id, p.edition_key, p.position, p.copy_id, p.updated,
       CASE WHEN p.duration > 0 THEN p.duration
            ELSE (SELECT c.duration FROM copies c WHERE c.id = p.copy_id AND c.work_id = p.work_id
                  AND c.edition_key = p.edition_key AND c.duration > 0) END AS duration
FROM progress p;


-- Each reason a profile follows a show. Readers supply the cutoff for
-- recent watches and take a show once, however many reasons it has. A
-- canceled recording is no reason.
CREATE VIEW show_follows(profile, show, watched_at) AS
    SELECT s.profile_id, s.work_id, NULL
    FROM work_states s JOIN works w ON w.id = s.work_id AND w.kind = 'show'
    WHERE s.following = 1 OR (s.following IS NULL AND s.listed IS NOT NULL)
    UNION ALL
    SELECT s.profile_id, e.root_id, s.last_watched
    FROM work_states s JOIN works e ON e.id = s.work_id AND e.kind = 'episode'
    WHERE s.last_watched IS NOT NULL AND NOT EXISTS (
        SELECT 1 FROM work_states f WHERE f.profile_id = s.profile_id
        AND f.work_id = e.root_id AND f.following = 0)
    UNION ALL
    SELECT r.profile_id, e.root_id, NULL
    FROM live_recordings r JOIN works e ON e.id = r.work_id AND e.kind = 'episode'
    WHERE r.rule_id IS NOT NULL AND r.state <> 'canceled' AND NOT EXISTS (
        SELECT 1 FROM work_states f WHERE f.profile_id = r.profile_id
        AND f.work_id = e.root_id AND f.following = 0);


-- The titles that are here, by TMDB's id: in a library, or requested. A work
-- left after its request was removed isn't, so its title can be requested
-- again; it keeps its identity and people's data for then.
CREATE VIEW titles_here AS
SELECT i.kind, i.value, i.work_id FROM work_ids i
WHERE i.provider = 'tmdb'
  AND (EXISTS (SELECT 1 FROM library_works l WHERE l.work_id = i.work_id)
       OR EXISTS (SELECT 1 FROM requests r WHERE r.work_id = i.work_id));


-- The references that are still not here: every read of them goes through
-- this, so one the server has, by TMDB's id, is never given as one that
-- isn't, nor a poster fetched from an address TMDB no longer gives.
CREATE VIEW titles_absent AS
SELECT t.kind, t.tmdb, t.title, t.date, t.year, t.overview, t.poster_url,
       CASE WHEN t.poster_from IS t.poster_url THEN t.poster END AS poster, t.seasons, t.fetched
FROM titles_not_here t
WHERE NOT EXISTS (SELECT 1 FROM titles_here i WHERE i.kind = t.kind AND i.value = t.tmdb);


-- The titles that aren't here something holds, so they aren't forgotten
-- while it does: one place to add a holder to (not_here.rs).
CREATE VIEW titles_held (kind, tmdb) AS
    SELECT kind, tmdb FROM my_list_titles
    UNION ALL SELECT kind, tmdb FROM person_titles
    UNION ALL SELECT kind, tmdb FROM tmdb_list_entries;


CREATE VIEW work_search_names (id, name) AS
SELECT DISTINCT id, replace(replace(replace(name, '''', ''), '’', ''), 'ʼ', '') FROM (
    SELECT id, title AS name FROM works WHERE kind <> 'season'
    UNION ALL SELECT id, sort_title FROM works WHERE kind <> 'season' AND lower(sort_title) <> lower(title)
    UNION ALL SELECT id, original_title FROM works
        WHERE kind <> 'season' AND original_title IS NOT NULL AND lower(original_title) <> lower(title)
    UNION ALL SELECT a.work_id, a.title FROM work_aliases a JOIN works w ON w.id = a.work_id
        WHERE w.kind <> 'season' AND lower(a.title) <> lower(w.title)
)
WHERE trim(name) <> '';


CREATE TRIGGER works_search_added AFTER INSERT ON works BEGIN
    INSERT INTO search_names (kind, id, name) SELECT 'work', id, name FROM work_search_names WHERE id = new.id;
END;


CREATE TRIGGER works_search_changed AFTER UPDATE OF title, sort_title, original_title ON works
WHEN old.title IS NOT new.title OR old.sort_title IS NOT new.sort_title
  OR old.original_title IS NOT new.original_title
BEGIN
    DELETE FROM search_names WHERE kind = 'work' AND id = new.id;
    INSERT INTO search_names (kind, id, name) SELECT 'work', id, name FROM work_search_names WHERE id = new.id;
END;


CREATE TRIGGER works_search_removed AFTER DELETE ON works BEGIN
    DELETE FROM search_names WHERE kind = 'work' AND id = old.id;
END;


CREATE TRIGGER work_aliases_search_added AFTER INSERT ON work_aliases BEGIN
    DELETE FROM search_names WHERE kind = 'work' AND id = new.work_id;
    INSERT INTO search_names (kind, id, name) SELECT 'work', id, name FROM work_search_names WHERE id = new.work_id;
END;


CREATE TRIGGER work_aliases_search_changed AFTER UPDATE ON work_aliases BEGIN
    DELETE FROM search_names WHERE kind = 'work' AND id IN (old.work_id, new.work_id);
    INSERT INTO search_names (kind, id, name)
        SELECT 'work', id, name FROM work_search_names WHERE id IN (old.work_id, new.work_id);
END;


CREATE TRIGGER work_aliases_search_removed AFTER DELETE ON work_aliases BEGIN
    DELETE FROM search_names WHERE kind = 'work' AND id = old.work_id;
    INSERT INTO search_names (kind, id, name) SELECT 'work', id, name FROM work_search_names WHERE id = old.work_id;
END;


CREATE TRIGGER work_states_mark_changed AFTER UPDATE OF watched, times_watched, last_watched ON work_states
WHEN old.watched IS NOT new.watched OR old.times_watched IS NOT new.times_watched
    OR old.last_watched IS NOT new.last_watched
BEGIN
    UPDATE work_states SET mark_changes = old.mark_changes + 1
    WHERE profile_id = new.profile_id AND work_id = new.work_id;
END;


-- A collection's name leaves search as it goes, however it goes (deleted,
-- or with its library).
CREATE TRIGGER collections_leave_search AFTER DELETE ON collections
BEGIN
    DELETE FROM search_names WHERE kind = 'collection' AND id = OLD.id;
END;


CREATE TRIGGER artwork_fetch_tier_recorded AFTER INSERT ON artwork
WHEN new.fetch_tier IS NOT CASE
    WHEN new.box_set_id IS NOT NULL THEN CASE WHEN new.kind = 'poster' THEN 0 ELSE 1 END
    ELSE coalesce((
        SELECT CASE
                 WHEN w.parent_id IS NULL AND new.kind IN ('poster', 'square') THEN 0
                 WHEN w.parent_id IS NULL THEN 1
                 WHEN w.kind IN ('season', 'album', 'video_group') AND new.kind IN ('poster', 'square') THEN 2
                 WHEN w.kind IN ('season', 'album', 'video_group') THEN 3
                 ELSE 4
               END
        FROM works w WHERE w.id = new.work_id), 4)
    END
BEGIN
    UPDATE artwork SET fetch_tier = CASE
        WHEN new.box_set_id IS NOT NULL THEN CASE WHEN new.kind = 'poster' THEN 0 ELSE 1 END
        ELSE coalesce((
            SELECT CASE
                     WHEN w.parent_id IS NULL AND new.kind IN ('poster', 'square') THEN 0
                     WHEN w.parent_id IS NULL THEN 1
                     WHEN w.kind IN ('season', 'album', 'video_group') AND new.kind IN ('poster', 'square') THEN 2
                     WHEN w.kind IN ('season', 'album', 'video_group') THEN 3
                     ELSE 4
                   END
            FROM works w WHERE w.id = new.work_id), 4)
        END
    WHERE id = new.id;
END;


CREATE TRIGGER artwork_fetch_tier_changed AFTER UPDATE OF work_id, box_set_id, kind ON artwork
WHEN old.work_id IS NOT new.work_id OR old.box_set_id IS NOT new.box_set_id OR old.kind IS NOT new.kind
BEGIN
    UPDATE artwork SET fetch_tier = CASE
        WHEN new.box_set_id IS NOT NULL THEN CASE WHEN new.kind = 'poster' THEN 0 ELSE 1 END
        ELSE coalesce((
            SELECT CASE
                     WHEN w.parent_id IS NULL AND new.kind IN ('poster', 'square') THEN 0
                     WHEN w.parent_id IS NULL THEN 1
                     WHEN w.kind IN ('season', 'album', 'video_group') AND new.kind IN ('poster', 'square') THEN 2
                     WHEN w.kind IN ('season', 'album', 'video_group') THEN 3
                     ELSE 4
                   END
            FROM works w WHERE w.id = new.work_id), 4)
        END
    WHERE id = new.id;
END;


CREATE TRIGGER works_fetch_tier_changed AFTER UPDATE OF kind, parent_id ON works
WHEN old.kind IS NOT new.kind OR old.parent_id IS NOT new.parent_id
BEGIN
    UPDATE artwork SET fetch_tier = CASE
             WHEN new.parent_id IS NULL AND artwork.kind IN ('poster', 'square') THEN 0
             WHEN new.parent_id IS NULL THEN 1
             WHEN new.kind IN ('season', 'album', 'video_group') AND artwork.kind IN ('poster', 'square') THEN 2
             WHEN new.kind IN ('season', 'album', 'video_group') THEN 3
             ELSE 4
           END
    WHERE work_id = new.id;
END;


-- A box set goes with the last of its films.
CREATE TRIGGER work_box_sets_removed AFTER DELETE ON work_box_sets
BEGIN
    DELETE FROM box_sets WHERE provider = old.provider AND provider_id = old.value
        AND NOT EXISTS (SELECT 1 FROM work_box_sets WHERE provider = old.provider AND value = old.value);
END;


CREATE TRIGGER work_box_sets_changed AFTER UPDATE OF provider, value ON work_box_sets
WHEN old.provider IS NOT new.provider OR old.value IS NOT new.value
BEGIN
    DELETE FROM box_sets WHERE provider = old.provider AND provider_id = old.value
        AND NOT EXISTS (SELECT 1 FROM work_box_sets WHERE provider = old.provider AND value = old.value);
END;


CREATE TRIGGER box_sets_leave_search AFTER DELETE ON box_sets
BEGIN
    DELETE FROM search_names WHERE kind = 'box_set' AND id = old.id;
END;


-- A new file is ranked last, by its path, until its title is ranked.
-- The key's layout is the catalog's (`ranks.rs`): tier, 16 digits of
-- time, the title (its path, ASCII lower case, without the separator), a
-- separator, the title's id, its place in the title (59 characters), the
-- file's id.
CREATE TRIGGER file_ranks_file_added AFTER INSERT ON files
BEGIN
    DELETE FROM file_ranks WHERE file_id = new.id;
    INSERT INTO file_ranks (file_id, location_id, root_id, tier, key)
    VALUES (new.id, new.location_id, NULL, 5,
            '5' || '0000000000000000' || replace(lower(new.path), char(1), '') || char(1) || lower(hex(new.id))
                || '00000000000000000000000000000000000000000000000000000000000' || lower(hex(new.id)));
END;


-- A file's own date changed, or its path: its titles are marked, and a
-- file in no copy, whose path is its title, marks itself.
CREATE TRIGGER ranks_file_changed AFTER UPDATE OF modified, path ON files
WHEN old.modified IS NOT new.modified OR old.path IS NOT new.path
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT DISTINCT w.root_id FROM copy_parts p JOIN copies c ON c.id = p.copy_id JOIN works w ON w.id = c.work_id
    WHERE p.file_id = new.id AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
    INSERT INTO ranks_changed (root_id)
    SELECT new.id WHERE NOT EXISTS (SELECT 1 FROM copy_parts p WHERE p.file_id = new.id)
        AND new.id NOT IN (SELECT root_id FROM ranks_changed);
END;


CREATE TRIGGER ranks_part_added AFTER INSERT ON copy_parts
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT w.root_id FROM copies c JOIN works w ON w.id = c.work_id WHERE c.id = new.copy_id AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;


CREATE TRIGGER ranks_part_moved AFTER UPDATE OF position ON copy_parts
WHEN old.position IS NOT new.position
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT w.root_id FROM copies c JOIN works w ON w.id = c.work_id WHERE c.id = new.copy_id
        AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;


CREATE TRIGGER ranks_part_removed AFTER DELETE ON copy_parts
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT w.root_id FROM copies c JOIN works w ON w.id = c.work_id WHERE c.id = old.copy_id AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;


CREATE TRIGGER ranks_copy_moved AFTER UPDATE OF work_id ON copies
WHEN old.work_id IS NOT new.work_id
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT DISTINCT w.root_id FROM works w WHERE w.id IN (old.work_id, new.work_id) AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;


-- A copy removed whole: its parts go after it, when its work can't be
-- found from them any more.
CREATE TRIGGER ranks_copy_removed AFTER DELETE ON copies
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT w.root_id FROM works w WHERE w.id = old.work_id AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;


CREATE TRIGGER ranks_work_changed AFTER UPDATE OF root_id, parent_id, sort_title, "index", disc, kind ON works
WHEN old.root_id IS NOT new.root_id OR old.parent_id IS NOT new.parent_id
  OR old.sort_title IS NOT new.sort_title OR old."index" IS NOT new."index"
  OR old.disc IS NOT new.disc OR old.kind IS NOT new.kind
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT root FROM (SELECT old.root_id AS root UNION SELECT new.root_id)
    WHERE root NOT IN (SELECT root_id FROM ranks_changed);
END;


-- A work removed, its copies with it: its title's files, in no copy now,
-- are ranked on their own.
CREATE TRIGGER ranks_work_removed AFTER DELETE ON works
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT old.root_id WHERE old.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;


CREATE TRIGGER ranks_progress_added AFTER INSERT ON progress
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT w.root_id FROM works w WHERE w.id = new.work_id AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;


CREATE TRIGGER ranks_progress_changed AFTER UPDATE ON progress
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT w.root_id FROM works w WHERE w.id = new.work_id AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;


CREATE TRIGGER ranks_progress_removed AFTER DELETE ON progress
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT w.root_id FROM works w WHERE w.id = old.work_id AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;


CREATE TRIGGER ranks_state_added AFTER INSERT ON work_states
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT w.root_id FROM works w WHERE w.id = new.work_id AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;


CREATE TRIGGER ranks_state_changed AFTER UPDATE OF watched, last_watched, listed, hidden ON work_states
WHEN old.watched IS NOT new.watched OR old.last_watched IS NOT new.last_watched
  OR old.listed IS NOT new.listed OR old.hidden IS NOT new.hidden
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT w.root_id FROM works w WHERE w.id = new.work_id AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;


CREATE TRIGGER ranks_state_removed AFTER DELETE ON work_states
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT w.root_id FROM works w WHERE w.id = old.work_id AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;


CREATE TRIGGER ranks_unplayed AFTER DELETE ON history
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT w.root_id FROM works w WHERE w.id = old.work_id AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;


CREATE TRIGGER ranks_played AFTER INSERT ON history
BEGIN
    INSERT INTO ranks_changed (root_id)
    SELECT w.root_id FROM works w WHERE w.id = new.work_id AND w.root_id NOT IN (SELECT root_id FROM ranks_changed);
END;


-- The profile's own data on an episode: its row for the episode's show.
CREATE TRIGGER show_watch_state_added AFTER INSERT ON work_states
WHEN new.watched <> 0 OR new.times_watched <> 0 OR new.last_watched IS NOT NULL
BEGIN
    DELETE FROM show_watch WHERE profile_id = new.profile_id
        AND show_id = (SELECT root_id FROM works WHERE id = new.work_id);
END;


CREATE TRIGGER show_watch_state_changed AFTER UPDATE ON work_states
WHEN old.watched IS NOT new.watched OR old.times_watched IS NOT new.times_watched
  OR old.last_watched IS NOT new.last_watched OR old.profile_id IS NOT new.profile_id
  OR old.work_id IS NOT new.work_id
BEGIN
    DELETE FROM show_watch WHERE profile_id = old.profile_id
        AND show_id = (SELECT root_id FROM works WHERE id = old.work_id);
    DELETE FROM show_watch WHERE profile_id = new.profile_id
        AND show_id = (SELECT root_id FROM works WHERE id = new.work_id);
END;


CREATE TRIGGER show_watch_state_removed AFTER DELETE ON work_states
WHEN old.watched <> 0 OR old.times_watched <> 0 OR old.last_watched IS NOT NULL
BEGIN
    DELETE FROM show_watch WHERE profile_id = old.profile_id
        AND show_id = (SELECT root_id FROM works WHERE id = old.work_id);
END;


CREATE TRIGGER show_watch_progress_added AFTER INSERT ON progress
BEGIN
    DELETE FROM show_watch WHERE profile_id = new.profile_id
        AND show_id = (SELECT root_id FROM works WHERE id = new.work_id);
END;


CREATE TRIGGER show_watch_progress_changed AFTER UPDATE ON progress
WHEN old.updated IS NOT new.updated OR old.profile_id IS NOT new.profile_id OR old.work_id IS NOT new.work_id
BEGIN
    DELETE FROM show_watch WHERE profile_id = old.profile_id
        AND show_id = (SELECT root_id FROM works WHERE id = old.work_id);
    DELETE FROM show_watch WHERE profile_id = new.profile_id
        AND show_id = (SELECT root_id FROM works WHERE id = new.work_id);
END;


CREATE TRIGGER show_watch_progress_removed AFTER DELETE ON progress
BEGIN
    DELETE FROM show_watch WHERE profile_id = old.profile_id
        AND show_id = (SELECT root_id FROM works WHERE id = old.work_id);
END;


-- The show's episodes and seasons: moved to another show or season,
-- renumbered (a season's number makes it the show's own or its specials),
-- dated, rated, or gone. Every profile's row for the show, and for the one
-- it came from.
CREATE TRIGGER show_watch_work_changed AFTER UPDATE ON works
WHEN old.root_id IS NOT new.root_id OR old.parent_id IS NOT new.parent_id OR old.kind IS NOT new.kind
  OR old.date IS NOT new.date OR old."index" IS NOT new."index" OR old.min_age IS NOT new.min_age
BEGIN
    DELETE FROM show_watch WHERE show_id IN (old.root_id, new.root_id);
END;


CREATE TRIGGER show_watch_work_removed AFTER DELETE ON works
BEGIN
    DELETE FROM show_watch WHERE show_id = old.root_id;
END;


-- An episode's copies in a library: added, gone, or moved (a library
-- removed takes its rows with it, which fires this too).
CREATE TRIGGER show_watch_library_work_added AFTER INSERT ON library_works
WHEN new.kind = 'episode'
BEGIN
    DELETE FROM show_watch WHERE show_id = new.root_id;
END;


CREATE TRIGGER show_watch_library_work_changed AFTER UPDATE ON library_works
WHEN (old.kind = 'episode' OR new.kind = 'episode')
 AND ((old.copies > 0) IS NOT (new.copies > 0) OR old.root_id IS NOT new.root_id OR old.work_id IS NOT new.work_id
      OR old.library_id IS NOT new.library_id OR old.kind IS NOT new.kind)
BEGIN
    DELETE FROM show_watch WHERE show_id IN (old.root_id, new.root_id);
END;


CREATE TRIGGER show_watch_library_work_removed AFTER DELETE ON library_works
WHEN old.kind = 'episode'
BEGIN
    DELETE FROM show_watch WHERE show_id = old.root_id;
END;


-- An episode's copies themselves: whether it has a file of its own.
CREATE TRIGGER show_watch_copy_added AFTER INSERT ON copies
BEGIN
    DELETE FROM show_watch WHERE show_id = (SELECT root_id FROM works WHERE id = new.work_id);
END;


CREATE TRIGGER show_watch_copy_changed AFTER UPDATE ON copies
WHEN old.work_id IS NOT new.work_id OR (old.part_of IS NULL) IS NOT (new.part_of IS NULL)
BEGIN
    DELETE FROM show_watch WHERE show_id IN (SELECT root_id FROM works WHERE id IN (old.work_id, new.work_id));
END;


CREATE TRIGGER show_watch_copy_removed AFTER DELETE ON copies
BEGIN
    DELETE FROM show_watch WHERE show_id = (SELECT root_id FROM works WHERE id = old.work_id);
END;


-- Labels, which limits hide or show works by: on the show, a season or an
-- episode.
CREATE TRIGGER show_watch_label_added AFTER INSERT ON work_tags
WHEN new.kind = 'label'
BEGIN
    DELETE FROM show_watch WHERE show_id = (SELECT root_id FROM works WHERE id = new.work_id);
END;


CREATE TRIGGER show_watch_label_changed AFTER UPDATE ON work_tags
WHEN (old.kind = 'label' OR new.kind = 'label')
 AND (old.value IS NOT new.value OR old.kind IS NOT new.kind OR old.work_id IS NOT new.work_id)
BEGIN
    DELETE FROM show_watch WHERE show_id IN (SELECT root_id FROM works WHERE id IN (old.work_id, new.work_id));
END;


CREATE TRIGGER show_watch_label_removed AFTER DELETE ON work_tags
WHEN old.kind = 'label'
BEGIN
    DELETE FROM show_watch WHERE show_id = (SELECT root_id FROM works WHERE id = old.work_id);
END;


-- A profile's rows go with it, as its other data does.
CREATE TRIGGER show_watch_profile_removed AFTER DELETE ON profiles
BEGIN
    DELETE FROM show_watch WHERE profile_id = old.id;
END;


CREATE TRIGGER library_works_removed AFTER DELETE ON library_works
WHEN old.kind IN ('movie', 'show', 'season', 'episode')
BEGIN
    UPDATE catalog_seq SET value = value + 1 WHERE id = 1;
    UPDATE libraries SET removed_seq = (SELECT value FROM catalog_seq WHERE id = 1) WHERE id = old.library_id;
END;


CREATE TRIGGER library_works_copy_removed AFTER UPDATE OF copies ON library_works
WHEN new.copies < old.copies AND old.kind IN ('movie', 'show', 'season', 'episode')
BEGIN
    UPDATE catalog_seq SET value = value + 1 WHERE id = 1;
    UPDATE libraries SET removed_seq = (SELECT value FROM catalog_seq WHERE id = 1) WHERE id = old.library_id;
END;


-- A collection gone: changed collections carry their own number.
CREATE TRIGGER collections_removed AFTER DELETE ON collections
BEGIN
    UPDATE catalog_seq SET value = value + 1 WHERE id = 1;
    UPDATE libraries SET removed_seq = (SELECT value FROM catalog_seq WHERE id = 1) WHERE id = old.library_id;
END;


-- A tone is of the picture kept: one whose blob changes, or goes, has its
-- tone read again, unless the same write gave it one.
CREATE TRIGGER artwork_tone_goes_with_the_blob
AFTER UPDATE OF blob ON artwork
WHEN NEW.blob IS NOT OLD.blob AND NEW.tone IS NOT NULL AND NEW.tone IS OLD.tone
BEGIN
    UPDATE artwork SET tone = NULL WHERE id = NEW.id;
END;


-- Whoever writes a file there (a scan, a recording), it's on the drive last
-- found mounted deepest above it.
CREATE TRIGGER file_on_drive_added AFTER INSERT ON files
WHEN EXISTS (SELECT 1 FROM location_drives d WHERE d.location_id = new.location_id AND d.present = 1) BEGIN
    UPDATE files SET drive_id = (
        SELECT d.id FROM location_drives d
        WHERE d.location_id = new.location_id AND d.present = 1
          AND substr(new.path, 1, length(d.path) + 1) = d.path || '/'
        ORDER BY length(d.path) DESC LIMIT 1
    ) WHERE id = new.id;
END;


CREATE TRIGGER file_on_drive_moved AFTER UPDATE OF path, location_id ON files
WHEN new.drive_id IS NOT NULL
    OR EXISTS (SELECT 1 FROM location_drives d WHERE d.location_id = new.location_id AND d.present = 1) BEGIN
    UPDATE files SET drive_id = (
        SELECT d.id FROM location_drives d
        WHERE d.location_id = new.location_id AND d.present = 1
          AND substr(new.path, 1, length(d.path) + 1) = d.path || '/'
        ORDER BY length(d.path) DESC LIMIT 1
    ) WHERE id = new.id;
END;


-- A copy that goes to another work (a scan reading its name or its NFO
-- again, a merge, the owner's choice) leaves the close call that matched it
-- behind: it held only while the copy stayed where it was matched to.
CREATE TRIGGER copies_leave_close_calls AFTER UPDATE OF work_id ON copies
WHEN OLD.work_id != NEW.work_id
BEGIN
    DELETE FROM match_close_calls WHERE copy_id = NEW.id;
END;


-- A title in someone's My List that arrives, as a work gains its TMDB id
-- (a request's, a scan's, a match's), becomes that work in My List at
-- once, keeping when it was added (or the work's own, where it was listed
-- already), as a change of the profile's.
CREATE TRIGGER my_list_titles_arrived AFTER INSERT ON work_ids
WHEN new.provider = 'tmdb' AND EXISTS (SELECT 1 FROM my_list_titles m WHERE m.kind = new.kind AND m.tmdb = new.value)
BEGIN
    INSERT INTO profile_seq (profile_id, value)
    SELECT m.profile_id, 1 FROM my_list_titles m WHERE m.kind = new.kind AND m.tmdb = new.value
    ON CONFLICT (profile_id) DO UPDATE SET value = value + 1;
    INSERT INTO work_states (profile_id, work_id, listed, seq)
    SELECT m.profile_id, new.work_id, m.added, (SELECT q.value FROM profile_seq q WHERE q.profile_id = m.profile_id)
    FROM my_list_titles m WHERE m.kind = new.kind AND m.tmdb = new.value
    ON CONFLICT (profile_id, work_id) DO UPDATE SET listed = coalesce(listed, excluded.listed), seq = excluded.seq;
    INSERT INTO my_list_moved (profile_id, work_id, seq)
    SELECT m.profile_id, new.work_id, (SELECT q.value FROM profile_seq q WHERE q.profile_id = m.profile_id)
    FROM my_list_titles m WHERE m.kind = new.kind AND m.tmdb = new.value;
    DELETE FROM my_list_titles WHERE kind = new.kind AND tmdb = new.value;
END;


-- ==========================================================================
-- Accounts (accounts.md): triggers and views
-- ==========================================================================

-- The providers that sign people in: the one place that rule is written.
CREATE VIEW sign_in_providers_on AS
SELECT id, kind FROM sign_in_providers WHERE enabled = 1 AND in_use = 1;


-- Administration by a provider's group, while the provider is on: the one
-- place the rule is written, read wherever a role is.
CREATE VIEW admin_grants AS
SELECT l.account_id, l.admin_until
FROM sign_in_links l JOIN sign_in_providers_on p ON p.id = l.provider_id
WHERE l.admin_until IS NOT NULL;


-- The accounts that set two-step sign-in up before anything else: while
-- it's required, every account with a password and no second step. The
-- one place the rule is written, read wherever a session is.
CREATE VIEW two_step_setup_needed AS
SELECT a.id AS account_id
FROM accounts a JOIN sign_in_settings s ON s.id = 1
WHERE s.two_step_required = 1 AND a.password_hash IS NOT NULL
  AND NOT EXISTS (SELECT 1 FROM two_step t WHERE t.account_id = a.id);


-- The passkeys that work: made at the name passkeys belong to now.
CREATE VIEW working_passkeys AS
SELECT k.*
FROM passkeys k JOIN sign_in_settings s ON s.id = 1
WHERE k.rp_id = s.passkeys_rp_id;


-- The accounts with a second step: two-step sign-in on, or a passkey that
-- works.
CREATE VIEW accounts_with_second_step AS
SELECT a.id AS account_id
FROM accounts a
WHERE EXISTS (SELECT 1 FROM two_step t WHERE t.account_id = a.id)
   OR EXISTS (SELECT 1 FROM working_passkeys k WHERE k.account_id = a.id);


-- The accounts, other than the owner's, that sign in only with a password:
-- no link through a provider that's on, and no passkey that works. Password
-- sign-in stays on while there are any, so nobody is locked out. A disabled
-- account signs in no way, so it doesn't count.
CREATE VIEW password_only_accounts AS
SELECT a.id AS account_id, a.name
FROM accounts a
WHERE a.password_hash IS NOT NULL AND a.disabled = 0
  AND NOT EXISTS (SELECT 1 FROM profiles p WHERE p.account_id = a.id AND p.role = 1)
  AND NOT EXISTS (SELECT 1 FROM sign_in_links l JOIN sign_in_providers_on sp ON sp.id = l.provider_id
                  WHERE l.account_id = a.id)
  AND NOT EXISTS (SELECT 1 FROM working_passkeys k WHERE k.account_id = a.id);


-- Password sign-in stays on, whatever is stored, while it couldn't be
-- turned off: no single sign-on provider is on, or some account would sign
-- in only with a password. A row then.
CREATE VIEW password_sign_in_stays_on AS
SELECT 1 AS stays
WHERE NOT EXISTS (SELECT 1 FROM sign_in_providers_on WHERE kind = 'oidc')
   OR EXISTS (SELECT 1 FROM password_only_accounts);


-- A session whose link goes (unlinked, its provider removed, its issuer
-- changed) can't sign out there: its hint goes with the link.
CREATE TRIGGER sessions_hint_goes_with_the_link
AFTER UPDATE OF link_id ON sessions
WHEN NEW.link_id IS NULL AND NEW.sign_out_hint_sealed IS NOT NULL
BEGIN
    UPDATE sessions SET sign_out_hint_nonce = NULL, sign_out_hint_sealed = NULL WHERE id = NEW.id;
END;


-- A device signed in is seen as its session or token is used.
CREATE TRIGGER browser_seen AFTER UPDATE OF last_used ON sessions
WHEN NEW.last_used > OLD.last_used
BEGIN
    UPDATE sign_in_devices SET seen = NEW.last_used
    WHERE account = NEW.account_id AND device = NEW.sign_in_device AND seen < NEW.last_used;
END;


-- An app token can still be used after its device aged out at 90 days.
CREATE TRIGGER app_seen AFTER UPDATE OF last_used ON jellyfin_tokens
WHEN NEW.last_used > OLD.last_used AND NEW.sign_in_device IS NOT NULL
BEGIN
    INSERT INTO sign_in_devices(account, device, seen)
    VALUES (NEW.account_id, NEW.sign_in_device, NEW.last_used)
    ON CONFLICT(account, device) DO UPDATE SET seen = MAX(seen, excluded.seen);
END;


-- A profile's data goes with it (accounts.md#disabling-and-deleting): the
-- other parts keep it in plain columns, so it's removed here, whether the
-- profile is deleted alone or with its account.
CREATE TRIGGER profiles_data_goes AFTER DELETE ON profiles
BEGIN
    DELETE FROM playlists WHERE profile_id = old.id;
    DELETE FROM profile_seq WHERE profile_id = old.id;
    DELETE FROM work_states WHERE profile_id = old.id;
    DELETE FROM progress WHERE profile_id = old.id;
    DELETE FROM history WHERE profile_id = old.id;
    DELETE FROM profile_libraries WHERE profile_id = old.id;
    DELETE FROM playback_qualities WHERE profile_id = old.id;
END;


-- ==========================================================================
-- Live TV (live.md): triggers and views
-- ==========================================================================

-- A recording's work, when the catalog removes it: the work its copy or
-- want moved to (a merge moves both before the work goes), else none
-- (pruned). The catalog keeps works' ids; this follows them, as
-- `profiles_data_goes` follows profiles.
CREATE TRIGGER live_recordings_work_goes AFTER DELETE ON works
BEGIN
    UPDATE live_recordings SET work_id = COALESCE(
        (SELECT c.work_id FROM copies c WHERE c.id = live_recordings.copy_id AND c.work_id != old.id),
        (SELECT w.work_id FROM wants w WHERE w.id = live_recordings.want_id AND w.work_id != old.id)
    )
    WHERE work_id = old.id;
END;


-- ==========================================================================
-- Automation (automation.md): triggers and views
-- ==========================================================================

-- A profile or library going takes its requests with it (their foreign
-- keys): each is kept to be released first. A request whose connection
-- is gone has nothing there to release.
CREATE VIEW requests_to_release AS
    SELECT r.profile_id, r.library_id, r.connection_id, r.title_id, r.work_id, r.episodes, r.seasons,
           max(CASE i.provider WHEN 'tmdb' THEN i.value END) AS tmdb,
           max(CASE i.provider WHEN 'tvdb' THEN i.value END) AS tvdb,
           max(CASE i.provider WHEN 'imdb' THEN i.value END) AS imdb
    FROM requests r
    LEFT JOIN work_ids i ON i.work_id = r.work_id
    WHERE EXISTS (SELECT 1 FROM connections c WHERE c.id = r.connection_id)
    GROUP BY r.id;


CREATE TRIGGER requests_released_with_profile BEFORE DELETE ON profiles
BEGIN
    INSERT INTO requests_released (connection_id, title_id, work_id, episodes, seasons, tmdb, tvdb, imdb)
        SELECT connection_id, title_id, work_id, episodes, seasons, tmdb, tvdb, imdb
        FROM requests_to_release WHERE profile_id = old.id;
END;


CREATE TRIGGER requests_released_with_library BEFORE DELETE ON libraries
BEGIN
    INSERT INTO requests_released (connection_id, title_id, work_id, episodes, seasons, tmdb, tvdb, imdb)
        SELECT connection_id, title_id, work_id, episodes, seasons, tmdb, tvdb, imdb
        FROM requests_to_release WHERE library_id = old.id;
END;


-- The catalog moves the requests of a work it merges itself, before the
-- work goes (requests_merged.rs), where it knows which work they go to. A
-- work removed any other way takes its requests with it, each kept to be
-- released first, as with a profile or library.
CREATE TRIGGER requests_work_goes BEFORE DELETE ON works
BEGIN
    INSERT INTO requests_released (connection_id, title_id, work_id, episodes, seasons, tmdb, tvdb, imdb)
        SELECT connection_id, title_id, work_id, episodes, seasons, tmdb, tvdb, imdb
        FROM requests_to_release WHERE work_id = old.id;
    DELETE FROM requests WHERE work_id = old.id;
END;


-- A request going, however (its profile or library removed with it), takes
-- the wants no other request has and that aren't met.
CREATE TRIGGER requests_wants_go BEFORE DELETE ON requests
BEGIN
    DELETE FROM wants
    WHERE id IN (SELECT want_id FROM want_requests WHERE request_id = old.id)
      AND state NOT IN ('met', 'missed')
      AND NOT EXISTS (SELECT 1 FROM want_requests o WHERE o.want_id = wants.id AND o.request_id != old.id);
END;


-- An open want is got through a connection one of the requests it's for
-- was sent to: the one it has, while a request there is left, else
-- another's, one still there first. Once the last on its own goes
-- (removed, merged, or gone with its profile or library), it's wanted
-- anew on that one.
CREATE VIEW want_connections AS
SELECT v.want_id, r.connection_id,
       row_number() OVER (PARTITION BY v.want_id
                          ORDER BY c.id IS NULL, r.connection_id != w.rule_id, r.made, r.id) AS nth
FROM want_requests v JOIN wants w ON w.id = v.want_id JOIN requests r ON r.id = v.request_id
LEFT JOIN connections c ON c.id = r.connection_id;


CREATE TRIGGER wants_follow_requests AFTER DELETE ON want_requests
BEGIN
    UPDATE wants SET rule_id = n.connection_id, state = 'wanted', note = NULL, progress = NULL, done_at = NULL,
                     ended = NULL, since = CAST(unixepoch('subsec') * 1000 AS INTEGER),
                     seq = (SELECT value FROM catalog_seq WHERE id = 1)
    FROM (SELECT connection_id FROM want_connections WHERE want_id = old.want_id AND nth = 1) n
    WHERE id = old.want_id AND reason = 'request' AND state NOT IN ('met', 'missed')
      AND rule_id != n.connection_id;
END;


-- What each request asks for that can be watched, to tell whether a
-- profile has watched it all (automation.md#the-api): a film itself, or
-- every episode of the seasons asked for. A whole show, and a show's
-- coming episodes, have none: they're never all watched.
CREATE VIEW request_works (request_id, work_id) AS
    SELECT q.id, q.work_id FROM requests q JOIN works w ON w.id = q.work_id AND w.kind = 'movie'
    UNION ALL
    SELECT q.id, e.id FROM requests q
        JOIN works e ON e.root_id = q.work_id AND e.kind = 'episode'
        LEFT JOIN episode_numbers n ON n.work_id = e.id AND n."order" = 'aired'
        LEFT JOIN works s ON s.id = e.parent_id AND s.kind = 'season'
    WHERE q.episodes = 'seasons'
      AND coalesce(n.season, s."index") IN (SELECT value FROM json_each(q.seasons));


-- ==========================================================================
-- Notifications (notifications.md): triggers and views
-- ==========================================================================

CREATE VIEW notification_admins AS
    SELECT p.id FROM profiles p JOIN accounts a ON a.id = p.account_id
    WHERE p.main AND p.role IN (1, 2) AND NOT a.disabled;


CREATE TRIGGER notify_move AFTER UPDATE OF state ON moving_in_runs
WHEN NEW.state IN ('stopped', 'finished') AND NEW.state <> OLD.state
BEGIN
    INSERT INTO notification_events(profile, kind, subject, detail)
    SELECT id, 'move_finished', NEW.id, NEW.state FROM notification_admins;
END;


CREATE TRIGGER notify_invitation AFTER UPDATE OF used ON invitations
WHEN NEW.used IS NOT NULL AND OLD.used IS NULL
BEGIN
    INSERT INTO notification_events(profile, kind, since)
    SELECT id, 'invitation_used', NEW.used FROM notification_admins;
END;


CREATE TRIGGER notify_download AFTER UPDATE OF state ON downloads
WHEN NEW.state <> OLD.state AND (NEW.state = 'ready' OR
    (NEW.state = 'failed' AND NEW.error IN ('conversion','copy_gone')))
BEGIN
    INSERT INTO notification_events(profile, kind, subject, detail)
    VALUES (NEW.profile_id, 'download_ready', NEW.device_id, coalesce(NEW.error, 'ready'));
END;


CREATE TRIGGER notify_request AFTER UPDATE OF state ON wants
WHEN NEW.state = 'met' AND OLD.state <> 'met'
BEGIN
    INSERT INTO notification_events(profile, kind, subject, detail, since)
    SELECT r.profile_id, 'requests', r.work_id, hex(r.library_id), NEW.ended FROM want_requests wr
    JOIN requests r ON r.id = wr.request_id WHERE wr.want_id = NEW.id;
END;


-- A title in My List that arrived. The catalog tells of a listed work's own
-- arrival itself, where it knows a first one from a return
-- (crates/catalog/src/follows.rs).
CREATE TRIGGER notify_arrival AFTER INSERT ON my_list_moved
WHEN EXISTS (SELECT 1 FROM library_works WHERE work_id = NEW.work_id AND reachable > 0)
BEGIN
    INSERT INTO notification_events(profile, kind, subject)
    SELECT id, 'list_available', NEW.work_id FROM profiles WHERE id = NEW.profile_id;
END;


CREATE TRIGGER notify_password_changed AFTER UPDATE OF password_hash ON accounts
WHEN OLD.password_hash IS NOT NEW.password_hash
BEGIN
    INSERT INTO notification_events(profile, kind, detail)
    SELECT id, 'security', 'password_changed' FROM profiles WHERE main AND account_id = NEW.id;
END;


CREATE TRIGGER notify_disabled AFTER UPDATE OF disabled ON accounts
WHEN NEW.disabled AND NOT OLD.disabled
BEGIN
    INSERT INTO notification_events(profile, kind, detail)
    SELECT id, 'security', 'disabled' FROM profiles WHERE main AND account_id = NEW.id;
END;


CREATE TRIGGER notify_passkey_added AFTER INSERT ON passkeys
BEGIN
    INSERT INTO notification_events(profile, kind, detail)
    SELECT id, 'security', 'passkey_added' FROM profiles WHERE main AND account_id = NEW.account_id;
END;


CREATE TRIGGER notify_passkey_removed AFTER DELETE ON passkeys
BEGIN
    INSERT INTO notification_events(profile, kind, detail)
    SELECT id, 'security', 'passkey_removed' FROM profiles WHERE main AND account_id = OLD.account_id;
END;


CREATE TRIGGER notify_two_step_on AFTER INSERT ON two_step
BEGIN
    INSERT INTO notification_events(profile, kind, detail)
    SELECT id, 'security', 'two_step_on' FROM profiles WHERE main AND account_id = NEW.account_id;
END;


CREATE TRIGGER notify_two_step_off AFTER DELETE ON two_step
BEGIN
    INSERT INTO notification_events(profile, kind, detail)
    SELECT id, 'security', 'two_step_off' FROM profiles WHERE main AND account_id = OLD.account_id;
END;


CREATE TRIGGER notify_app_password AFTER INSERT ON app_passwords
BEGIN
    INSERT INTO notification_events(profile, kind, detail)
    SELECT id, 'security', 'app_password' FROM profiles WHERE main AND account_id = NEW.account_id;
END;


CREATE TRIGGER notify_appointed AFTER UPDATE OF role ON profiles
WHEN OLD.role NOT IN (1, 2) AND NEW.role = 2 AND NEW.main
BEGIN
    INSERT INTO notification_events(profile, kind, subject)
    SELECT id, 'new_administrator', NEW.id FROM notification_admins;
END;


CREATE TRIGGER notify_administrator AFTER INSERT ON profiles
WHEN NEW.role = 2 AND NEW.main
BEGIN
    INSERT INTO notification_events(profile, kind, subject)
    SELECT id, 'new_administrator', NEW.id FROM notification_admins;
END;


CREATE TRIGGER notify_unreadable AFTER UPDATE OF unreadable ON locations
WHEN NEW.unreadable IS NOT OLD.unreadable AND EXISTS (
    SELECT value FROM json_each(NEW.unreadable) EXCEPT SELECT value FROM json_each(OLD.unreadable)
)
BEGIN
    INSERT INTO notification_events(profile, kind)
    SELECT id, 'scan_problems' FROM notification_admins;
END;


CREATE TRIGGER notify_problem AFTER INSERT ON files
WHEN (NEW.probe_error IS NOT NULL OR NEW.probe_tries > 0)
BEGIN
    INSERT INTO notification_events(profile, kind)
    SELECT id, 'scan_problems' FROM notification_admins;
END;


CREATE TRIGGER notify_broken AFTER UPDATE OF probe_error, probe_tries ON files
WHEN OLD.probe_error IS NULL AND OLD.probe_tries = 0 AND (NEW.probe_error IS NOT NULL OR NEW.probe_tries > 0)
BEGIN
    INSERT INTO notification_events(profile, kind)
    SELECT id, 'scan_problems' FROM notification_admins;
END;


CREATE TRIGGER forget_notification_device AFTER DELETE ON account_devices
BEGIN
    DELETE FROM push_subscriptions WHERE device_id = OLD.id AND profile_id IN
        (SELECT id FROM profiles WHERE account_id = OLD.account_id);
END;


-- A request and a list entry can arrive in either order during a scan. A
-- request takes the place of a My List notice only for a profile that hears
-- of its requests on some channel: with those off it would hear of neither.
CREATE VIEW notification_inbox AS
    SELECT e.*, CASE WHEN kind = 'list_available' AND EXISTS (
        SELECT 1 FROM requests r WHERE r.profile_id = e.profile AND r.work_id = e.subject
    ) AND NOT EXISTS (
        SELECT 1 FROM notification_settings s WHERE s.profile = e.profile
        AND json_type(s.choices, '$.kinds.requests') = 'object'
        AND NOT EXISTS (SELECT 1 FROM json_each(s.choices, '$.kinds.requests') WHERE value)
    ) THEN 'superseded' ELSE kind END AS category FROM notification_events e;


CREATE VIEW notification_services AS
 SELECT integration AS service,id, json_extract(config,'$.origin') AS origin,
 json_extract(config,'$.audience') AS audience, json_extract(config,'$.revision') AS revision
 FROM connections WHERE integration IN ('ntfy','discord')
 UNION ALL SELECT 'email',coalesce(configured,(SELECT id FROM connections WHERE integration='smtp' LIMIT 1)),NULL,audience,NULL
 FROM notification_mail;


CREATE VIEW notification_routes AS
 SELECT s.service,s.id,s.origin,p.id AS profile,t.nonce,t.sealed,
 CASE WHEN s.service='email' THEN e.verified END AS address
 FROM notification_services s CROSS JOIN profiles p
 LEFT JOIN account_email e ON e.account_id=p.account_id
 LEFT JOIN notification_targets t ON t.service=s.service AND t.profile=p.id
 WHERE s.id IS NOT NULL AND (s.audience='everyone' OR (s.audience='admins' AND p.role IN (1,2)))
 AND ((s.service='email' AND p.main AND e.verified IS NOT NULL) OR t.id IS NOT NULL)
 UNION ALL SELECT s.service,s.id,s.origin,NULL,t.nonce,t.sealed,NULL
 FROM notification_services s JOIN notification_targets t ON t.service=s.service
 WHERE s.audience!='off' AND t.profile IS NULL;


CREATE TRIGGER notification_target_removed AFTER DELETE ON notification_targets BEGIN
 DELETE FROM notification_outbox WHERE service=OLD.service AND shared=(OLD.profile IS NULL)
 AND (OLD.profile IS NULL OR story IN (SELECT id FROM notifications WHERE profile=OLD.profile));
END;


CREATE TRIGGER notification_origin AFTER UPDATE OF config ON connections WHEN NEW.integration IN ('ntfy','discord') BEGIN
 DELETE FROM notification_targets WHERE service=NEW.integration AND json_extract(OLD.config,'$.origin') IS NOT json_extract(NEW.config,'$.origin');
 DELETE FROM notification_outbox WHERE service=NEW.integration AND (json_extract(NEW.config,'$.audience')='off'
 OR (NOT shared AND json_extract(NEW.config,'$.audience')='admins' AND story IN
 (SELECT n.id FROM notifications n JOIN profiles p ON n.profile=p.id WHERE p.role NOT IN (1,2))));
END;


CREATE TRIGGER notification_role AFTER UPDATE OF role ON profiles WHEN NEW.role NOT IN (1,2) BEGIN
 DELETE FROM notification_outbox WHERE NOT shared AND story IN (SELECT id FROM notifications WHERE profile=NEW.id)
 AND service IN (SELECT service FROM notification_services WHERE audience='admins');
END;


CREATE TRIGGER notification_audience AFTER UPDATE ON notification_mail BEGIN
 DELETE FROM notification_outbox WHERE service='email' AND (NEW.audience='off' OR (NEW.audience='admins'
 AND story IN (SELECT n.id FROM notifications n JOIN profiles p ON n.profile=p.id WHERE p.role NOT IN (1,2))));
END;


CREATE TRIGGER notification_disconnect AFTER DELETE ON connections WHEN OLD.integration='smtp' BEGIN
 DELETE FROM notification_outbox WHERE service='email';
END;


CREATE TRIGGER notification_address AFTER DELETE ON account_email BEGIN
 DELETE FROM notification_outbox WHERE service='email' AND story IN
 (SELECT n.id FROM notifications n JOIN profiles p ON n.profile=p.id WHERE p.account_id=OLD.account_id);
END;


-- The mail server used until now isn't any more, so nor is its outage one
-- to say has ended.
CREATE TRIGGER notification_mail_server AFTER UPDATE OF configured ON notification_mail BEGIN
 DELETE FROM notification_failures WHERE kind='connection_unhealthy'
 AND (subject=OLD.configured OR subject IN (SELECT id FROM connections WHERE integration='smtp'));
END;


-- As disconnecting one saved does.
CREATE TRIGGER notification_unset AFTER UPDATE OF configured ON notification_mail
 WHEN NEW.configured IS NULL AND NOT EXISTS (SELECT 1 FROM connections WHERE integration='smtp') BEGIN
 DELETE FROM notification_outbox WHERE service='email';
END;
