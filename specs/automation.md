# Automation

Status: **draft**. Live TV makes [wants](#wants) for recordings in `crates/live`
([recordings](live.md#as-built-recordings)). The server and web client also support
[requests through Radarr and Sonarr](#as-built-requests). Profiles with permission can
request works in the library and [titles that aren't here](#titles-that-arent-here).
The client shows request rows and progress. Administrators configure connections and
import targets. Webhooks prompt the server to check progress with the service.

The server and web client support [following shows](#following): a show's page says
when the profile follows it, and More on the show or its card has Follow and
Stop following. [Approvals](#phase-8-approvals) and
[the calendar](#the-calendar) are planned.

Version 1 includes recording rules, following shows, the episode and
recording calendar, and native requests and approvals. Phase 7's
requests through Radarr and Sonarr are built, with no approval; phase 8
adds approval for other members. Requests is also where titles that
aren't here are found, in rows to request
([catalog.md](catalog.md#requests-rows)); they replaced Discover (RQ6)
in RQ9, whose rows of what's here went to Home. The movie release
calendar and a one-time import from Seerr follow separately. See the
[automation requirements](overview.md#automation-auto).

Built-in acquisition and moving in from Radarr and Sonarr remain
[under consideration](../PLAN.md#under-consideration).

Contents: [Terms](#terms) · [Wants](#wants) · [Following](#following) ·
[The calendar](#the-calendar) · [Automation off](#automation-off) ·
[The API](#the-api) · [Phase 7: Requests through Radarr and Sonarr](#phase-7-requests-through-radarr-and-sonarr) ·
[Phase 8: Approvals](#phase-8-approvals) ·
[Under consideration](#under-consideration) ·
[Errors](#errors) · [Limits](#limits) · [Security](#security) ·
[Open questions](#open-questions)

## Terms

| Term | Meaning |
|---|---|
| Want | A record that a work should have a copy here: the work, why, for which library, by whom, and its state |
| Met | A want whose work has gained a copy that satisfies it |
| Following | A profile's interest in a show, which decides its calendar and its new-episode notifications |
| Calendar entry | An episode airing, a recording scheduled, or (later) a movie's release, on a day |

## Wants

The catalog stores wants on works
([catalog.md](catalog.md#availability-and-wants)); this part makes and
changes them.

| Field | Meaning |
|---|---|
| `work` | A movie or an episode (a show or season is wanted through its episodes) |
| `reason` | `recording` (a Live TV rule) in version 1; `request` (a person's request) and `fulfiller` (a Radarr or Sonarr monitored title) from phase 7; `list` if lists are taken on |
| `rule` | The recording rule, or the Radarr or Sonarr connection (for `request` and `fulfiller`), or later the list, that made it |
| `library` | Where its copy goes |
| `by` | The profile that made the rule, or the profiles that asked |
| `state` | `wanted`, `recording`, `met`, `missed`; from phase 7 also `searching`, `downloading`, `importing`, as Radarr or Sonarr reports them, and `failed`, with why, when one refuses or loses it; `upgrade_wanted` if built-in downloads are taken on |
| `since`, `until` | When it was made; when it stops being wanted (a recording rule's airing ends) |

- **Recording rules make wants** ([live.md](live.md#recordings)): a rule
  for a series wants each episode the guide shows it will air (new ones
  only, if the rule says so); a rule for one program or a movie wants
  that work. Each want follows its airing: `wanted` until it starts,
  `recording` while it records, then `met` with the recording's copy, or
  `missed` with the reason (a conflict, a feed that failed).
- **Several wants, one work**: a work can be wanted by two rules, or (from
  phase 7) by a rule and someone's request. The first copy that arrives, by any
  means (a recording, a file added by hand, a copy on a paired server),
  meets every want of that work.
- **A copy already here**: a series rule doesn't want episodes the
  library already has, unless the rule says to record them anyway (a
  better quality, a version with an audience's own subtitles).
- **Wants and works**: a wanted work is kept while wanted, even with no
  copies ([catalog.md](catalog.md#when-works-go)); a met or missed want is
  kept 30 days for the calendar's and the work's history, then goes, and
  a failed one until removed or requested again, and at most 30 days: for
  a request's, as [As built](#as-built-requests) says.
- **Shown on the work**: its page says what wants it and when ("Records
  Tuesday at 21:00 on BBC One"), and listings can filter by state.

## Following

A profile follows a show, so the calendar and notifications speak of the
shows it cares about, not the whole library:

- **Automatically** when the profile watched an episode in the last 60
  days, or has the show in My List.
- **By hand** from More on the show or its card, or through the API. Follow lasts until Stop following, even
  when the show leaves My List. Stop following overrides all automatic
  reasons until the profile follows again. Undo puts back what was there
  before, so a show followed from My List alone still ends with the list.
- **Recording rules** follow their show for the profile that made them
  while a recording under the rule that isn't canceled identifies an
  episode in the catalog.
  A guide title alone can't identify a show.
- Removing a show from My List ends a follow that came only from the list.
- Kept with the profile's other data ([catalog.md](catalog.md#peoples-data)).
  [notifications.md](notifications.md#for-everyone)'s `new_episodes` goes
  by the shows a profile follows.

## The calendar

AUTO-6. What's coming, by day, in the profile's time zone:

| Entry | Version 1 | From |
|---|---|---|
| Episodes airing | Yes (phase 1e) | The providers' air dates and times, in the network's time zone, refreshed daily for shows airing now ([scanning.md](scanning.md#refreshing)) |
| Recordings scheduled | Yes (phase 3) | Recording rules' wants, with their channel, time and any conflict ([live.md](live.md#recordings)) |
| Movie releases | Later | Wanted movies' theatrical, digital and disc dates for the server's country, from TMDB |

- **Whose**: a profile sees the shows it follows and its own recordings;
  administrators can switch to everything in the library, and every
  recording.
- **State on each entry**: available (the episode is already here),
  coming, recording scheduled, recording conflict, missed, or not in the
  library yet.
- **Limits** apply: an episode of a show the profile can't see isn't on
  its calendar.
- **Views**: by week (the default) and by month in the web client
  ([web.md](web.md#requests-and-the-calendar)), with a list for phones.
- **A calendar feed**: each profile can turn on an iCalendar address
  (keyed, like media addresses: [api.md](api.md#media-addresses)) to add
  its calendar to a phone's or computer's calendar app; turning it off or
  making a new one ends the old address. Entries carry titles and times
  only.
- **Jellyfin's apps**: `/Shows/Upcoming` answers the profile's coming
  episodes ([jellyfin.md](jellyfin.md#what-maps-to-what)).

## Automation off

AUTO-7. Nothing in the server depends on automation:

- With no recording rules (and, from phase 7, no requests and no Radarr
  or Sonarr connections), there are no wants, and the library is
  exactly what's in its folders and sources.
- The calendar still shows the episodes of shows the library has, and
  following still works: they come from metadata, not from wants.
- From phase 7, automation's settings and screens appear only once a
  Radarr or Sonarr connection is added. Until a library takes requests
  through one (its import target), nothing offers to request a title that
  isn't here, Requests has no rows of them
  ([catalog.md](catalog.md#requests-rows)), and no one's search looks
  beyond the libraries.

## The API

The server handles wants, requests, search, import targets and webhooks.
The calendar and its feed are planned. Show cards, show details and
work details for shows include `following`, the signed-in profile's
current choice including automatic follows. The follow route answers
with the profile's own choice and the one before it (`was_following`),
which Undo sends back. A new choice sends that profile a `work_changed`
event with `following` among its fields.

| Method | Path | What |
|---|---|---|
| `GET` | `/api/v1/wanted` | Wants: the profile's own, everyone's for administrators (`all=true`), or every want of a work the profile sees (`work`, a movie, show or season; of recordings' wants, a member's own alone); filtered by `state`, `reason` and `library`; at most `limit` (1 to 1,000, 200 unless asked), with `more` when there were more |
| `GET` | `/api/v1/calendar?from=&to=` | Calendar entries in a range (at most 92 days), the profile's or, for administrators, `all=true` |
| `PUT` | `/api/v1/works/{id}/follow` | Follow a show or stop (`{ "following" }`: true or false, or null to leave it to the [automatic reasons](#following) again) |
| `POST`, `DELETE` | `/api/v1/calendar/feed` | Make (or make again) or end the profile's iCalendar address |
| `GET` | `/api/v1/calendar/feed/{key}.ics` | The feed, by its key, without a token |
| `POST` | `/api/v1/requests` | From phase 7: request a work (`{ "work", "seasons"?, "episodes"?, "library"? }`) or a title that isn't here (`{ "tmdb", "kind", "seasons"?, "episodes"?, "library"? }`). For a show, `seasons` lists the seasons asked for; without it, `episodes` is `all` (the whole show, the default) or `coming` (only episodes still to air) |
| `GET` | `/api/v1/search/everywhere?q=` | From phase 7: [titles that aren't here](#titles-that-arent-here) TMDB finds for `q`, in its order, for a profile shown them; TMDB is asked only now |
| `GET` | `/api/v1/not-here/{kind}/{tmdb}` | A title that isn't here, for its page (`kind` is `movie` or `show`): its title, date and year, overview, poster, a show's seasons, and whether it's in My List |
| `GET` | `/api/v1/not-here/{kind}/{tmdb}/poster` | Its poster, through the server (`width` as for any picture) |
| `PUT` | `/api/v1/not-here/{kind}/{tmdb}/my-list` | Put it in the profile's My List, or take it out (`{ "listed" }`); one no list has named yet is fetched from TMDB and kept first, as its page would be |
| `GET` | `/api/v1/requests` | The profile's requests, or, for administrators, everyone's (`all=true`), newest first, a page at a time (`limit`, 1 to 200, 50 unless asked; `after`, the page before's `next`: [api.md](api.md#listings)); only those of titles the profile sees now, by its current [Access](catalog.md#access) (the request's library, and its work by the profile's ages and labels). In the profile's own list, every count and state (`wanted`, `here`, `state`, `progress`, `seasons_waiting`, `watched`, `ready_at`) is of the episodes it sees now, by the same rules, so it matches the show's page; a request with none of them is still listed, as `requested` with `wanted` 0. `all=true` counts every episode, in `watched_by` too. From RQ9 (built in RQ10), each has `watched`, whether the profile has watched all it asked for (the film, or every episode of the seasons asked for; never for a whole show or its coming episodes), and, for administrators with `all=true`, `watched_by`, the profiles that asked and have; and `state` (also RQ10) narrows the list to one state, so the Needs attention section reads others' failures with `all=true&state=failed`. From RQ11, an available request has `ready_at`, when its last want was met: All requests' "Since 4 days ago", and Ready to watch's order. `seasons_waiting` says whether it still waits for an episode that's out (one without a date isn't) of the `seasons` it names or, for a whole show, of any season but specials: false once only episodes still to air are missing. `gone` lists what can be asked for again: each a `season` (`null` for a movie) and whether others of it are still `waiting` ([Asking again](#as-built-requests)). One that has all come, with nothing it asked for here any more in a library the profile sees, has the state `gone`; `here` counts only what's on record now. An `available` request has `plays`, whether a file of it can be reached now ([What has gone](#as-built-requests)). The web client groups them and picks Your requests' row itself ([web.md](web.md#requests-and-the-calendar)) |
| `DELETE` | `/api/v1/requests/{id}` | Remove a request (whoever made it, or an administrator) |
| `GET` | `/api/v1/requests/rows` | [Rows of titles to request](api.md#screens-the-server-composes) |
| `GET` | `/api/v1/requests/rows/{kind}` | The full list for one row |
| `GET` | `/api/v1/requests/options` | Whether the profile may request (`may`) and is shown titles that aren't here (`not_here`: `on`; `no_tmdb` when it would be but TMDB isn't connected; `off`), and the libraries it sees that take requests: each with its name and kind (for an administrator, whether or not it may); and whether it has requests it sees now (`requests`; from RQ10, only those it hasn't watched, or for an administrator anyone's), whose page stays while it does, though it may make no more |
| `GET`, `PUT`, `DELETE` | `/api/v1/libraries/{id}/import-target` | For administrators: where a movies or shows library's requests go (`{ "connection", "root_folder"? }`): a Radarr connection for movies or Sonarr for shows, with the `Fulfiller` role, and a root folder it lists (without one, the connection's own). Cleared or changed, the library's new requests follow it; those made stay with the connection they were sent to |
| `POST` | `/api/v1/automation/hooks/{connection}/{key}` | A Radarr or Sonarr webhook, by the connection's own key, without a token |
| `GET`, `POST` | `/api/v1/connections/{id}/webhook` | For administrators: a Radarr or Sonarr connection's webhook address (`path`), its key made if it has none, and the whole address (`address`) by the server's own address on the way to the connection's (its address on the network Radarr or Sonarr is on, on the port it listens on), for a service on its own computer, its local network or a shared one (Tailscale's) only, or none where it can't be reached there by one (listening only on its own computer behind a reverse proxy, a service on another network, or in a container's bridge network, where its own address changes when the container is made again, [told by the address and its link](ops.md#places-for-addresses), so not on macvlan or the host's network); `POST` makes the key again, and the old address stops working |
| `POST` | `/api/v1/connections/fulfiller/test` | For administrators: opens a Radarr or Sonarr with these settings (`integration`, `settings`) and answers what it found (`facts`) and what it has to choose from (`choices`: its root folders and quality profiles). Nothing is kept: no connection, key or health. One that doesn't open answers `422` with why, as adding it does; one whose choices can't be read, `503` |
| `GET` | `/api/v1/connections/{id}/fulfiller` | For administrators: the root folders and quality profiles the connection's service has, to choose its `root_folder` and `quality_profile` from |

- A person's page (`not_here`), More like this (`not_here`), My List
  (`not_here`) and Home's My List row (`not_here`) give titles that aren't here as cards marked by `kind`
  and `tmdb`, after what's here, only for a profile shown them; the
  `/not-here/…` routes answer 404 to any other, as if there were none,
  and Search everywhere 403.
- Wants change by the rules that make them (a recording rule in
  `/live/…`, from phase 7 a person's request), never directly.
- A request answers with its `state`, as [Following a request](#phase-7-requests-through-radarr-and-sonarr)
  names it, and `failure` (`download_failed`, `import_blocked`,
  `ignored`, `removed` when the title was taken out of Radarr or
  Sonarr, or `not_searched` when it never took the search), `progress`
  (0 to 1) and `done_at` while downloading, and how many of its works are `wanted` and how many are `here`; with the
  names of who asked (`names`, as [Who else asked](#security) allows),
  the work's poster and TMDB id, and `note`: `not_found`, for
  administrators, when the file is there but the library's scans haven't
  found it ([As built](#as-built-requests)). A want carries
  the same `state` as the catalog's, with `failure`, `progress` and
  `done_at`.
- Events: `want_changed` for the profile's wants, of the episodes it sees
  (and everyone's for administrators). The planned calendar adds `calendar_changed` when the
  profile’s coming week changes ([api.md](api.md#events)).

## Phase 7: Requests through Radarr and Sonarr

The first build of requests, for a household whose requests need no
approval (decided by the owner, #642 and its follow-up):

- **One Request button** (AUTO-1, AUTO-5): on a work, from search, and in
  the places below, for a profile whose Wanting limit lets it request
  ([accounts.md](accounts.md#limits)). There's no separate Want: a
  request goes straight to Radarr or Sonarr as a want with
  `reason: request`, removed by whoever made it or an administrator.
  Approval for other members comes in [phase 8](#phase-8-approvals); a
  profile that needs none, and every administrator, keeps going straight
  through then.
- **A movie, or a show's seasons**: a show by season, all of it, or its
  coming episodes.
- **Requested where a title is met**, not from one page. These are the
  places, and the other specs link here rather than list them: Search
  everywhere ([web.md](web.md#search)); a show's missing seasons (Request
  on a missing episode requests its season); a box set's films that
  aren't here; a person's other work; More like this; Requests' rows and
  each row's See all ([catalog.md](catalog.md#requests-rows)); and a title that isn't here in My
  List (shown, like the others, only while the profile sees titles that
  aren't here: one narrowed later keeps the entry, hidden). Only once a
  library takes requests (its import target a Radarr or Sonarr connection;
  [Automation off](#automation-off)), and only for a profile that may
  request. A missing season is of a show the profile already sees, whose
  own limits cover it, so any such profile may request one; the other
  places are only for a profile that sees titles that aren't here
  ([below](#titles-that-arent-here)).
- **Where it goes**: to a library with an import target for automation
  ([catalog.md](catalog.md#libraries)) that the profile sees: for a
  missing season, one holding the show; otherwise one of the title's
  kind. With more than one, the person picks; with none, Request isn't
  offered. The want places its work in that library, so the person who
  asked can open it ([catalog.md](catalog.md#libraries)).
- **Radarr and Sonarr** (AUTO-9): connections with the `Fulfiller` role
  ([integrations.md](integrations.md#roles)) that take wants and report
  progress until the file arrives, read from their APIs; what they import
  is added as it arrives, through `scan`. Their webhooks (grab, import,
  delete) only prompt the server to read their APIs at once: a webhook's
  body is never believed, so a forged one costs no more than a read
  ([Security](#security)). Titles they monitor that no request covers
  show as `fulfiller` wants, so the calendar and the work's page know
  what's coming either way; a title a request had monitored isn't
  mirrored as one.
- **Following a request**: on the work's page and on Requests, the
  profile's own requests with their state (requested, which covers a
  title not yet out or not yet found; searching; downloading; importing;
  available; gone, once what came has been deleted; failed, with why),
  kept current by the event stream.
  Administrators see everyone's there, and may remove any. The `requests`
  notification tells the profile when its request is ready to watch
  ([notifications.md](notifications.md#phases)).
- **One want, several who asked**: a second profile requesting what's
  already requested into the same library joins that want (its `by` is
  everyone who asked), and follows it as its own request. Into another
  library, it makes a want of its own, as two wants of one work may be
  ([Wants](#wants)).
- **Removing a request** takes its profile off the want; the want goes
  with the last of them. In Radarr or Sonarr, only what no other want
  covers is unmonitored (the movie, or the seasons or episodes this
  request alone asked for), never what was monitored before any request;
  a title a request added, with no file yet, is taken out once its last
  want goes. Files are never deleted from Bosh.
- **Who may request**: the Wanting limit, which a new profile doesn't
  take from its main profile and only an administrator turns on
  ([accounts.md](accounts.md#limits)). An administrator's main profile
  always may.
- **Failed** wants stay until removed or requested again, and at most 30
  days ([Limits](#limits); a running show's request keeps them while it
  stays, [As built](#as-built-requests)). Requesting a failed want again, by anyone
  who may, sends it to Radarr or Sonarr again as the same want.
- **Discover** was part of this build (built in RQ6) and was replaced
  in RQ9 (built in RQ10): its rows of titles that aren't here are Requests'
  rows ([catalog.md](catalog.md#requests-rows)), its rows of what's here
  Home's Because you watched and Coming soon
  ([catalog.md](catalog.md#because-you-watched-and-coming-soon)).
- **Tested** against fakes that answer as Radarr's and Sonarr's APIs do,
  and, for the phase's exit test, against real Radarr and Sonarr in
  Docker on a test machine, with a local fake Torznab indexer and a
  download client that serve a small test file: nothing real is fetched.

Movie release dates are a separate calendar follow-up.

### As built (requests)

What building phase 7's requests settled, beyond the above:

- **A request** is one per profile, work and library: asking again for
  more (another season, the whole show) widens it, and asking for what
  it covers answers `already_here` unless one of its wants failed, when
  it's sent again, or something it covers has gone since (Asking again,
  below). Its wants are the movie, or the show's episodes here
  that it asks for and that have no copy; episodes listed later (new
  ones from metadata) that it asks for, dated on or after the day it was
  made or not dated yet, are wanted within the hour; for its coming
  episodes, dated after the day it first asked for them (a request for
  some seasons widened to its coming episodes counts them from the
  widening, not from when it was made), by the server's time zone. A
  show still running can be requested for its coming episodes with none
  listed yet.
- **By the episodes a profile sees**: a request, its events and its
  notifications go by the episodes the profile sees now (its library, and
  each episode by the profile's ages and labels). A request shared by
  several can be ready for each at another time. What can be asked for
  goes by them too: whether a season has episodes, and whether all of it
  is here. The request still covers each season whole, as Radarr or Sonarr
  gets it, and administrators follow every episode of it.
- **Placing it**: the work joins the request's library with no copies,
  so the person who asked can open it, and stays while a request asks
  for it there; removed, it goes as [When works go](catalog.md#when-works-go)
  says.
- **Sending it**: a title Radarr or Sonarr doesn't have is added,
  monitored and looked for, into the library's import target's root
  folder; one it has is monitored for what's asked and looked for. What
  the service monitored before any request is kept, so removing gives it
  back as it was. Episodes Sonarr doesn't list yet (a show it has just
  added) are monitored at a later read, once it does.
  - **Already here**: what has a copy by the time it's sent, such as a
    file that arrives at that moment, is met at once.
  - **A file only the service still has**: when Radarr or Sonarr says it
    has a file of something asked for that isn't here, the file was
    deleted outside it. It's asked to rescan the title first, and looks
    for a copy once it has: nobody waits for that, and the want is
    `searching` meanwhile. The rescan is followed at 2-second looks. If it
    fails, or isn't done in 10 minutes, the title is looked for anyway. A
    search the service can't take then is tried again for up to an hour
    more; after that, or if it's refused, what it was for has failed
    (`not_searched`), so it can be asked for again. That stays so though
    the service goes on saying it has the file, until its history says one
    came. Episodes still to air stay wanted, as they come by themselves.
    What merged works' requests send isn't rescanned first.
- **Reading back**: each Radarr or Sonarr connection with the `Fulfiller`
  role is read when its webhook prompts it and by the timings in
  [Security](#security): its titles, queue, running searches, and its
  history since the last read, a page of 250 at a time, newest first
  (the first read looks back a day). A want moves to `searching`,
  `downloading` (with its progress and expected end), `importing` once
  the file is there, and `met` when the scan that follows adds the copy;
  `failed` when the download failed, the import is blocked or the
  release was ignored, or the title was taken out there. A library whose
  wants reach `importing` is scanned.
- **Finding the import**: the scan finds the file by the library's own
  folders, never by the path Radarr or Sonarr reports, so a service that
  sees the folders by another path (one in Docker) needs nothing set.
  One whose file the scans still haven't found 30 minutes after it's
  there (the service's root folder isn't one of the library's folders)
  is noted `not_found`, which the web client words for administrators,
  and the library is scanned once more.
- **`fulfiller` wants** are made at most hourly, for monitored titles
  without a file that are works here and that no request touched, into a
  library holding the work (else the first library sending to that
  connection); a request of the same work takes the want's place.
- **Removing** with the service down answers `connection_down` and
  changes nothing. If the connection was deleted, the request is removed
  in Bosh only. A request is undone through the connection it was sent
  to, as asking again widens it there. If that connection is gone, all it
  asks for is monitored in the library's new one, which looks for what's
  asked now and for its open wants. A request that fails part-way (the service
  refuses a season after adding the show) undoes what it did: it takes
  out a title it added, or gives one back as it was, unless another
  request is for the title; then it unmonitors only what it alone asked
  for. Requests of one work, and requests through one connection, are
  made and removed one at a time, so each counts the others before it
  changes Radarr or Sonarr. A request keeps the Radarr or Sonarr title it
  was sent to, so two works of one title (one known by TMDB's id, the
  other by TheTVDB's, before the catalog merges them) count as each
  other's: removing one spares what the other asks for.
- **Kept**: a failed want stays while its request does, so it isn't
  asked for again unbidden.
  - A movie's or some seasons' request goes 30 days after the last of its
    wants is done, and after it was made. If one failed, it's also undone
    in Radarr or Sonarr as if its profile removed it, or later if the
    service is down then.
  - The request for a whole show, or its coming episodes, stays for what's
    to come. Once the show has ended (or was canceled) and there's nothing
    more it wants, it goes the same way. An episode still to come, one
    without a date included, keeps it waiting. If the show goes on before
    the request goes, it's followed as any running show's; after, it can
    be asked for again. With nothing failed, nothing is undone in Sonarr,
    so it may still get new seasons by itself.
  - Some seasons' request, and an ended show's, keeps its met wants while
    it stays, so it reads the same: ready, not waiting for each one to air.
    A running show's lets go of them after 30 days, and has them again once
    the show ends.
  - A movie's request keeps its met want too, so it reads Ready to watch
    till it goes. Live TV lets old wants go as well, at an hour of its own.
  - What arrived and was deleted isn't wanted again by itself, though its
    want was let go; its profile can ask for it again.
  - None of this sends a notification.
- **Gone with its profile or library**: a request that goes with one
  (an account deleted takes its profiles) takes its wants that no one else
  asked for, and is undone in Radarr or Sonarr as removing it would be, by the same rules: a title it
  added with no file yet is taken out, and only what no other request
  asks for is unmonitored, never what was monitored before any request.
  That happens at its connection's next read, which the deletion
  prompts; one whose service is down then is undone at a later read. One
  whose answer can't be read is tried again 5 minutes later, then twice
  as long after each try (a day at most), the others going on; after its
  tenth try (about two days) it's let go, with a warning, as is one the
  service refuses outright. Each is found by the title
  it was sent to, in one list of the service's titles (one alone with no
  title kept, by its work's ids); several of one title count those still
  to be undone as asking, those waiting to be tried again too (so one
  let go after its last try leaves the title as it was).
- **A work merged** into another takes its requests with it, placed in
  their libraries, those with nothing wanted yet too. A profile's request
  meeting its own of the other work becomes one with it, asking for what
  either did, with one want for each title or episode. One that arrived for
  either counts as here since it first came; if its copy has gone and it's
  still wanted, only the want counts. Requests merged before this come
  right as the server starts:
  - Sent through one connection, there's nothing more to do.
  - Sent through two, the one already there stays, and the other is
    undone through its own connection, as a request that went with its
    profile would be. If only one of the connections still exists, the
    request sent through that one stays, and nothing is undone.
  - Its open wants follow to the connection that stays, wanted anew. One
    shared with someone whose request stays on the other connection is
    left to it, for both. A failed want gives way to the other request's
    want of the same, if that hasn't failed.
  - Two titles of one Radarr or Sonarr (one work was matched wrongly)
    count as two connections.
  - What the connection that stays wasn't asked for is sent at its next
    read: it monitors and looks for the extra seasons (specials too), and
    each episode that was coming when it was asked for and is out now, by
    its number. It's sent to the show found there by its ids, which is the
    request's title from then on; a show taken out isn't put back.
  - With the service down, it's tried at a later read. A refusal, an
    answer that can't be read, or a failure to change one title doesn't
    hold up the others, and is handled as for a request that went with its
    profile. Once it's let go, the wants the merge brought fail, so they
    can be asked for again. Removing the request cancels anything still to
    send.
- **A work removed** any other way takes its requests with it, undone as
  those that go with their profile are.
- **A shared want** is got through a connection one of its requests was
  sent to. Once the last of those there goes, it's got through another's,
  wanted anew.
- **Asking again** for a whole show, or its coming episodes, brings back
  everything the request asks for that failed: coming episodes out by
  then, and seasons asked for besides, too.
  - **What has gone**: a movie, or an episode of a season the request asks
    for, that isn't here and that the request has no open want of, can be
    asked for again: the movie, its season or the whole show. It's wanted
    anew on the same request, sent as a new ask is, and joins the open want
    of anyone else who asked. Once it has come and gone a second time, it
    waits to be asked for again. Each request lists these in `gone`: the
    movie, or each season with such episodes that the viewer sees, out by
    now or without a date, and whether others of that season are still on
    their way. An episode the request will want by itself, listed since it
    was made and never here for it, isn't among them, unless its Radarr or
    Sonarr is no longer set up, as then nothing wants it. The web client
    asks into the library the request went to, while that takes requests.
    Someone else who asked keeps their request as it was.
  - **Only gone for now**: a copy in a folder that can't be reached, or
    whose missing file is still kept on record
    ([scanning.md](scanning.md#finding-changes), a day), isn't asked for
    again on a request that covers it. The rest of its season is then
    looked for by number, as a season's search would look for it too.
    A show that has been taken out of Sonarr is added and looked for whole.
  - An episode asked for again is monitored by number, as Sonarr can be set
    to stop monitoring one whose file is deleted.
- **Specials** aren't part of a whole show. They can be asked for beside
  it, before or after, and the request then asks for both.
- **Events**: removing a request tells its profile each of its wants is
  `removed`, and the others who asked of the want as it is now. One that
  goes by itself tells its profile once, by its title.
- **At scale**: the requests list is paged and reads its works in one
  query. Each read fetches the service's whole title list in one call
  (cheaper than one call per title for the thousands a library holds),
  its history 250 a page (Radarr's and Sonarr's own page size), and a
  show's episodes only for shows with a want still open, as Sonarr lists
  episodes by show alone.

### Titles that aren't here

What the places above show of titles the server has no copy of, and to
whom:

- **Only to a profile whose access is the whole server** (every library,
  and no age or label limit of its own or its main profile's), as a box
  set's missing films are ([catalog.md](catalog.md#who-sees-a-box-set)). A
  limited profile can't be shown them safely: the server can't tell
  whether a label limit would let through a title it doesn't have, and
  leaving out the titles it holds but hides would let the profile compare
  with TMDB and see what's kept from it. A limited profile's search,
  pages and Home show only what it may see here, and its Requests has
  no rows. Limited profiles
  don't request titles that aren't here, in phase 7 or 8, and wait for a
  household that needs it (decided by the owner, #642): one whose only
  limit is an age limit could be checked against TMDB's certification
  for the server's country, but a label limit would still keep every
  title that isn't here from it.
- **A title the server has**, whether or not the profile sees it, is
  never shown or asked for as one that isn't here: TMDB's results are
  matched to works by their TMDB id first.
- **What's fetched, and when**: a box set's parts and a show's episodes
  are already kept with titles and years, and a box set's missing films
  keep their empty frames, with no pictures fetched
  ([DESIGN.md](../DESIGN.md#box-sets)). A work's recommendations are kept as TMDB
  ids, from the call each refresh already makes, which also gives their
  title, year, poster and kind: those are kept with the ids, at no
  further call. A person's other credits come in one call with the
  person's details when their page is first opened by a profile shown
  titles that aren't here (talk shows and the news left out, at most 300
  titles). Search everywhere asks TMDB once per query sent; Requests'
  lists once a day for the server.
- **Kept a week**: each reference (kind, TMDB id, title, first date and
  year, overview, poster, and a show's seasons) is fetched again only
  when it's shown after that: a title's page fetches its details when
  it isn't kept, is over a week old, or is a show whose seasons aren't
  known; a person's credits when their page is opened over a week after
  they were fetched; a work's lists, with their references, when More
  like this is shown over a week after they were asked for, or a day
  after with a reference missing (a title TMDB no longer has, or an
  answer that can't be read, writes empty lists, asked again in a week).
  References are in the server's language: Search everywhere, a title's
  page and More like this asked again write theirs; a work's lists from
  its library's refresh and a person's credits only add references not
  kept, so a title's text and poster don't change language with
  whichever list named it last; one first kept so is fetched again in
  the server's language when it's due. An answer to More like this that
  can't be read keeps the lists, asked again in a week. A poster
  replaced by a new one goes from the blob store once it's fetched. My List shows what it holds as kept,
  without asking TMDB. A reference over a week old goes, and its poster
  with it unless something else keeps the picture, when the next poster
  is fetched, unless a My List holds it; one no one was shown (no poster
  fetched, no person's credit, and no work's recommendations naming it)
  goes as works' lists are next kept, so a
  server with no one shown them doesn't pile them up.
- **Posters** come through the server, as every picture does, never from
  the browser to TMDB: fetched the first time one is asked for, and kept
  in the blob store with the reference.
- **More like this** gives the recommendations that aren't here after
  the works here, in TMDB's order, up to the same limit. The ranking
  itself, Jellyfin's Similar and the counts keep to works here.
- **My List** holds a title that isn't here (at most 500 per profile),
  apart from its works. As soon as a work gains its TMDB id, by a request,
  a scan or a match, every My List holding the title holds the work
  instead, keeping when it was added.
- **A request** for a title that isn't here (`{ "tmdb", "kind" }`) is
  refused (`forbidden`) to a profile not shown them before anything is
  matched against works; one that's here answers `already_here` with its
  work, unless none of it has a copy on record and it's here by its request alone: then
  that work is asked for, as above. A work left in no library and with no
  request counts as absent again, including in search and on the title's page. Asking again uses
  that same work, matched in the language and country of the library it
  goes to, and keeps its My List entries. Otherwise it makes the
  work from the reference, in the library it
  goes to (or takes on a work there of its title and year without an
  id), matches it to the TMDB id at once, so a show's seasons and
  episodes are there to ask for, and its pictures follow, and requests it
  as any work. A request that then fails takes the work it made away,
  unless something else keeps it by then, and puts the title back in the
  My Lists it moved from; a work kept stays in them.
- **Kept as TMDB references** until asked for, not as works
  ([catalog.md](catalog.md#availability-and-wants)).
- **Not in the Jellyfin-compatible API**
  ([jellyfin.md](jellyfin.md#not-offered)): requesting is the web client's.

## Phase 8: Approvals

For households whose other members request:

- **When it arrives**: profiles that may request keep going straight
  through, with no approval rule, until an administrator sets one; the
  Requests page says so to administrators.
- **Approval** (AUTO-5): a request from a profile whose rules need
  approval waits for an administrator, or for a rule, before it becomes
  a want; administrators approve or decline it on Requests, and see the
  ones waiting under Needs attention in the bell ([web.md](web.md#shape)). The
  Wanting limit holds the approval rules for each profile
  ([accounts.md](accounts.md#limits)).
- **A waiting request** places its work in the library it would go to, so
  the person who asked can open it; a declined or withdrawn request's
  work goes as [catalog.md](catalog.md#when-works-go) says.
- **Notifications**: the `requests` kind already tells a profile when its
  request is ready to watch. This phase adds approved and declined
  ([notifications.md](notifications.md#phases)).
- **Importing from Seerr** (AUTO-8, later): import existing requests once,
  preserving their states and matching requesters to Bosh profiles.
  The importer needs a way to handle unmatched accounts. Bosh handles
  new requests itself, without ongoing synchronization with Seerr.

## Under consideration

Not committed ([PLAN.md](../PLAN.md#under-consideration)); recorded here
so the design leaves room:

- **Built-in downloads**: quality profiles and custom formats, Torznab and
  Newznab indexers, qBittorrent, Transmission, SABnzbd and NZBGet, release
  choice, import by hard link, copy or move into an import target
  ([sources.md](sources.md#writing-files)), renaming by template, and
  upgrades. No indexers bundled and no defaults that point anywhere.
- **Moving in from Radarr and Sonarr** (AUTO-8's other half): their
  monitored titles and quality settings.
- **Lists**: wants from outside lists (IMDb, Trakt), if Kometa through
  the Plex-compatible API doesn't already cover them
  ([plex.md](plex.md#kometa)).

## Errors

| Code | Status | When |
|---|---|---|
| `not_found` | 404 | A work, want or feed the profile can't see; a `tmdb` request for a title not kept, or one TMDB no longer has |
| `invalid` | 422 | A title put in a My List holding 500 that aren't here; a range over 92 days; `follow` on what isn't a show; a request with `seasons` and `episodes` together, either on a movie or a season, no seasons, seasons over 1,000, or a season with no episode the profile sees, an `episodes` other than `all` or `coming`, or a `tmdb` that isn't an id, comes without a `kind` of `movie` or `show`, or comes with a `work`; a request with more than one library it could go to and none picked (`library`); a work not matched well enough to find in Radarr or Sonarr, or one they couldn't find or refused (`work`); an import target on a library that isn't movies or shows, a connection that isn't Radarr for movies or Sonarr for shows with the `Fulfiller` role, or a root folder it doesn't list; a `limit` outside 1 to 1,000 |
| `forbidden` | 403 | Search everywhere from a profile that isn't shown titles that aren't here; `all=true` from someone not an administrator; a request from a profile whose Wanting limit is off; a `tmdb` request from a profile that doesn't see titles that aren't here, checked before any match against works, so the answer says nothing of what the server holds |
| `no_library` | 422 | A request with no library to go to: none of its kind, with an import target, that the profile sees |
| `already_here` | 409 | Nothing to get: the movie, or every episode the request would cover (its seasons, the whole show, or those still to air, none for an ended show), of those the profile sees, already has a copy here; or this profile already asked for it, and nothing it sees of it has failed or gone since. A `tmdb` request matching a work here names it in `details.work`, to request by it |
| `bad_request` | 400 | Search everywhere's `q` empty or over 200 characters; the requests list's `limit` outside 1 to 200 or an `after` that isn't one of its places (`paging.badLimit`, `paging.badAfter`) |
| `conflict` | 409 | A `/not-here/…` title the server has, that the profile sees: `details.work` is its work |
| `unavailable` | 503 | Search everywhere, a title that isn't kept, or a `tmdb` request, while there's no TMDB connection or TMDB can't be reached |
| `connection_down` | 503 | Radarr or Sonarr can't be reached, or answers that it's busy or failing, which the message tells apart: the request isn't made, and the answer names the connection |

## Limits

- Titles that aren't here: kept a week; at most 500 in a profile's My
  List, and 300 of a person's; a search query at most 200 characters.
- Calendar ranges: 92 days; at most 5,000 entries per answer.
- Calendar feed: the next 30 days and the last 7, refreshed hourly; one
  address per profile.
- Wants kept after they're met or missed: 30 days; failed ones until removed or requested again, and at most 30 days (a request's, met or failed: [As built](#as-built-requests)).
- Wants per answer: at most 1,000.
- Requests per page: at most 200, 50 unless asked.

## Security

- Wants, requests, following and the calendar follow the profile's
  access and limits, in the catalog's queries: a request listed is
  checked against the profile's Access as it is now, not as it was when
  the request was made.
- A calendar feed's address opens only that profile's calendar, carries
  titles and times only (no addresses, no other profiles), and ends when
  the profile signs out everywhere or makes a new one.
- **Webhooks** are reached by the connection's own key in the address,
  made by the server (128 bits), compared in constant time, and made
  again when the connection is; an unknown connection or key answers 404.
  The key is made when an administrator first asks for the address, made
  again only when one asks for a new one (changing the connection's
  settings keeps it, so Radarr's and Sonarr's own settings needn't change
  with them), and goes with the connection: one added again has a new
  one. The address takes no token and no cookie opens it, so the web
  client's own header isn't asked of it, and its body is never read.
  A webhook's body is never believed: it only prompts a read of that
  connection's API, at most once a second, with prompts in between
  gathered into one read after it. A request prompts a read the same
  way, and a connection is read as soon as it opens. The server also
  reads each connection every 5 minutes while one of its wants is
  searching, downloading or importing, or was requested within the hour
  (the read a request or a grab prompts can come before the service's
  queue lists the download), and hourly otherwise.
- **Who else asked**: a want's `by` and the request listings show a
  member only its own request; administrators see everyone who asked.
- Nobody sees another profile's recordings or follows, except
  administrators, who see recordings (they use the server's connections)
  but not follows.

## Open questions

None.
