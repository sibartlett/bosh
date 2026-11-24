-- The catalog's schema (specs/catalog.md), written whole for the spec
-- before the first release, and reviewed against Pley's 66 migrations.
--
-- Conventions, for this and every part's migrations:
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
    seq               INTEGER NOT NULL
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
    UNIQUE (library_id, connection_id, root)
);
CREATE INDEX locations_by_connection ON locations (connection_id);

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
    seq               INTEGER NOT NULL
);
CREATE INDEX works_children ON works (parent_id, "index");
CREATE INDEX works_by_root ON works (root_id, kind);
CREATE INDEX works_by_title ON works (kind, sort_title);
CREATE INDEX works_by_added ON works (kind, added DESC);
CREATE INDEX works_by_date ON works (kind, date DESC);
CREATE INDEX works_by_rating ON works (kind, audience_rating DESC);
CREATE INDEX works_gone ON works (copies_gone) WHERE copies_gone IS NOT NULL;
CREATE INDEX works_by_seq ON works (seq);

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
    work_id           BLOB NOT NULL REFERENCES works (id) ON DELETE CASCADE,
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
    -- The provider's own rank, best first.
    rank              INTEGER NOT NULL DEFAULT 0,
    -- The one shown for its kind.
    chosen            INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX artwork_by_work ON artwork (work_id, kind, chosen DESC, rank);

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
    UNIQUE (location_id, path)
);
CREATE INDEX files_by_fingerprint ON files (fingerprint, size) WHERE fingerprint IS NOT NULL;
CREATE INDEX files_by_change ON files (change_seq);
CREATE INDEX files_missing ON files (missing_since) WHERE missing_since IS NOT NULL;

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
    seq               INTEGER NOT NULL
);
CREATE INDEX copies_by_work ON copies (work_id);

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
    PRIMARY KEY (library_id, work_id)
) WITHOUT ROWID;
CREATE INDEX library_works_by_work ON library_works (work_id);
CREATE INDEX library_works_by_parent ON library_works (library_id, parent_id);
CREATE INDEX library_works_by_root ON library_works (library_id, root_id, kind);
CREATE INDEX library_works_by_added ON library_works (library_id, kind, added DESC);

-- Wants on works, which automation makes and changes (automation.md#wants).
CREATE TABLE wants (
    id                BLOB PRIMARY KEY,
    work_id           BLOB NOT NULL REFERENCES works (id) ON DELETE CASCADE,
    -- recording; later manual, fulfiller, request, list
    reason            TEXT NOT NULL,
    -- The recording rule, connection, request or list that made it.
    rule_id           BLOB,
    library_id        BLOB NOT NULL REFERENCES libraries (id) ON DELETE CASCADE,
    -- The profile that made the rule or asked.
    by_profile        BLOB,
    -- wanted, recording, met, missed; later searching, downloading,
    -- importing, upgrade_wanted
    state             TEXT NOT NULL,
    -- Why it was missed, or what Radarr or Sonarr last said.
    note              TEXT,
    since             INTEGER NOT NULL,
    "until"           INTEGER,
    -- When it was met or missed, for keeping it 30 days after.
    ended             INTEGER,
    seq               INTEGER NOT NULL
);
CREATE INDEX wants_by_work ON wants (work_id);
CREATE INDEX wants_by_state ON wants (state, "until");
CREATE INDEX wants_by_rule ON wants (rule_id) WHERE rule_id IS NOT NULL;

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
    seq               INTEGER NOT NULL
);
CREATE INDEX people_by_name ON people (sort_name);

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

-- Collections and playlists -------------------------------------------------

-- Categories that group a library's collections (Pley's: Highlights, Box
-- sets…), built in or the owner's.
CREATE TABLE collection_categories (
    id                BLOB PRIMARY KEY,
    library_id        BLOB NOT NULL REFERENCES libraries (id) ON DELETE CASCADE,
    -- A built-in category's key, translated when shown; NULL for the owner's.
    builtin           TEXT,
    title             TEXT,
    -- A label whose works make the category's collections, if any.
    from_label        TEXT COLLATE NOCASE,
    position          INTEGER NOT NULL
);
CREATE INDEX collection_categories_by_library ON collection_categories (library_id, position);

