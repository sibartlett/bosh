# Jellyfin 12.4 behavior audit

On December 28, 2026 we repeated the [original audit][original] after
[#1104](https://github.com/sibartlett/bosh/pull/1104) through
[#1117](https://github.com/sibartlett/bosh/pull/1117). For the **same 310 cases**, different HTTP
statuses fell from **61 to 35**. Date sorting, field selection, validation, theme pages, pings and
generic timer defaults now agree on the original points at issue. A client can still get different
watch history, list membership, permissions or defaults after a successful request.

## Coverage

Both [Bosh fb613f690][bosh] and [Jellyfin 83d0d0e][jellyfin] report 12.4.0. The
[endpoint table](jellyfin-endpoints.md) covers all **169 explicit operations on 132 paths**,
unchanged from the [original table][table]. That's 97 GETs including a socket upgrade, 48 POSTs,
15 DELETEs and 9 explicit HEADs. Each file template counts once per method. Automatic HEAD and
OPTIONS, UDP discovery, other prefixes and upstream routes Bosh doesn't mount are outside this count.

| Cases per clean run | Cases | Different status | Same status, other difference | Same measurements |
| --- | ---: | ---: | ---: | ---: |
| One per operation | 169 | 20 | 33 | 116 |
| [Original variants](#the-141-additional-requests-counted-above) | 141 | 15 | 43 | 83 |
| Original 310 together | 310 | 35 | 76 | 199 |
| Other checks in the first automated run | 163 | 17 | 74 | 72 |
| Added from JF2 through JF10, including the four follow-up batches | 866 | 53 | 368 | 445 |
| New here, 49 catalog and sign-in cases and 4 playback reports | 53 | 5 | 36 | 12 |
| **All cases** | **1,392** | **110** | **554** | **728** |

The [first automated comparison][first] preserved the 310 inputs and added 163 controls. It found
24 different statuses on primary requests, 37 on variants and 25 on controls. Four primary differences closed (b82, b104, b105,
b127), as did 22 variants (17 bad limits, two invalid played filters, two malformed history writes
and size zero). The remaining 15 variant statuses all involve an unknown user. Eight of the first
163 controls also converged (five missing resources, an invalid item ID, missing cancellation
parameters and a one-library empty collection). All 1,339 cases present before this follow-up remain,
with 105 status differences and 518 other differences at equal status.

Each result column counts **paired cases**. The 310 row is a subtotal. A case can include a readback,
a process check or frames from multiple players. Setup and readiness checks don't count.
[The comparator](../tools/jellyfin/compare.py) counts a case once if any selected field, type,
order or presence differs. Even `25.0` and `25` differ here. The original totals covered statuses
only. Field selection has grown since the first automated run. The
[expectations](../tools/jellyfin/expected/) record each projection separately, including known
differences. Two clean runs must match both sides. An empty list tests no populated result, and
HTTP 204 alone says nothing about a saved change or a delivered command.

## Bugs and gaps in supported requests

The B numbers identify the original defects. The [compatibility spec](../specs/jellyfin.md)
describes the current rules. [Decisions 345–349 and implementation notes 350–363][decisions]
explain which differences to keep. The case numbers below are stable across the two inventories.

### B1. Last play and count sorting

Fixed in [#1106](https://github.com/sibartlett/bosh/pull/1106) (352). Clear both movies, then
write count 4 and January 1, 2025 on Alpha, count 2 and January 1, 2024 on Beta, without `Played`.
[Sorting](../tools/jellyfin/expected/sorting.jsonl) now puts Beta first ascending and Alpha first
descending by either key on both servers, including a limit of one and the next legacy page.
Counts 1,000,002 and 1,000,001 stay distinct even with the dates in the opposite order.
Ties put Alpha first in both directions.

### B2. Item fields, totals and filters

Also in #1106. On both recursive movie routes the [bare requests](../tools/jellyfin/expected/browse.jsonl)
omit user data and images when asked. With totals off and limit one, both report one. The episode
page still reports two for one returned episode. The root ignores paging. All nine empty-result
filters now exclude both bare movies. Legacy Filters gives no years without a parent and 2025
and 2026 for Movies. The [populated results](jellyfin-comparison.md#populated-items-and-pictures)
separate imported facts from filtering on stored facts.

Two paging differences remain. Both servers return the same movies for `StartIndex=-1`, but Bosh
[reports 0](../crates/jellyfin/src/items/asked.rs#L406) and Jellyfin echoes −1 (`b26.v-StartIndex=-1`, `b27.v-StartIndex=-1`). The empty
[artist pages](../crates/jellyfin/src/browse.rs#L1117) report 0 versus 1 for `startIndex=1` (`b6.v-page`, `b7.v-page`). These are
observations, outside the approved exceptions. No missed titles appeared in these cases.

### B3. Request binding

[#1110](https://github.com/sibartlett/bosh/pull/1110) (355). The 17 GETs are Similar, Persons,
Genres, Studios, both artist lists, both forms each of Items, Resume and Latest, Live TV Channels,
Programs and Recordings, Next Up and Upcoming. All now reject `limit=bad` with 400. Single movie
lookups still ignore that parameter. Both movie lists reject `IsPlayed=maybe` and both servers
give 400 for `/Items/invalid`. See the [variants](../tools/jellyfin/expected/query_variants.jsonl)
and the blank, combined-error and hidden-item controls in [browse](../tools/jellyfin/expected/browse.jsonl)
and [access](../tools/jellyfin/expected/access.jsonl). The probes compare validation field names
and the presence of messages, leaving message text and trace identifiers out.

### B4. History writes

[#1110](https://github.com/sibartlett/bosh/pull/1110) (355). On both [UserData routes](../tools/jellyfin/expected/history.jsonl),
a string boolean or compact JSON date now gets 400 without saving other changes. The compact
`datePlayed` query still works. Rating 11 fails. Zero rating, negative count or position, a
pre-epoch date and a null date bind. The original import reads back count 3, 25% and the exact
seven-digit fraction on both servers. Ratings and percentages can differ in numeric representation.

### B5. Theme media and missing items

[#1110](https://github.com/sibartlett/bosh/pull/1110) and [#1113](https://github.com/sibartlett/bosh/pull/1113)
(355, 359). Both now return three empty pages in `b39`, with Alpha as owner for videos and themes
and an all-zero soundtrack owner. Missing and hidden SpecialFeatures, LocalTrailers, ThemeMedia,
Intros and Ancestors return 404, including the available legacy forms. A visible movie's ancestors
still stop at its library on Bosh. See [navigation](jellyfin-comparison.md#libraries-and-lists).
Actual theme files remain outside the fixture.

### B6. Ping and network information

[#1114](https://github.com/sibartlett/bosh/pull/1114) and [#1117](https://github.com/sibartlett/bosh/pull/1117)
(360, 363). Playback ping requires a nonblank query ID on both servers. A stale ID can get 204,
so check the paused session and the history reads too. Both system pings return a quoted JSON
string and both endpoint flags are true on loopback. [Proxy cases](jellyfin-comparison.md#server-responses)
preserve Bosh's stricter trust rules.

### B7. Timer defaults and missing timers

[#1112](https://github.com/sibartlett/bosh/pull/1112) (358). With recording rights, an omitted or blank
program ID now gives generic defaults. Both servers return JSON null with 200 for a missing single
timer and 404 for a missing series timer. [Live TV and recordings](jellyfin-comparison.md#live-tv-and-recordings)
covers known airings, access checks, repeats, canceled timers and recording playback.

## Decisions before changing behavior

### D1. What counts as a play and where a movie resumes

**Keep shared history** (345, 357, [#1111](https://github.com/sibartlett/bosh/pull/1111)).
On a 600-second movie, Jellyfin counts at start and resumes from 30 through 540 seconds.
Bosh resumes from 60 seconds until just before 540 and counts at 540. Explicit imports keep their
own count, date and ticks. [History checks](jellyfin-comparison.md#watch-history) include rapid
reports, retries, folder marks, restart, Resume membership and the Next Up rewatch default.

### D2. Requests that acknowledge an action without performing it

- **Cancellation now stops the matching worker** (346, 353, 356,
  [#1107](https://github.com/sibartlett/bosh/pull/1107) and [#1109](https://github.com/sibartlett/bosh/pull/1109)).
  Both require device and session IDs. A 204 may also be an idempotent retry or refer to another
  player's job. [Playback checks](jellyfin-comparison.md#playing-a-movie) distinguish worker and file
  cleanup, history, continued playback and the ability to request the playlist again.
- **Viewing now sends DisplayContent** (348, 360, 362,
  [#1114](https://github.com/sibartlett/bosh/pull/1114) and [#1116](https://github.com/sibartlett/bosh/pull/1116)).
  An item ID alone gets 400. Both send complete requests to the selected capable player. Bosh
  supplies its own item details and checks access again. System commands and extra users stay
  disabled. [Socket evidence](jellyfin-comparison.md#sessions-and-remote-control) identifies recipients
  and distinguishes reconnect from simultaneous sockets.

### D3. Bitrate tests return different lengths

**Keep exact bytes up to the cap** (363, #1117). Zero now fails with 400. Both accept 100 and
send 100 versus 128 bytes. Bosh defaults to 102,400 and caps at 10,000,000. Jellyfin sends
131,072 by default and rounds the tested sizes near the cap up to 16,777,216.
[Boundary cases](jellyfin-comparison.md#server-responses) check the header and the bytes.

## Intentional differences and extensions

The [exception checklist](https://github.com/sibartlett/bosh/issues/1092) and
[regression index](jellyfin-comparison.md#differences-to-preserve-or-revisit) cover the following limits.

### I1. App tokens have narrower access

Keep one profile per token. An administrator's app still lacks general administration, full file
paths and movie deletion rights. A visible Beta survives DELETE on Bosh (403) and disappears on
Jellyfin (204). Targeted history writes have a separate administrator exception and check the target's
libraries. For a [known second user](../tools/jellyfin/expected/access.jsonl), the administrator's
app gets 404 versus 200 for the user, views, root items, single movie, Resume, Latest and Next Up.
Among the original unknown-user variants, Bosh returns 404 where Jellyfin returns 200
on the four legacy item routes, Similar, Persons, Genres, Studios, both artist lists, Channels,
Programs, Recordings and Upcoming, and 400 on Recommendations. The comparison tests the responses,
without assuming which user upstream selected. [Pairing and roles](jellyfin-comparison.md#sign-in-and-library-limits)
exercise browser-only approval, a second profile, a separate account, partial library access,
logout and revocation.

### I2. Ownership of playlists and collections

Keep playlists private and collection writes limited to managers. A share request still fails
on both servers. Jellyfin's response to a share lookup doesn't prove access. Bosh keeps the
manual collection order and distinct playlist entries. **An empty collection now succeeds**
when exactly one library qualifies (349, 359, 361, [#1115](https://github.com/sibartlett/bosh/pull/1115)).
[Creation and edit cases](jellyfin-comparison.md#libraries-and-lists) cover explicit, ambiguous,
missing and malformed destinations and verify the resulting library. The initial rename anomaly
remains unexplained. Both runs returned Renamed and Alpha on the first read and
again after the Jellyfin scan, without retry.

### I3. Preferences, server capabilities and extra methods

**Display preferences now persist** (347, 351, 354,
[#1105](https://github.com/sibartlett/bosh/pull/1105) and [#1108](https://github.com/sibartlett/bosh/pull/1108)).
Bosh replaces a bounded set and leaves its own Home alone. Both user configuration routes keep the
five supported fields. The [settings checks](jellyfin-comparison.md#differences-to-preserve-or-revisit) distinguish
defaults, ignored fields and denials. Keep the GET pairing alias, download and subtitle HEADs, empty
artist lists and [limited server capabilities](jellyfin-comparison.md#server-responses). Neither an
empty group list nor a synthetic package catalog establishes support for those features.

### Picture bounds and private caching

**JF15 ([#1122](https://github.com/sibartlett/bosh/issues/1122)).** Bosh rounded
a requested width up to a card size, exceeding the height limit too. The
[released clients](jellyfin-clients.md#inputs-for-jf15-and-jf17) now get the
same 187×280 and 500×750 dimensions as Jellyfin. Neither client had failed to
load the larger file. Keep [Bosh's bounds](../specs/jellyfin.md#pictures) on both
profile routes and fit the whole picture when apps give both dimensions. Keep
private caching and check access before responding to conditional requests.
[The picture checks](jellyfin-comparison.md#picture-bounds-and-caching) cover
both item routes, both profile routes and replacement. Apple TV performance and
what a device retains after access ends still need CLI-19 and CLI-31 through CLI-33.

## U1. What still needs verification

The comparison now exercises [episodes and restart](jellyfin-comparison.md#watch-history),
[media delivery](jellyfin-comparison.md#playing-a-movie), [artwork](jellyfin-comparison.md#populated-items-and-pictures),
[the local tuner](jellyfin-comparison.md#live-tv-and-recordings), [sign-in](jellyfin-comparison.md#sign-in-and-library-limits)
and [connected players](jellyfin-comparison.md#sessions-and-remote-control). No new owner decision
is required to record these results. The following limits remain separate from the pass count.

- **Observed differences needing follow-up.** The paging values in B2, NFO cast, tags and episode
  rating, untagged audio and the intermittent playlist rename are separate from the approved changes.
  Reproduce the rename with the first response and the later scan result before attributing a cause.
- **Missing fixtures.** No matched person photo, actual theme extras, provider box sets, smart lists,
  music library, installed marker provider, populated SyncPlay group or external package service.
  A local source and simulated network addresses don't exercise real routing or discovery.
  No comparison of password policies, two-step sign-in or all expiry paths.
- **[Jellyfin apps and events](https://github.com/sibartlett/bosh/issues/486).** Moonfin and Swiftfin
  still need pairing and disabling, device menus, queue and cross-app controls, messages, reconnect,
  sign-out and a second account. A delivered command doesn't prove the player acted on it. Failed
  watch-state and library reads during event catch-up remain open. Home Assistant's second-server
  behavior also needs the owner.
- **[Live TV](https://github.com/sibartlett/bosh/issues/487).** Physical tuners, provider accounts and
  limits, connection conflicts, sustained viewing, sound and offline playback remain unverified.
- **[Hand checks](../specs/hand-checks.md)** remain separate. CLI-1, CLI-2 and CLI-11 cover resume,
  finishing and shows. CLI-8 and CLI-9 cover tuning and recording. CLI-10 and CLI-12 cover subtitles,
  guide playback and discovery. CLI-13 covers Activity stopping a player. CLI-16, CLI-17, CLI-18 and
  CLI-28 cover previews, markers, lists and casting. No device result is claimed here.

## Repeating the comparison

From the repository root, with the [comparison prerequisites](jellyfin-comparison.md), run

```sh
python3 -m unittest discover -s tools/jellyfin
python3 tools/jellyfin/compare.py --routes
python3 -u tools/jellyfin/compare.py
```

Expect 169 operations and the counts above on each clean run, followed by
`PASS both clean runs matched every expectation`. Use `--show catalog` for the new library and
account projections. The suite creates disposable accounts, generated media and separate databases.
The [original run][original] used [6c93f20](https://github.com/sibartlett/bosh/tree/6c93f2020b3b25c3595bbb1b6cdbf8a22f2e9e16)
and the same Jellyfin pin. Its manual steps and [per-operation observations][table] remain available.

### The 141 additional requests counted above

Search the linked results for `.v-`. The two difference columns use the same disjoint counts
as the coverage table.

| Inputs | Cases | Status | Other fields | What differed |
| --- | ---: | ---: | ---: | --- |
| [Query combinations](../tools/jellyfin/expected/query_variants.jsonl) | 96 | 15 | 17 | Unknown users (I1), artist offsets, root folders, permissions, paths and folder user data |
| [Movie lists](../tools/jellyfin/expected/browse.jsonl) | 28 | 0 | 14 | Permissions, paths and the negative offset. Movie membership and order agree. |
| [History](../tools/jellyfin/expected/history.jsonl) | 11 | 0 | 8 | Numeric type of the rating. The two invalid writes and out-of-range rating all fail. |
| [Bitrate](../tools/jellyfin/expected/media.jsonl) | 2 | 0 | 1 | Length for size 100 |
| [Playback](../tools/jellyfin/expected/playback.jsonl) | 1 | 0 | 1 | Both resume at 120 seconds. Counts are 0 and 1. |
| [Settings](../tools/jellyfin/expected/settings.jsonl) | 2 | 0 | 2 | Preference ID and built-ins, administrator and deletion rights and default audio. Both save the sort, custom key and autoplay. |
| [Playlist](../tools/jellyfin/expected/lists.jsonl) | 1 | 0 | 0 | Both keep just Beta, private with no shares. |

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

[original]: https://github.com/sibartlett/bosh/blob/974558dd9be385e4fcc65a1bf757e1d6917cfe9a/docs/jellyfin-audit.md
[table]: https://github.com/sibartlett/bosh/blob/974558dd9be385e4fcc65a1bf757e1d6917cfe9a/docs/jellyfin-endpoints.md
[bosh]: https://github.com/sibartlett/bosh/tree/fb613f690dc175a76e0e08a6ac9efcc349ceb565
[jellyfin]: https://github.com/jellyfin/jellyfin/tree/83d0d0e7f76e23e2e085c8ff67d28b772d35967d
[first]: https://github.com/sibartlett/bosh/tree/f806fb33a1cbb8d7ea92ad447cc9cad1227fb96a/tools/jellyfin
[decisions]: https://github.com/sibartlett/bosh/issues/492#issuecomment-8114858811
