# Jellyfin 12.4 behavior audit

Bosh and Jellyfin both report version 12.4.0. A client can save a movie's play count, date and position
on either server and read them back. It can still get a different first page when it sorts those movies,
a different resume point after playback, or a response it can't decode for theme media.

**Start with the date sort, item query options and theme media response.** These affect valid requests
and can be tested with two movies. Keep profile isolation and file access rules in place. Decide how
playback should affect shared watch history before changing when a play counts.

## Coverage

The December 28, 2026 comparison uses two isolated local servers.
The [endpoint results](jellyfin-endpoints.md) link the **169 explicit operations on 132 path templates**
to their source and give both HTTP statuses for each primary request. The inventory covers the routes
mounted by [Bosh's Jellyfin router](../crates/jellyfin/src/lib.rs#L326), including legacy aliases, 97 GETs
(including the socket upgrade), 48 POSTs, 15 DELETEs and 9 explicit HEADs. It excludes automatic HEAD and
OPTIONS handling, UDP discovery, alternate URL prefixes and Jellyfin endpoints Bosh doesn't register.
A file placeholder counts once per method, even when different filenames select different behavior.

| Paired requests | Same status | Different status |
| --- | ---: | ---: |
| One per operation | 145 | 24 |
| Additional inputs and readbacks | 104 | 37 |
| Total | 249 | 61 |

These are request counts. A 204 can hide a discarded write. A difference can be an extra method, a deliberate
restriction or a Jellyfin 500. Follow-up experiments with playback, sorting, profiles and episodes are separate
from these counts. The audit samples behavior on both servers. It doesn't certify every parameter, response
field, client, role or state transition.

- **B** marks a reproducible compatibility bug or a missing part of a supported request. Some gaps are
  already documented in the [compatibility spec](../specs/jellyfin.md).
- **D** marks a decision about behavior shared with Bosh or the scope of a feature.
- **I** marks an intentional difference or extension. Keep the restriction unless the owner changes it.
- **U** marks a comparison that needs a better fixture or more evidence.
- **Compatible in the tested case** means the stated observation agrees. In particular, empty lists,
  missing items and a successful socket upgrade give no evidence about populated results or later events.

## Bugs and gaps in supported requests

### B1. Sorting by last play can put the wrong movie on the first page

Clear both movies with `DELETE /UserPlayedItems/{id}`. For each, send
`POST /UserItems/{id}/UserData` with only the two fields below. Leave `Played` unset.

| Movie | PlayCount | LastPlayedDate |
| --- | ---: | --- |
| Audit Alpha | 4 | 2025-01-01T00:00:00Z |
| Audit Beta | 2 | 2024-01-01T00:00:00Z |

Request `GET /Items?Recursive=true&IncludeItemTypes=Movie&SortBy=DatePlayed&SortOrder=Ascending`.
Both responses show the saved dates. Bosh lists Alpha first in **both** directions. Jellyfin lists Beta
first ascending and Alpha first descending. With `SortBy=PlayCount` these ordinary counts sort correctly.
A separate test with counts 1,000,002 and 1,000,001 also loses the distinction in Bosh's count sort.

The [catalog sort](../crates/catalog/src/queried.rs#L743) uses watch and progress records. The
[per-item data](../crates/catalog/src/item_data.rs) can retain a date independently. Test that the
sort uses the same values clients read, before applying the page limit.

### B2. Item lists ignore options that change fields, totals and membership

Use `GET /Items?Recursive=true&IncludeItemTypes=Movie` and append one option at a time. The first two
rows also reproduce on `/Users/{user}/Items`. The episode check uses `/Shows/{id}/Episodes`.

| Option | Bosh | Jellyfin |
| --- | --- | --- |
| `EnableUserData=false` | Both movies and both episodes still include UserData | All four omit it |
| `EnableTotalRecordCount=false&Limit=1` | One movie, total 2 | One movie, total 1 |
| `EnableImages=false` | ImageTags still present | ImageTags absent |
| Each filter below, alone | Both movies | No movies |

The movies have no downloaded metadata. The filters are `MinWidth=9999`, `MinHeight=9999`,
`HasOverview=true`, `HasTmdbId=true`, `HasImdbId=true`, `HasOfficialRating=true`, `LocationTypes=Virtual`,
`Person=Unknown` and `IsLocked=true`. The [spec lists ignored filters](../specs/jellyfin.md#browsing).
Start with those that Bosh can evaluate from its catalog. Check omissions separately from empty arrays.

Two useful controls keep the fix narrow. The episode list with `EnableTotalRecordCount=false&Limit=1`
still reports 2 on **both** servers. Without a parent or recursion, neither server pages the root listing.
Also, `GET /Items/Filters` with no query returns years 2025 and 2026 on Bosh and no years on Jellyfin.
Check the default library scope before changing how the years are computed.

### B3. Invalid query values can silently broaden a request

For each of these 17 GETs, `?limit=bad` returns 200 on Bosh and 400 on Jellyfin.

- `/Items/{id}/Similar`, `/Persons`, `/Genres`, `/Studios`, `/Artists`, `/Artists/AlbumArtists`
- `/Items`, `/UserItems/Resume`, `/Items/Latest` and their three `/Users/{user}/Items` forms
- `/LiveTv/Channels`, `/LiveTv/Programs`, `/LiveTv/Recordings`, `/Shows/NextUp`, `/Shows/Upcoming`

On both recursive movie lists, `IsPlayed=maybe` returns both movies on Bosh and 400 on Jellyfin.
`GET /Items/invalid` gives 404 vs 400. Validate recognized parameters where the controller binds them.
For example, adding `limit=bad` to a single movie lookup succeeds on both servers.

### B4. User data accepts values Jellyfin rejects

Send each body separately to `POST /UserItems/{id}/UserData`. Bosh accepts
`{"Played":"true"}` and `{"LastPlayedDate":"20240506123456"}` with 200. Jellyfin returns 400 for both.
[Bosh's parser](../crates/jellyfin/src/favorites.rs#L87) accepts a string boolean and reuses the
played-date parser. Keep validation of the JSON body separate from the `datePlayed` query parameter.

A rating of 11 gets 400 on both. Both accept a negative count, negative position, pre-epoch date,
zero rating and a null date in separate writes. Preserve the cases that work when tightening validation.

### B5. Theme media has the wrong shape and absent items can look empty

For an existing movie without themes, `GET /Items/{id}/ThemeMedia` returns `[]` on Bosh. Jellyfin
returns an object with `ThemeVideosResult`, `ThemeSongsResult` and `SoundtrackSongsResult`. A client
expecting the object can fail to decode even a movie that has no extras.

For a well-formed nonexistent movie ID, the modern `SpecialFeatures`, `LocalTrailers`, `ThemeMedia`,
`Intros` and `Ancestors` routes all return 200 on Bosh and 404 on Jellyfin.
[Several routes share constant responses](../crates/jellyfin/src/items.rs#L85). Check the visible item
before returning an empty result. For an existing movie, the ancestor list ends at the library on Bosh.
Jellyfin adds a `UserRootFolder`.

### B6. Ping and network information differ

- `POST /Sessions/Playing/Ping` without `playSessionId` gets 204 vs 400.
- Both verbs on `/System/Ping` return the words “Jellyfin Server”. Bosh sends plain text. Jellyfin
  sends a JSON string under the test client's default headers. A JSON decoder sees different input.
- On loopback, `GET /System/Endpoint` reports `IsInNetwork=true` on both. Bosh
  [hardcodes IsLocal to false](../crates/jellyfin/src/users.rs#L191). Jellyfin reports true.
  Test trusted proxies separately before changing address handling.

### B7. A client can't ask for generic timer defaults

With no tuner configured, `GET /LiveTv/Timers/Defaults` without `programId` gets 400 on Bosh and a
200 defaults object on Jellyfin. [Bosh requires an airing](../crates/jellyfin/src/recordings.rs#L533).
For a missing single timer, `GET /LiveTv/Timers/{id}` gets 404 vs 200 with JSON null. A missing series
timer gets 404 on both. Test these cases separately from scheduling a real recording.

## Decisions before changing behavior

### D1. What counts as a play and where a movie resumes

Reset a 600-second movie with `DELETE /UserPlayedItems/{id}` before each row. POST to
`/Sessions/Playing` with `ItemId` and `PositionTicks=0`, then to its `/Progress` and `/Stopped` routes
with the same ID and target position in ticks (10,000,000 per second). Omit `PlaySessionId`.
Read `GET /UserItems/{id}/UserData` after each call. All reports return 204.

| Stop position | Bosh after stop | Jellyfin after stop |
| --- | --- | --- |
| 45 s | Unplayed, count 0, no position | Unplayed, count 1, resumes at 45 s |
| 120 s | Unplayed, count 0, resumes at 120 s | Unplayed, count 1, resumes at 120 s |
| 540 s (90%) | Played, count 1, no position | Unplayed, count 1, resumes at 540 s |
| 545 s | Played, count 1, no position | Played, count 1, no position |

Jellyfin [adds a play at start][start] and [checks percentages][resume] with [defaults of 5% and 90%][defaults].
[Bosh's playback rules](../crates/catalog/src/played.rs#L17) skip the first minute and count 90% itself
as watched. The [sessionless report handler](../crates/jellyfin/src/sessionless.rs#L59) uses those rules.
Keep the native history consistent across Bosh clients. If exact Jellyfin counts are required, first decide
whether an abandoned start should count in the web client and how retries should be deduplicated.

### D2. Requests that acknowledge an action without performing it

- `DELETE /Videos/ActiveEncodings` with device and play session IDs returns 204 on both for a missing job.
  Without them Bosh still returns 204 and Jellyfin returns 400. [Bosh waits for the stop report](../crates/jellyfin/src/play.rs#L1444).
  [Jellyfin tries to stop matching jobs][stop]. Verify actual worker lifetime with an active transcode
  before deciding whether cancellation should end a Bosh playback session.
- `POST /Sessions/{id}/Viewing` with only `itemId` returns 204 on Bosh and 400 on Jellyfin.
  [Bosh acknowledges it](../crates/jellyfin/src/sessions.rs#L79). [Jellyfin requires item type, ID and name][viewing]
  and sends a browse command. Adding a remote action requires deciding which sessions may receive it.
  Bosh rejects system commands and adding or removing session users. The user operations on a missing
  session give 400 vs 404. The unknown system command gives 400 on both.

### D3. Bitrate tests return different lengths

`GET /Playback/BitrateTest` returns 102,400 bytes on Bosh and 131,072 on Jellyfin. For `size=100`
the lengths are 100 and 128. [Jellyfin rents a buffer][bitrate] that can be larger than requested.
For `size=0` Bosh sends an empty 200 and Jellyfin returns 400. The source limits are
[10,000,000 bytes on Bosh](../crates/jellyfin/src/play.rs#L68) and 100,000,000 on Jellyfin.
Keep exact positive lengths and the Bosh cap. Consider rejecting zero. The
[default in the spec](../specs/jellyfin.md#playing) describes the input size. The observed response is larger.

## Intentional differences and extensions

### I1. App tokens have narrower access

[One profile per token](../specs/jellyfin.md#profiles-and-users) and [no server administration](../specs/jellyfin.md#signing-in)
explain several differences even when the account owns the server.

- The signed-in administrator reports `IsAdministrator=false` on Bosh and true on Jellyfin. After adding
  a second profile or user, `/Users` shows one vs two. Reading the other user, their movie list, a movie,
  views, resume list, latest items or Next Up gets 404 vs 200. In contrast, the administrator's explicit
  `POST /UserItems/{movie}/UserData?userId={other}` with `{"PlayCount":17}` and legacy readback
  work on both without changing the caller's count. Test each operation's target rules independently.
- With the caller in the legacy path and an unknown `userId` in the query, the item list, single item,
  resume and latest routes give 404 vs 200. An unknown query user also gives 404 vs 200 on Similar,
  Persons, Genres, Studios, both artist lists, Channels, Programs, Recordings and Upcoming. Movie
  recommendations give 404 vs 400. These tests establish response differences only.
- `/Library/VirtualFolders` gives 403 vs 200. Root items and media folders omit Jellyfin's empty Playlists
  folder. `Fields=Path` on the recursive movie list omits the field on Bosh. Jellyfin supplies it.
  A movie reports `CanDelete=false` vs true. Only a missing ID was used for item deletion.
- [Quick Connect](../specs/jellyfin.md#quick-connect) requires approval through Bosh's web client.
  The API's authorize request with an invalid code gives 403 vs 404.

### I2. Ownership of playlists and collections

[Bosh playlists are private](../specs/jellyfin.md#collections-playlists-and-editing). Creating one with `IsPublic=true` gets
400 vs 200. Adding a share with `CanEdit=true` gets 400 vs 500 even with a second user in the fixture.
Reading that user's share gets 404 vs 200 and removing it gets 204 vs 404. These results don't establish
that the second user could actually open the playlist.

`POST /Collections?name=Empty` gets 400 vs 200. [Bosh needs a library](../crates/jellyfin/src/lists.rs#L850)
from a parent or the first work. With an initial movie both servers create a collection, accept a second
movie, list the collection for the first and accept removal of the second.

### I3. Preferences, server capabilities and extra methods

- POST `/DisplayPreferences/audit?userId={self}&client=audit` with `Id=audit`, `SortBy=DateCreated`,
  `SortOrder=Descending` and `CustomPrefs={"audit":"value"}`. Both return 204. GET the same URL.
  [Bosh returns defaults](../specs/jellyfin.md#settings-apps-save) (`SortName`, `Ascending`, empty preferences).
  Jellyfin returns the saved values. User configuration is separate. After posting the caller's configuration
  with next-episode autoplay disabled through both routes, both servers read it back disabled.
- Bosh lists no plugins, packages or SyncPlay groups. Jellyfin lists six plugins and a nonempty package
  catalog in this installation. Both have no groups. Bosh exposes only `EnableFallbackFont` in the
  encoding configuration. The culture lists have 114 vs 494 entries on the test host.
- Bosh also accepts GET to initiate Quick Connect and HEAD on downloads and the two subtitle paths.
  Jellyfin returns 405 for those verbs. Keep working client aliases.
- Both artist endpoints [always list no artists](../crates/jellyfin/src/browse.rs#L1082) on Bosh.
  The movie-only fixture also returns empty results on Jellyfin.

## U1. What still needs verification

- **Series and episodes.** A direct series UserData write with `Played=true` and count 7 leaves the
  episodes alone on both. The series still reads unplayed with count 7. Marking episode 1 makes episode 2
  next on both. A dated series mark then leaves episode 1's direct count at 2 vs 1. After repeated series
  and season marks and a series clear, Jellyfin's item list shows episode 1 unplayed while its direct
  UserData read still shows played. Bosh's two reads agree. Repeat after restart and compare both reads
  before drawing a conclusion about persistence.
- **Media.** PlaybackInfo returns the same 600-second duration and two tracks. Bosh reports `mp4` vs
  `mov,mp4,m4a,3gp,3g2,mj2`. Static MP4 GET and HEAD and download GET honor `Range: bytes=0-15`
  with 206 and matching Content-Range. A missing HLS segment gets 404 vs 400 and a missing subtitle
  track gets 404 vs 500. A 320-wide trickplay playlist gets 200 vs 404. Retest with a running transcode,
  generated tiles, real subtitle tracks and populated artwork. The missing-image checks cover no resizing.
- **Live TV.** Without a tuner, `IsEnabled` is false vs true. An unknown stream token, empty timer
  creates and updates with missing IDs can produce 500 on Jellyfin. Use a controlled guide and tuner for
  scheduling, cancellation and stream lifetime. Keep Bosh's explicit errors for invalid requests.
- **Sessions and accounts.** Test two connected players, actual command delivery, socket messages,
  completed pairing, a non-administrator and a restricted library. The password tests set the existing
  password again. They establish neither policy equivalence nor token revocation.

## Repeating the comparison

Run the [local server comparison](jellyfin-comparison.md) to replay the 310 requests and check the results
twice against fresh data. The steps below describe the original run.

Use disposable data directories and synthetic accounts. This exercise writes history, edits lists,
changes account settings and logs out. Keep credentials and raw server logs out of the repository.

1. Build [Bosh at 6c93f20](https://github.com/sibartlett/bosh/tree/6c93f2020b3b25c3595bbb1b6cdbf8a22f2e9e16)
   with the [source prerequisites](../README.md#run-from-source). From its root run
   `cargo build -p bosh -p transcoder` and ensure the server finds `bosh-transcoder`, FFmpeg and ffprobe.
   With the .NET 10 SDK, run `dotnet build Jellyfin.Server -c Release` from
   [Jellyfin v12.4 at 83d0d0e](https://github.com/jellyfin/jellyfin/tree/83d0d0e7f76e23e2e085c8ff67d28b772d35967d).
   The audit build adds `-p:RunAnalyzers=false -p:NuGetAudit=false -p:TreatWarningsAsErrors=false`
   and runs without the web client. Run the servers on separate loopback ports.
2. Set up one administrator on each server, no tuner, and one Movies library with the same generated
   MP4s, no subtitles, external metadata or artwork. From an empty media directory, for example, run

   ```sh
   ffmpeg -f lavfi -i color=black:s=160x120:r=1 -f lavfi -i anullsrc -t 600 -c:v libx264 -c:a aac 'Audit Alpha (2025).mp4'
   ffmpeg -f lavfi -i color=blue:s=192x128:r=2 -f lavfi -i anullsrc -t 610 -c:v libx264 -c:a aac 'Audit Beta (2026).mp4'
   ```

3. Sign in via `/Users/AuthenticateByName`. Send the MediaBrowser authorization header with the local
   token and a consistent client, device and device ID. Send JSON for request bodies. Use each server's
   own user, movie, collection, playlist and entry IDs. Use 32 hex f characters for a missing ID.
   Check `/System/Info/Public` for 12.4.0 and PlaybackInfo for 6,000,000,000 ticks on Alpha before
   comparing percentages. For the socket row, request a WebSocket upgrade with the device ID and
   the disposable token. Keep the resulting URL out of logs and reports.
4. Start with the read-only rows of the [inventory](jellyfin-endpoints.md) on the clean library.
   Pair favorite and rating writes with their deletes. On both user data routes, POST the JSON below
   and GET it back. Both preserve the date and return 25% played. POST the current and then legacy
   played routes with `datePlayed=2025-02-03T10:11:12Z` before either DELETE. The counts go from 3
   to 4 to 5 and back to 0. Run the extra writes and query variants below before playback. The primary
   playback reports send 120 seconds even on start. Test remote commands against a missing session.
   Create lists before their edits and read them back afterwards. Reauthenticate after password tests
   and log out last.

   ```json
   {"Played":true,"PlayCount":3,"PlaybackPositionTicks":1500000000,"LastPlayedDate":"2024-05-01T00:00:00.1234567Z","Rating":6.5}
   ```

5. For the follow-ups, add a second Bosh profile and a second Jellyfin user, and one series with a
   single season and two episodes. Reset the relevant history before each experiment. Compare fields
   and subsequent reads as well as HTTP status. Ignore generated IDs, timestamps of creation and names
   specific to the local installation.

### The 141 additional requests counted above

- **96** apply `limit=0`, `limit=bad`, an unknown `userId` and `limit=1&startIndex=1` separately to
  the 17 GETs in B3 plus the two single-item GETs, UserViews, Movies/Recommendations, LiveTv/Timers,
  LiveTv/SeriesTimers and Sessions.
- **28** use both recursive movie lists with each of `EnableUserData=false`,
  `EnableTotalRecordCount=false&Limit=1`, `Fields=Path`, `IsPlayed=maybe`, `SortBy=Nonexistent`,
  `Years=2025`, `MinCommunityRating=9`, `StartIndex=-1`, `HasSubtitles=true`, `IsFavorite=true`,
  `VideoTypes=Dvd`, `SearchTerm=Alpha`, `NameStartsWith=B` and `IsHD=true`.
- **11** are ten modern UserData writes and a played reset. In order, send played true with position
  1,234,567 ticks, played false, rating 0, date `1969-12-31T23:59:59.9999999Z`, the two invalid bodies
  from B4, count −1, position −1, date null and favorite true with rating 11.
- **6** are the two explicit bitrate sizes and four readbacks after playback, display preferences,
  user configuration and playlist edits.

[start]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Emby.Server.Implementations/Session/SessionManager.cs#L843
[resume]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Emby.Server.Implementations/Library/UserDataManager.cs#L455
[defaults]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/MediaBrowser.Model/Configuration/ServerConfiguration.cs#L133
[stop]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/HlsSegmentController.cs#L103
[viewing]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SessionController.cs#L80
[bitrate]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/MediaInfoController.cs#L329