CREATE TABLE collections (
    id                BLOB PRIMARY KEY,
    library_id        BLOB NOT NULL REFERENCES libraries (id) ON DELETE CASCADE,
    category_id       BLOB REFERENCES collection_categories (id) ON DELETE SET NULL,
    -- recently_added, recently_released, top_rated, top_unwatched; NULL
    -- for any other. Its name is translated until an administrator renames it.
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
    seq               INTEGER NOT NULL
);
CREATE INDEX collections_by_library ON collections (library_id, sort_title);
CREATE UNIQUE INDEX collections_builtin ON collections (library_id, builtin) WHERE builtin IS NOT NULL;
CREATE INDEX collections_on_home ON collections (home_position) WHERE home_position IS NOT NULL;

-- A provider collection's id, one collection per library and id.
CREATE TABLE collection_ids (
    provider          TEXT NOT NULL,
    value             TEXT NOT NULL,
    -- Its collection's library, for one per library and id.
    library_id        BLOB NOT NULL REFERENCES libraries (id) ON DELETE CASCADE,
    collection_id     BLOB NOT NULL REFERENCES collections (id) ON DELETE CASCADE,
    PRIMARY KEY (provider, value, library_id)
) WITHOUT ROWID;

-- Labels on collections, for Kometa.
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
    seq               INTEGER NOT NULL
);
CREATE INDEX playlists_by_profile ON playlists (profile_id, title);

-- One row per entry: a work can be in a playlist twice.
CREATE TABLE playlist_entries (
    id                BLOB PRIMARY KEY,
    playlist_id       BLOB NOT NULL REFERENCES playlists (id) ON DELETE CASCADE,
    work_id           BLOB NOT NULL REFERENCES works (id) ON DELETE CASCADE,
    position          REAL NOT NULL
);
CREATE INDEX playlist_entries_in_order ON playlist_entries (playlist_id, position);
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
    PRIMARY KEY (profile_id, work_id)
) WITHOUT ROWID;
CREATE INDEX work_states_listed ON work_states (profile_id, listed DESC) WHERE listed IS NOT NULL;
CREATE INDEX work_states_by_seq ON work_states (profile_id, seq);
CREATE INDEX work_states_by_work ON work_states (work_id);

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
    how               TEXT NOT NULL DEFAULT '{}'
);
CREATE INDEX history_by_profile ON history (profile_id, started DESC);
CREATE INDEX history_by_time ON history (started DESC);
CREATE INDEX history_by_work ON history (work_id);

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
    name              TEXT NOT NULL
);
CREATE INDEX search_names_by_id ON search_names (id);

CREATE VIRTUAL TABLE search_words USING fts5 (
    name,
    content = 'search_names',
    content_rowid = 'rowid',
    tokenize = 'unicode61 remove_diacritics 2'
);

CREATE VIRTUAL TABLE search_chars USING fts5 (
    name,
    content = 'search_names',
    content_rowid = 'rowid',
    tokenize = 'trigram'
);

CREATE TRIGGER search_names_added AFTER INSERT ON search_names BEGIN
    INSERT INTO search_words (rowid, name) VALUES (new.rowid, new.name);
    INSERT INTO search_chars (rowid, name) VALUES (new.rowid, new.name);
END;

CREATE TRIGGER search_names_removed AFTER DELETE ON search_names BEGIN
    INSERT INTO search_words (search_words, rowid, name) VALUES ('delete', old.rowid, old.name);
    INSERT INTO search_chars (search_chars, rowid, name) VALUES ('delete', old.rowid, old.name);
END;

CREATE TRIGGER search_names_changed AFTER UPDATE OF name ON search_names BEGIN
    INSERT INTO search_words (search_words, rowid, name) VALUES ('delete', old.rowid, old.name);
    INSERT INTO search_chars (search_chars, rowid, name) VALUES ('delete', old.rowid, old.name);
    INSERT INTO search_words (rowid, name) VALUES (new.rowid, new.name);
    INSERT INTO search_chars (rowid, name) VALUES (new.rowid, new.name);
END;
