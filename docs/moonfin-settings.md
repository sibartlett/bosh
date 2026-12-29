# Moonfin settings and provider requests

[JF27](https://github.com/sibartlett/bosh/issues/1153) audits Moonfin Core
3.2.0 with the Jellyfin build of Moonbase 3.2.0.0. Bosh now syncs the 396
ordinary preferences identified below. [Current behavior](../specs/jellyfin.md#moonbase-settings)
includes discovery by default and discarding personal keys on receipt.
The JF28 recommendations below informed that implementation.

## Reproduce the inventory

The [Web and plugin release hashes](moonbase.md#reproduce-it) and
[browser and direct results](moonbase-compatibility.md#what-the-release-did)
come from the earlier checks. The field counts, defaults, request paths and
gates below come from reading the corresponding release tags. No provider
account, native device or live metadata response is part of this audit.

From the repository root with Git and Python 3.11 or later, run the following.
Only the clones need network access.

```sh
scratch=$(mktemp -d)
git clone --depth 1 --branch 3.2.0 https://github.com/Moonfin-Client/Moonfin-Core.git "$scratch/core"
git clone --depth 1 --branch 3.2.0 https://github.com/Moonfin-Client/Plugin.git "$scratch/plugin"
python3 tools/jellyfin/moonfin_settings.py "$scratch/core" "$scratch/plugin"
python3 -m unittest discover -s tools/jellyfin
```

Expect a match and `OK`. The [generator](../tools/jellyfin/moonfin_settings.py)
reads Git blobs at [d0eb05e][core] and [6d9a6c4][plugin]. Use `--write` to
regenerate the [JSON Lines inventory](../tools/jellyfin/moonfin_settings.jsonl).
It joins the [sync table][fields] and [preferences][prefs] to the
[plugin profile][profile], checks the extra serializer names and extracts
the row defaults. Manual codecs, desktop choices for platform expressions,
merge exceptions and recommendations are reviewed annotations. Recheck
them against the linked methods before changing either pin. After reviewing
a release change, update the offline test's digest of the source evidence.
It excludes the proposed scope and validation rules.

Each of the first 433 records describes one case-sensitive profile property.

- `name`, `pref`, `codec` and `options` identify the JSON name, local table
  preference, conversion and any enum set, normalizer or receive-only flag.
  `default` is the local fallback in wire form for a non-Apple native desktop,
  before migrations, setup and server values. `platform` records variations.
  For example, Web doesn't satisfy `isDesktop` for the keyboard. A system
  clock preference can seed true, and Jellyfin user configuration can seed
  languages and subtitle mode. No server default follows from these examples.
- `post` describes actual inclusion. `apply` selects the client reader and
  `reset` describes local removal before pulling again. `none` means the
  client has no entry here. `plugin` gives the nullable C# type, with null
  for an absent property. `merge` describes the plugin's profile save.
  `scope` and `rule` are **proposals for Bosh**.
- The last five records list the [envelope and nested properties][envelope],
  including the legacy flat fields, all Home and Seerr row names and
  [Kids Mode contacts][kids]. These are separate namespaces. For example,
  `mediaBarEnabled` exists on the old envelope and in Core's upload, but
  has no property in the plugin's v2 profile.

The [offline fixtures](../tools/jellyfin/test_moonfin_settings.py) build
requests from those records. For example, run this from the root to check
the three synthetic uploads without printing any values.

```sh
PYTHONPATH=tools/jellyfin python3 - <<'PY'
from test_moonfin_settings import desktop, mixed
for body in (desktop(), desktop(keys=True), desktop(customized=True, keys=True)):
    print(len(body["profile"]))  # 411, 413, 417
assert "unknown" in mixed()["profile"]
PY
```

Use `mixed()` for negative tests, including JSON inside strings and keys
inside maps. These are constructed examples. The [observed counts](moonbase.md#what-crosses-the-wire)
alone cannot identify which optional fields were sent. Never capture a
personal profile, request URL, header, settings body or provider error.

## What Core sends and applies

All paths below are relative to `/Moonfin/`. For Jellyfin the
[endpoint helper][endpoint] uses the server root and MediaBrowser token.
The [Ping checks](moonbase.md#what-a-successful-ping-means) still apply.
Missing `pushSupported` enables push notifications. This flag doesn't
control settings uploads.

1. [Login][login] reads `Settings/Resolved/{profile}` using the saved
   target or current form factor. Targets are global, desktop, mobile and tv.
   On first discovery a missing result returns early. Even an empty object
   enables local sync, applies values, marks initialization and starts
   `Settings/Stream`. Initialization is per server. The sign-in read tracks
   the user too. Later logins can still open the stream with sync off.
   Selecting a target records a snapshot. [Load, Save and Reset][panel]
   operate on the selected target. The local enable switch defaults off and
   enabling it forces a push. Neither that switch nor the target travels
   inside the profile.
2. The [preference listener][builder] waits one second and defers during
   sign-in. Screens can also push immediately. For example, changing
   [rating sources][rating-editor] calls push directly. Resetting those
   ratings forces a full push of the new local state, without a DELETE.
   [Push][push] requires plugin availability and local sync. It sends
   `POST Settings/Profile/{profile}` with `{"clientId":"moonfin-flutter","profile":{…}}`.
   Core sends the whole local profile, including inherited values, even
   after one edit. It doesn't use the envelope replacement endpoint.
   A matching JSON snapshot for server and target suppresses echoes.
   That snapshot key lacks a user ID. Never use it for access control.
   Save and the TV download button migration can force a push. Failures
   leave the previous snapshot and are swallowed. Web can report success
   after failure. Confirm with a second authenticated read.
3. On `settingsUpdated`, [pull][pull] tries to flush unsent changes before
   reading and skips application if still dirty after the read. This check
   needs a previous snapshot. Manual Load goes straight to a resolved read.
   A missing result leaves local state intact. [Apply][apply] batches
   writes, suppresses outgoing changes and snapshots the rebuilt local
   profile. A device that missed an event or got 404 can later re-upload
   old settings.
4. [Reset][reset] cancels a queued push. It sends `DELETE Settings/Profile/{profile}`
   for a device or `DELETE Settings` for global, **including all devices**.
   On failure it reports failure without clearing local preferences. On
   success it removes the target snapshot (all for global), clears the
   indicated preferences including bare fallback keys, resets Seerr rows
   and its filter, refreshes navigation and tries another pull. Failure of
   that pull doesn't undo the reset. Receive-only entries and individually
   selected row images outside the table survive local removal.

### Field accounting

The [table][fields] has 408 entries. Core normally exports 400. The
`stored` fields are `hideDetailsMediaDescriptionMovie`,
`hideDetailsMediaDescriptionEpisode` and `homeRowTypes`, only when present
locally. Migrations can set them. Five entries say receive-only.

The [builder][builder] adds eleven unconditional fields, then up to three
more. The first eleven cover Seerr's filter, the Since You Watched count,
three media bar choices, three rating lists, Home order, Home sections
and Seerr rows. `pairs` means at least one explicitly chosen image type
outside Continue Watching and the sentinel row. `key` means a nonempty
TMDB or MDBList key other than the literal string `null`. **Both keys
bypass receive-only.** Whitespace passes this test. The total is 411–417.

The [reader][apply] uses all 408 entries with a nonempty last server ID.
The local store scopes each table key to server and user with fallback to
the bare key. Seerr has its own active-user store. The table uses exact
camelCase names even though some manual readers also try PascalCase.

- [Codecs][codecs] take JSON Booleans, integers, numbers and strings.
  `textAsInt` sends the media bar count as an integer (fallback 10).
  `intAsText` sends blur values as decimal strings. `colorAsText` sends
  `#AARRGGBB`, also reading RGB hex and an optional hash. `enumName` matches
  names ignoring case. Theme Default travels as an empty string. `csvList`
  splits local comma-separated strings, drops empty entries on export
  and joins incoming string arrays. Wrong list element types can throw.
  Unknown enum names and absent scalar fields generally leave local values.
- Before applying keys, Core substitutes a nonempty effective local value
  for a missing, empty or literal `null` server key. A supplied real value
  can replace it. A missing Kids Mode list clears its local IDs. Core
  separately applies or clears `kidsModeGrownUps` (user ID and title).
  None of those four Kids Mode fields uploads. Twelve plugin properties
  have no Core reader or writer here, including `seerrApiKey`.
- [Manual readers][manual] prefer media bar mode over its old switch,
  normalize content type and translate rating source names. An empty
  detail rating list clears the selection. Empty Home and media bar lists
  keep local choices. Row image pairs update named rows only. The newer
  encoded row styles and old style, overlay and image preferences are
  reconciled together. Preview mode and navbar position can change on apply.
- [Home][apply] sorts a usable `homeSections` list by order, renumbers,
  updates row toggles, raises the Since You Watched count if needed,
  retains missing custom rows and Seerr sliders and appends missing
  built-ins disabled. Otherwise `homeRowOrder` can rebuild the layout,
  preserving dynamic sections and consulting row switches. Empty or
  unrecognized order uses fallback rows. A nonempty `seerrRows.rowOrder`
  enables listed rows and disables the rest. An empty order has no effect.

## What the plugin keeps

The [controller][controller] takes the signed-in user from claims.
`POST Settings` accepts `settings`, optional `clientId` and `mergeMode`.
[The store][store] defaults to merge. Any supplied mode other than exact
`merge` takes the replacement path. It replaces the envelope, retaining
administrator tailoring separately. The store stamps schema 2, time and
client ID or `unknown`. The model defaults `syncEnabled` to true. Legacy
flat fields are for migration. Hidden-content baselines and tailored keys
are bookkeeping. Bosh should never import either.

A profile POST merges into one layer. [MergeProfile][merge] skips nulls
and omissions and replaces supplied properties as units (`set`), including
false, zero, empty lists and nested objects. A new layer can be assigned
directly. The exceptions matter for a partial writer.

- `key` skips blanks and literal `null` on merge into an existing layer.
  The plugin strips copies of configured TMDB and MDBList keys on save.
  [Resolution][resolve] can **supply configured keys** when the resolved
  personal value is blank. This is separate from the no-file fallback
  to administrator defaults or 404. The [direct test](moonbase.md#what-crosses-the-wire)
  also found personal Seerr, TMDB and MDBList values on another device.
- `globalMap` folds hidden item and series IDs with timestamps into global
  maps using per-device baselines. `layout` treats an order without
  sections as replacing the old detailed layout. Custom row changes can
  propagate across profiles. `ignore` has no v2 profile property.
- Read precedence is device, global, device administrator default, global
  administrator default. Empty administrator device collections fall
  through. Empty default rating lists can also fall through and
  `rtAudience` becomes `tomatoes_audience`. Both layout fields resolve
  from one layer. A missing order can be derived from enabled built-ins.
- [Device delete][delete] removes that layer. Global profile delete gives
  400. Full delete removes the file and recovery copies. Neither delete
  path broadcasts like a changed save. Bosh already invalidates on reset.

## JF28 preference boundaries

[JF28](https://github.com/sibartlett/bosh/issues/1154) owns ordinary
preferences. Preserve the existing eight nullable switches on upgrade
and restart. Keep [Bosh's profile and session checks](../specs/jellyfin.md#moonbase-settings)
on every route and recheck the same credential at commit and delivery.
A device target never selects a user. Keep Bosh player preferences and
Jellyfin display preferences independent.

| Inventory scope | Count | Recommended treatment |
| --- | ---: | --- |
| ordinary | 396 | Sync typed preferences on global and each device, including appearance, playback, subtitles and validated layouts. |
| device | 15 | Discard local storage, download automation, activity reporting, diagnostics, notification opt-ins, cross-server and Seerr activation switches. A remote save mustn't turn these on. |
| server | 7 | Discard Kids Mode lists, blocked ratings and client safety switches. Enforce Bosh restrictions independently. |
| credential | 2 | Drop until separate, informed consent under JF30. |
| unsupported | 13 | Drop other plugin-only fields and hidden viewing-history maps. Those maps need deletion baselines and carry viewing activity. |

### Validation rules

The [implemented rules](../specs/jellyfin.md#moonbase-settings) follow these
ceilings, independent of upstream validation. Keep the
256 KiB request limit before decoding, including discarded data. Bound
JSON depth to eight and each stored layer to 48 KiB encoded, checking
the final merged size. Reject duplicate keys, malformed JSON, wrong
supported types, invalid schema or mode, oversize results and writes
with no supported value atomically. Drop unknown and excluded fields at
every depth. Construct new typed values. Never keep the original document,
a raw nested string, a partial parse or arbitrary extension data.

- `boolean` accepts only true or false. For `integer` and `decimal` accept
  finite values within the released control's range, at most ±1,000,000.
  Require integral JSON for integer fields. Constrain percentages to
  0–100, positive intervals to at least 1, `sinceYouWatchedNumRows` to
  1–5, `textAsInt` to multiples of five from 5 to 30 and `intAsText`
  to canonical digits for 0–100.
  Require eight hex digits after the hash for `colorAsText`.
- For `enumName` use the named set in `options` across device classes.
  For `text` use the control's finite choices, supported language codes,
  fonts or numeric choices. Cap tokens at 64 UTF-8 bytes. Allow the empty
  sentinel only where defined. For `csvList` accept up to 128 distinct
  known row, button, tab, metadata, section or holiday names in order,
  never arbitrary strings or comma injection. For `ratings` use at most
  32 [known sources][rating-editor], using the wire spellings
  metacriticUser, myAnimeList, rogerEbert and legacy aniList.
  For `genres` use at most 64 exact visible
  catalog names of at most 128 bytes. Resolve `customThemeId` against
  offered themes or allow the empty default.
- For `visibleIds` check at most 128 Bosh IDs of the correct kind against
  current visibility on write and read. Studios use a comma-separated
  string, the others arrays. Keep order and remove duplicates. Never
  grant access through a stored reference.
- For `mediaBarMode` accept [released modes][bar], deriving the Boolean
  `mediaBarEnabled` for compatibility. Only a standalone switch selects
  moonfin or off. `mediaBarContentType` takes both, movies or tvshows.
  Parse `mediaBarNewReleaseKinds` as up to four distinct comma-separated
  choices (newSeries, newSeason, newEpisodes, newMovie). Parse
  `mediaSegmentActions` as up to 16 distinct known segment names paired
  with doNothing (also accepted as nothing), skip or askToSkip, as in `intro:askToSkip,outro:skip`.
- For `homeSections` accept up to 128 [rows][sections]. Rebuild built-ins
  from a known type other than none, Boolean enabled and integer order
  0–1023. Stable-sort ties and renumber (the shipped defaults repeat order
  values). `homeRowOrder` names enabled built-ins. Discard `none` placeholders
  for dynamic rows. For `seerrRows` keep only `rowOrder` with up to 13 known
  unique names. Discard the plugin's other six nested switches.
- [Row styles][styles] can hide private data **in map keys**. Decode
  `homeRowTypes` once (16 KiB, 129 entries), require `all` and allow only
  `builtin:<known row>` overrides. Require carousel, modern or classic
  type, allowing empty for inherited overrides, optional Boolean details
  and poster, thumb or banner imageType. Re-encode the projection.
  `homeRowImageTypes` is up to 128 known row:image pairs separated by
  commas, excluding none and resume. Continue Watching uses its own field.
- [Dynamic rows][custom] can contain arbitrary server IDs, labels and
  `pluginAdditionalData`, itself a string containing JSON. Their stable ID
  can duplicate all of that data. Drop unrecognized dynamic entries whole.
  For JF31 support only validated references, starting with custom TMDB
  lists and collections. Require literal custom source and server, a
  `custom_row_` ID with at most 19 digits, type none, the same enabled/order
  checks and a definition of at most 2 KiB. Rebuild from approved source,
  type, a positive decimal list ID of at most 18 digits, known sort choices
  and Boolean `show_user_ratings`. Generate display text from trusted
  metadata. Never store arbitrary labels, URLs, query strings, usernames,
  credentials or extra parameters. `mediaBarExternalLists` may reference
  only known chart names or accepted custom IDs (128 entries). Apply the
  same checks to direct requests even if no layout was ever saved.

### Partial writes and resets

1. Validate the whole operation before changing anything. For a profile
   save or envelope merge, update only supplied supported fields in named
   layers in commit order. Preserve omitted fields, other devices, false,
   zero and allowed empty lists. Reject null ordinary values. A supplied
   list replaces its value. Merge a projected object only at known supplied
   leaves. An object with no acceptable leaves contributes nothing.
   Never turn a discarded or wholly unsupported layout into an empty one.
2. Resolve Home sections and order as a pair. Prefer usable sections and
   derive order. An explicit legacy order alone supersedes detailed
   sections in that layer. Omission of both preserves both. Avoid copying
   rows into other targets. Full client snapshots can pin inherited
   values or overwrite concurrent edits. Equality to global cannot prove
   intent. Preserve explicit overrides until reset.
3. Keep explicit envelope `replace` as the existing whole ordinary-settings
   replacement, including dropping omitted devices. Require a nonempty
   valid projection and reject a supplied layer containing only discarded
   data on replacement. Never interpret a profile POST, unknown mode or
   reset as that operation. Keep absent values absent and use 404 for an
   empty resolution. Sending defaults would start automatic sync.
4. Device DELETE restores inheritance only there. Full DELETE clears all
   layers. Remove empty records. After commit send only the existing
   invalidation to that profile on a change. Test no-op, restart, concurrent
   writes, revoked sessions, two users on one device and reset followed by
   a stale full upload. No server reset can wipe offline client state.

## Provider request map for JF29 and JF31

These are Core's GETs relative to `/Moonfin/`. A [successful Ping][ping]
is the base condition for the advertised controls. The plugin hardcodes
support for thumbs, links, reviews, details and discover charts, while
`tmdbAvailable` and `mdblistAvailable` reflect configured keys. Core reads
each independently, default false. Some requests only need a signed-in
Jellyfin endpoint and can arrive with flags off.

### JF29 metadata

[Core's repository][tmdb] normally requires a JSON object with
`success: true` and absent or null `error`. Failures generally leave the
feature empty. Details, NextEpisode and images have separate readers.
[The plugin][tmdb-server] normally looks up the global personal key then
the configured key. The two studio cache routes can serve existing images
or metadata. No request below needs a TMDB key from Bosh on the client.

| Path under Tmdb/ and query | Trigger and response consumed |
| --- | --- |
| NextEpisode `tmdbId` | [Upcoming episodes][next] tries Sonarr through Seerr first. With a nonempty local TMDB key it then calls TMDB `/3/tv/{id}` directly, with no proxy retry. Without one it asks Moonbase for `success`, parseable `airDate`, `seasonNumber`, `episodeNumber` and `name`. |
| EpisodeRating `tmdbId,season,episode` | Series TMDB ID, positive `voteAverage`. [Rating preferences][ratings] require additional ratings, episode ratings and tmdb in that surface's sources. No dedicated Ping flag. |
| SeasonRatings `tmdbId,season` | `episodes[]` with integer `episodeNumber` and positive `voteAverage`. The repository seeds the episode cache. No caller of `getSeasonRatings` in the pinned Core lib. Test the contract separately. |
| Details `type,tmdbId` or `type,imdbId` | `tmdbDetailsSupported` enables outside-title previews. A plain object with overview, rating, genres, runTimeTicks, backdropPath, logoPath and trailerUrl. Use failure status for unavailable details. |
| Thumb same IDs | Requires both `tmdbAvailable` and `tmdbThumbsSupported`. Image URL with Jellyfin token in query. Plugin redirects to TMDB artwork or gives 404. |
| PersonLinks `tmdbId` | `tmdbPersonLinksSupported` and visible person links section. Reads imdbId, homepage, instagram, twitter, facebook, tiktok and youtube. |
| Reviews `tmdbId,type,language` | `tmdbReviewsSupported` and visible reviews section. `reviews[]` needs nonempty content, with optional author, rating, createdAt, avatarUrl and url. |
| ProductionCompanies `tmdbId,type` | Details studio list. `companies[]` with numeric id, name, hasLogo and optional logoUrl. Falls back to names. |
| StudioLogos | Studios row reads `companies[]` with name and logoUrl, matching by lowercased trimmed name. No dedicated studio flag. |
| StudioImage/{companyId} | PNG fallback with token in query when hasLogo is true but logoUrl is missing. A missing cached company can give 404. |

Use movie or tv for type. Details and Thumb prefer a TMDB ID. The
[details screen][details] and [thumb helper][thumb] show the call sites.
Neither person links, reviews nor details requires the broad availability
flag in Core.

**Recommendation for [JF29](https://github.com/sibartlett/bosh/issues/1155).**
Use [Bosh's configured TMDB provider](../crates/metadata-tmdb/src/) and
its request limits, cache, timeouts and destination checks. Keep provider
auth server-side, separate from JF30. Validate IDs, numbers, language and
media type. Resolve visible library matches before lookup. For outside
titles require discovery permission and enforce [age, unrated and label
rules](../specs/accounts.md#age-limits) before returning details or images.
An unverified ID, studio, person or cache hit confers no access. Scope
cached results or filter again on each read, including after revocation.
Never forward user URLs, raw provider errors, app tokens or arbitrary
redirects. Treat reviews and links as untrusted. Keep sensitive images
private and query strings out of logs.

Advertise each narrow flag only with usable credentials, permission and
a working route. Test missing configuration, rejected keys, unavailable
titles, 429 and network failure with a synthetic provider. Keep
`tmdbAvailable` false until JF31 can also serve the chart rows it exposes.
This postpones thumbs in Core even if the endpoint is ready. Local keys
can still unlock rows early.

### JF31 rows and recommendations

The [row picker][gates], [Home loader][home], [media bar][media] and
[custom list editor][editor] have different checks. Built-in charts
and user lists use [CustomRows/Items][custom] with `source`, `type`,
`params` (JSON string-to-string object, even `{}`), optional `language`
and `refresh=true` for forced refresh. The [plugin][fetch] dispatches
by source. The client expects `success: true` and `items[]` with
`providerIds.Imdb` or `providerIds.Tmdb`, name, Movie or Series type,
and optional productionYear, posterUrl, backdropUrl, officialRating,
overview, genres, runTimeTicks, rating, popularity and userRating.
An empty result can hide a row. The media bar falls back to library
slides when external lists are empty. Core can reuse a cached list for 24 hours.
Use clean accounts when testing changes.

| Gate beyond plugin availability | Source, type and params |
| --- | --- |
| None for IMDb Lists | `imdb` and one of the five `imdb_*` serialized row names. Plugin maps these to fixed MDBList lists, so a visible control can lack its provider. |
| `tmdbAvailable` or local TMDB key for Home | `tmdb_chart` and [13 exact paths][charts] for movie and TV charts and trending, plus trending/all/day. Sorting settings and the media bar's 13 built-ins require the server flag. |
| Same plus `discoverChartsSupported` | `tmdb_discover` with korean_dramas, anime, new_digital_movies, hidden_gems or one of six provider presets. Regional rows include region. |
| `mdblistAvailable` or local MDBList key | `mdblist/list` with username official, listname most-watched-week, most-watched, anticipated or streaming-charts, and mediatype movie or show. |
| Same plus `discoverChartsSupported` | `justwatch` with movie or show and region. The plugin uses MDBList. |
| Custom editor validates by fetching | `tmdb/user_list` or `tmdb/movie_collection` with id, `letterboxd/user_diary` with user, `mdblist/list_url` or `mdblist/user_list` with username, listname and optional mediatype. Local TMDB key warnings can appear with a working server. MDBList checks both. |

Other paths and limits matter for [JF31](https://github.com/sibartlett/bosh/issues/1157).

- [MdbList/WatchingNow and MdbList/Ratings][mdb] send `profile` for the
  **current device**, even with a different sync target. Watching Now uses
  the MDBList gate, counts and `items[]` with tmdb_id, imdb_id and media_type.
  Ratings adds type movie or show and tmdbId, reading `ratings[]` entries
  with source and positive value or score. Settings can trigger a request
  without a working provider. The [plugin][mdb-server] resolves the named
  profile. CustomRows normally looks up global keys. A key saved only on
  desktop needn't enable a server lookup.
- Seasonal requires only plugin availability. `Seasonal/Row` takes optional
  country and allYear. Home checks holiday, reads owned `items` by Id and
  shows suggestions only with Seerr. Calendar rows need `calendarAvailable`.
  Keep Seerr, calendar, SmartSearch and unrelated services independent.
- `recommendationsSupported` already enables `Items/{id}/Similar` with
  limit and optional userId. [More Like This][details] requests 20.
  [Since You Watched][rows] can request 100 from a watched seed, then
  show 15. Local mode falls back to client scoring on empty or failed
  Moonbase results. Server mode asks ordinary Jellyfin Similar with
  `bypass=moonfin`. Hybrid details combine both. Online recommendations
  try Seerr then call TMDB `/3/{movie|tv}/{id}/recommendations` **directly**
  with a local key. This fallback cannot enforce Bosh's profile rules.
  There is no corresponding Core Moonbase online recommendation call.
  Test the existing Similar path on both surfaces before adding routes.

Keep a closed table of allowed source/type/parameter combinations. Never
pass through chart paths. Use the same provider and visibility checks as
JF29, including for forced refresh and cached results. Keep provider IDs
distinct from local item IDs. Fail closed for restricted profiles and
return empty or unavailable rows without breaking Home. Enable
`discoverChartsSupported` only after accounting for **both** provider
families, including local-key gates. Leave `mdblistAvailable` false without
a working approved connection. MDBList, Letterboxd, Seerr and use of
personal keys for provider calls require separate decisions where no
connection is approved. Credential replication alone grants no such use.

## JF30 personal credentials

[JF30](https://github.com/sibartlett/bosh/issues/1156) needs an approved
Bosh control. Core has no signal distinguishing a deliberate secret save
from an automatic upload. Recommend the following boundary.

- Default off per Bosh profile. Only that profile in a fresh, authenticated
  Bosh web session can opt in, separately for TMDB and MDBList. Explain
  that Moonfin may already transmit both, a TLS terminator can read them,
  Bosh can decrypt retained keys and other authorized Moonfin devices can
  read them. Require trusted HTTPS. Never infer consent from discovery,
  clientId, syncEnabled, a key field or a previous upload.
- With consent, accept only the exact top-level profile fields, as single
  bounded strings (up to 2 KiB each, no controls or whitespace). Omission,
  null, blank and the string `null` preserve existing secrets even on
  ordinary replacement. Never accept Seerr keys, session or sign-in
  tokens, PINs, cookies, service URLs or nested credentials. Keep device
  overrides separate, inheriting global only within the same Bosh profile.
- Use [seal](../crates/seal/src/lib.rs) separately from ordinary settings,
  with a dedicated versioned purpose and associated data binding profile,
  provider and target. Recheck consent and authorization atomically at
  write and read. Return only opted-in personal values on that profile's
  authenticated resolved read. Keep them out of raw envelopes, defaults,
  Ping, logs, errors, events and shared caches. Never return Bosh's key.
- Device reset clears just that device's sealed values. Full reset removes
  all and turns consent off. Offer removal with opt-out per provider,
  clearing all its layers and invalidating pending writes. Core can retain
  local keys and upload again while consent is on. A pending old upload
  mustn't restore a deleted secret after opt-out. Bind pending work to
  the consent version. Core sends no version, so a later upload after a
  fresh opt-in can restore an old local key. Explain the need to remove
  local copies.
- Test two profiles on one account, token revocation, reset races, key
  loss and [backup recovery](../specs/ops.md#keys). Fail closed on a missing
  or wrong key, require fresh consent before resuming after recovery and
  explain that older backups may still hold sealed values. JF32 should
  check actual reads on a second device and use disposable markers only.

[core]: https://github.com/Moonfin-Client/Moonfin-Core/tree/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/
[plugin]: https://github.com/Moonfin-Client/Plugin/tree/6d9a6c4e862717b3e841cd34733ad40fd1d3c65a/
[fields]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/services/synced_fields.dart
[prefs]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/preference/user_preferences.dart
[endpoint]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/services/moonbase_endpoint.dart
[panel]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/ui/screens/settings/plugin_settings_screen.dart
[bar]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/preference/media_bar_style.dart
[sections]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/preference/home_section_config.dart
[styles]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/preference/home_rows.dart
[custom]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/services/custom_external_lists_service.dart
[tmdb]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/repositories/tmdb_repository.dart
[next]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/services/upcoming_episode_service.dart#L92-L263
[ratings]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/preference/user_preferences.dart#L1337-L1345
[details]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/viewmodels/item_detail_view_model.dart#L3074-L3260
[thumb]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/util/tmdb_thumb.dart
[home]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/ui/screens/home/home_view_model.dart#L2769-L3140
[media]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/repositories/media_bar_repository.dart#L1680-L1707
[editor]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/ui/screens/settings/panel/external_lists_screen.dart#L1029-L1180
[charts]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/preference/preference_constants.dart#L695-L841
[mdb]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/repositories/mdblist_repository.dart
[rows]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/services/row_data_source.dart#L3224-L3745
[login]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/services/plugin_sync_service.dart#L667-L750
[builder]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/services/plugin_sync_service.dart#L3016-L3111
[push]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/services/plugin_sync_service.dart#L1062-L1112
[pull]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/services/plugin_sync_service.dart#L1466-L1510
[reset]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/services/plugin_sync_service.dart#L1516-L1611
[apply]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/services/plugin_sync_service.dart#L2009-L2309
[codecs]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/services/plugin_sync_service.dart#L2432-L2457
[manual]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/services/plugin_sync_service.dart#L2752-L3015
[gates]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/data/services/plugin_sync_service.dart#L122-L201
[kids]: https://github.com/Moonfin-Client/Plugin/blob/6d9a6c4e862717b3e841cd34733ad40fd1d3c65a/shared/Notifications/KidsAsks.cs#L10-L17
[profile]: https://github.com/Moonfin-Client/Plugin/blob/6d9a6c4e862717b3e841cd34733ad40fd1d3c65a/Jellyfin/backend/Models/MoonfinSettingsProfile.cs
[envelope]: https://github.com/Moonfin-Client/Plugin/blob/6d9a6c4e862717b3e841cd34733ad40fd1d3c65a/Jellyfin/backend/Models/MoonfinUserSettings.cs
[controller]: https://github.com/Moonfin-Client/Plugin/blob/6d9a6c4e862717b3e841cd34733ad40fd1d3c65a/Jellyfin/backend/Api/MoonfinController.cs
[store]: https://github.com/Moonfin-Client/Plugin/blob/6d9a6c4e862717b3e841cd34733ad40fd1d3c65a/Jellyfin/backend/Services/MoonfinSettingsService.cs#L385-L589
[merge]: https://github.com/Moonfin-Client/Plugin/blob/6d9a6c4e862717b3e841cd34733ad40fd1d3c65a/Jellyfin/backend/Services/MoonfinSettingsService.cs#L977-L1044
[resolve]: https://github.com/Moonfin-Client/Plugin/blob/6d9a6c4e862717b3e841cd34733ad40fd1d3c65a/Jellyfin/backend/Services/MoonfinSettingsService.cs#L230-L383
[delete]: https://github.com/Moonfin-Client/Plugin/blob/6d9a6c4e862717b3e841cd34733ad40fd1d3c65a/Jellyfin/backend/Services/MoonfinSettingsService.cs#L1863-L1906
[ping]: https://github.com/Moonfin-Client/Plugin/blob/6d9a6c4e862717b3e841cd34733ad40fd1d3c65a/Jellyfin/backend/Api/MoonfinController.cs#L121-L165
[tmdb-server]: https://github.com/Moonfin-Client/Plugin/blob/6d9a6c4e862717b3e841cd34733ad40fd1d3c65a/Jellyfin/backend/Api/TmdbController.cs
[fetch]: https://github.com/Moonfin-Client/Plugin/blob/6d9a6c4e862717b3e841cd34733ad40fd1d3c65a/Jellyfin/backend/Services/CustomRowFetchService.cs
[mdb-server]: https://github.com/Moonfin-Client/Plugin/blob/6d9a6c4e862717b3e841cd34733ad40fd1d3c65a/Jellyfin/backend/Api/MdbListController.cs
[rating-editor]: https://github.com/Moonfin-Client/Moonfin-Core/blob/d0eb05edd1cef0602fbb4483dc924f878547f00c/lib/ui/screens/settings/ratings_config_screen.dart#L23-L203
