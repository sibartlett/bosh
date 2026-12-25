# Moving in

Status: **draft**. Expect changes. Built, in `crates/moving-in` and the
web client: moving in from Plex, every step of it (people and their
limits and pictures, libraries, matches, watch state, progress, ratings
and watch history, the library's care, smart collections and playlists,
recording rules, earlier dates added), the report, and moving in again.
Meets LIB-9 in the [overview](overview.md#library-lib), and sketches LIB-10.
Starts from Pley's Plex import (its `import` module and
`docs/MOVING_FROM_PLEX.md`), which is brought over and adapted to this
server's catalog, accounts and sources.

How a household moves in from Plex without starting again: its libraries,
its people, what everyone watched, and the care it put into its library.
The server reads a running Plex Media Server through Plex's own API, never
its database, and never changes anything on Plex, so Plex keeps working
until the household is ready to turn it off. Moving in from Jellyfin isn't
planned, only sketched ([below](#from-jellyfin)); nothing moves in from Pley.

Contents: [What comes over](#what-comes-over) ·
[What stays behind](#what-stays-behind) · [The steps](#the-steps) ·
[Finding Plex's folders](#finding-plexs-folders) ·
[Finding Plex's titles](#finding-plexs-titles) ·
[Matches](#matches) ·
[People and limits](#people-and-limits) ·
[Watch state and history](#watch-state-and-history) ·
[Recording rules](#recording-rules) ·
[The library's care](#the-librarys-care) ·
[Smart collections and playlists](#smart-collections-and-playlists) ·
[Progress and the report](#progress-and-the-report) ·
[Moving in again](#moving-in-again) · [The API](#the-api) ·
[From Jellyfin](#from-jellyfin) · [Errors](#errors) · [Limits](#limits) ·
[Security](#security) · [Open questions](#open-questions)

## What comes over

| From Plex | Becomes | Chosen on "What to bring" |
|---|---|---|
| Movie, show and music libraries | Libraries: one that already has the files, or a new one made from Plex's folders | Per library |
| The signed-in Plex account | The administrator moving in, with Plex's name where none is set | Always |
| Plex Home users | Profiles of the administrator's account, with their pictures, PINs (typed, checked by Plex) and limits; or joined to a profile already here with the same name; or, for a Home member with a Plex account of their own, an account of their own | Per person |
| Watched state, resume points, ratings | People's data on works ([catalog.md](catalog.md#peoples-data)) | Watch history |
| Each play, with its device | History | Watch history |
| Collections, with their order, sort titles and summaries | Collections, on the rows Plex promoted them to | Collections and playlists |
| Smart collections | Smart collections, their filters translated ([Smart collections and playlists](#smart-collections-and-playlists)) | Collections and playlists |
| Each person's video playlists, smart ones included | Their playlists | Collections and playlists |
| Matches Plex made differently | The work matched to Plex's choice, as one made by hand ([Matches](#matches)) | Matches and edits |
| Fields edited in Plex (which Plex locks) | Metadata overrides: titles, sort titles, original titles, summaries, taglines, release dates, content ratings, genres | Matches and edits |
| Posters, backgrounds and logos chosen or uploaded in Plex (locked), of movies, shows and seasons | The work's artwork, as an override | Matches and edits |
| Labels | Labels on works, for profiles' label rules | Always, with the libraries |
| Dates added | A movie's or episode's date added, when Plex's is earlier; its season's and show's follow | Always |
| Intro and credits markers | The copy's markers, where it has none of its own, for Skip intro and the credits ([playback.md](playback.md#progress-and-markers)) | Always |
| DVR recording rules | Live TV recording rules ([Recording rules](#recording-rules)) | Recording rules |

## What stays behind

- **Photo libraries**: this server has no photos.
- **Artwork Plex fetched itself**: the server fetches its own, in the
  household's language; only artwork someone chose in Plex comes over.
- **Plex's tuners and guides**: they are set up again in Live TV, which
  then takes Plex's recording rules ([Recording rules](#recording-rules)).
- **Libraries whose files this server can't reach**: their folders must be
  readable here, or on a source this server has
  ([Finding Plex's folders](#finding-plexs-folders)).
- **Friends** the Plex server shares with, outside its Home: nothing of
  theirs comes over, not their access nor their plays. The administrator
  invites them afterward ([accounts.md](accounts.md#invitations)), and
  they start fresh. Plex accounts don't sign in to this server.

## The steps

On a new server, after the administrator's account and the server's name,
language and country, the first-run setup asks how to start: **Bring over
my Plex server**, or start fresh. Bringing it over signs in with Plex and
chooses the server inside setup (steps 1 and 2, in Libraries' place); the
server looks through Plex while setup's last step runs, and setup's end
offers **Choose what comes over**, which opens steps 3 to 6 in Settings →
Moving in, an area of its own in Settings' Media group, where it is
afterward too ([DESIGN.md](../DESIGN.md#moving-in)).

Nothing is written until step 6: the steps between are a dry run of what
was found.

1. **Sign in with Plex.** Each tab signs in and chooses a server
   independently. Plex's sign-in page opens in a window (Plex's
   PIN flow); the administrator allows the server there. A Plex token can
   be pasted instead, for a server signed in to another way.
2. **Choose the server.** Only a server the account owns: only its owner
   can read everyone's history and the Home's restrictions. A server not
   reachable at the addresses plex.tv gives is chosen by its address.
3. **Libraries.** Each Plex library shows what it holds and where it goes,
   following its files ([Finding Plex's folders](#finding-plexs-folders)):
   *Already here* (its files are in one of this server's libraries),
   *Check this* (some are, or they are split across libraries; it goes
   into the one with most), or *New* (a library made from Plex's folders,
   with Plex's name). Any library can be left out. Finding a folder
   returns focus to its library card.
4. **People.** Each Home user, with the profile and limits they'll get.
   People left out or given separate accounts show no profile limits, nor
   does anyone joining a profile already here or one an earlier move made,
   which keeps its own: the card says so.
   When labels replace the age limit, omit the age. Any
   can be left out. A profile of the administrator's account already
   named as the Home user is offered to join (it keeps its own limits and
   gains Plex's history); a Home member with a Plex account of their own
   can instead become an account of their own, made by the move with a
   link to choose a password, as an administrator makes one
   ([accounts.md](accounts.md#moving-in)). Where the administrator's own Plex profile has a PIN, their
   profile here may be given one too, so the Home users can't switch to
   it. Check the PIN format on leaving the field. It's optional
   ([accounts.md](accounts.md#switching-profile)). A protected Home user's
   Plex PIN can be typed for their profile to keep it.
5. **What to bring.** Watch history, collections and playlists, matches
   and edits, recording rules: each on at first.
6. **Check, then move in.** What comes over and what stays behind, from
   what was found. **Needs your attention** lists each missing folder and
   required PIN with a link to its picker or field. Validation errors stay
   there. Success focuses the next issue or **Move in now**. The button
   stays disabled until each chosen library has its folders. Missing PINs
   alone leave it available with a count of unresolved issues. Unsupported items and
   deliberate exclusions stay informational. The review explains what
   happens first: a backup of this server, made
   before anything is written, so the move can be undone. Moving in shows
   its progress in Settings → Moving in, and Home shows it to
   administrators ([below](#progress-and-the-report)). Closing the page
   doesn't stop it.

## Finding Plex's folders

Plex and this server often see the same files at different paths (Plex in
Docker with `/data/media`, this server with `/media`):

- **Already known**: a Plex folder whose files are in one of this server's
  locations, checked by a sample of Plex's files by name and size.
- **Looked for**: otherwise the server looks under the folders its
  libraries are in, a Synology's volumes (`/volume1`, `/volume2`,
  `/volumeUSB1`, …), `/`, `/mnt`, `/media`, `/srv`, `/Volumes`, `/data`,
  `/share`, the home folder, the folders mounted into its container and
  the folders inside these, by every end of Plex's path, most specific
  first (`data/media/movies`, `media/movies`, then `movies`; never a
  Windows drive's letter), with a fixed limit on how much of the disk is
  read for each folder however deep Plex's path, and takes a folder only when one of Plex's
  files is there with the same size: the one with most of them; of those
  with as many, one in a library here, then the most specific. Names compare after
  Unicode normalization and in lower case ([scanning.md](scanning.md#paths)),
  and a folder found keeps the disk's spelling; a title's file whose
  spelling differs from Plex's the same way is found by it.
- **Asked**: a folder still not found is asked for ("Where is
  `/data/media/tv` on this server?"), chosen with the folder picker on
  the server's own disk. It opens at the deepest folder above Plex's path
  that's here, else the top. A library brought without its folder found
  can't go on to People: Continue says how many still need one, until each
  is found or left out. One answer says where
  the others are too: `/data/media/movies` at `/media/movies` puts
  `/data/media/tv` at `/media/tv`, and the server checks each.
- **On a source**: a Plex folder whose files this server reaches through
  another backend (a paired server, later a bucket) is chosen as that
  location; its titles are then found by their ids
  ([below](#finding-plexs-titles)), since paths don't carry over.
- Each folder says, as it changes, whether Plex's files are there.

## Finding Plex's titles

New libraries are scanned first, as any library is
([catalog.md](catalog.md#grouping-files-into-copies)); the move then finds
each Plex title among the server's works:

1. **By its file**: the same file name and size, under the mapped folder.
   This finds most titles, before any metadata is fetched, so what
   everyone watched is there within minutes, even for a large library.
2. **By its ids**: TMDB, IMDb or TheTVDB, from Plex's `Guid` tags or the
   `guid` of Plex's older agents; an episode by its show's ids and its
   season and number. Titles found this way come over once the server's
   metadata fetch has identified its own works.
3. **Never by title alone.** Music is found by its file only.

- With matches and edits brought, Plex's matches are put on the works
  before the fetch, so the server fetches them by Plex's ids rather than
  searching by name, and works Plex matched differently take Plex's
  match ([Matches](#matches)).
- Titles found by their file show Plex's names, years and summaries until
  the server's own metadata arrives, and keep them when the server finds
  none.
- A Plex title with several files (versions, parts) maps to the copies of
  one work; its edition, where Plex has one, becomes the copies' edition.
- The move looks again while the libraries' scans and matches run, for
  up to 12 hours, and once more after they end: a title placed by a scan
  running as a look begins or ends isn't missed.
- Titles not found are listed in the report, by library.

## Matches

With matches and edits brought, each movie and show found here by its
file takes the match Plex has for it. That happens once the titles are
found, and before anything else is brought to them, so watch state,
collections, edits and artwork go on the work each ends up in. A show's
match is the show's: its seasons and episodes follow, by the numbers
their files have here, whatever order Plex shows them in.

What Plex matched a title to is its TMDB, IMDb and TheTVDB ids, as
[above](#finding-plexs-titles). A title Plex has unmatched, or matched by
an agent with none of these (`local://`, `none://`, personal media), is
left to this server's own matching.

| The work here | What happens |
|---|---|
| Shares any of the ids | Nothing: it's the same match |
| Matched by someone here, or said to be in no provider | It stays as it is, also when another title's match joins it |
| Still waiting for its match | It takes Plex's ids, and matching fetches it by them, not by its name |
| Matched to something else | It's matched again to Plex's, as Fix the match does, by the first id TMDB knows: its own, TheTVDB's (shows only), then IMDb's |
| A movie together with other Plex titles | Its copies leave for a work of their own, with Plex's ids and the labels it had here; the rest stay |
| A movie Plex has whole, in several works here | Each takes the match, so they become one |

- **As chosen by hand**: a match brought is the owner's
  ([scanning.md](scanning.md#identifying)), so renaming the file or a
  refresh doesn't change it, and Fix the match does.
- **With no TMDB key**, the ids wait on the works until one is added. A
  work already matched to something else keeps that match, and the report
  says so.
- **Two of one title** join, as in this server's own matching, unless
  someone keeps the two apart. Where one title's match is on a work that is
  itself to change, that one changes first. Where each waits for another,
  as when two films' matches are swapped, all are fetched first and change
  in one write, or none does: they never become one, and each keeps who
  watched it here. A copy someone here matched stays, and a title with its
  match joins it.
- **TMDB away**: the move looks again every 30 seconds, while there's a
  key, for as long as TMDB is still to be asked, up to 30 minutes, and
  then goes on; longer while titles with no file found are still looked
  for ([above](#finding-plexs-titles)). Until then what people have of a
  title still to be matched waits with it, and the work keeps the match it
  had. Stopping the move doesn't wait for TMDB's answer.
- **Titles found by their ids** are looked for again once matches change,
  as the ids are on other works then.
- **Not kept**, listed in the report by why, with the first 20 titles of
  each: TMDB doesn't know the ids (`unknown`), so a work waiting for its
  match is looked for by name
  ([scanning.md](scanning.md#identifying)) and another keeps its match, and
  moving in again asks once more; the
  title is kept apart here from the one that has the match (`apart`); Plex
  has several shows that are one here, which isn't split, or several films
  with one file, of which one's match is taken (`together`); or
  TMDB couldn't be asked (`not_asked`). A movie known by TheTVDB's id alone
  is `unknown`: TMDB doesn't look movies up by it.
- **What's kept** of each match brought, by the title's Plex key: the ids,
  the work, a movie's copies and the move, written with the match. The
  owner's mark counts as the move's own only while the work still has what
  was brought, and on those copies, so a match changed here since stays,
  and one changed on Plex since comes when moving in again.

## People and limits

- **Home users** become profiles of the administrator's account, before
  anything else is brought, each with Plex's name and picture, once: not
  over a picture of the profile's own, and an initial-only picture isn't
  brought (the profile shows its own initial). A picture that can't be
  read or kept is in the report, and is marked brought only once kept: a
  stopped move picked up looks again for those Plex didn't give, and
  Move in again for the rest. A new profile opens the
  libraries they could open on Plex; a library here that holds more than
  Plex shared with them stays closed, and the report says so. One Plex
  shared every library with opens every library brought from Plex, not
  every library here: a library that never was on Plex stays closed to
  them until it's opened in their limits, and the report says so
  ("Plex shared every library with them; here they open the libraries
  brought").
- **PINs**: the server can't read a Plex PIN. A PIN typed in step 4 is
  checked by switching to that user on Plex, and becomes the profile's,
  as Pley's import does, only where the profile has no PIN of its own (one
  set here, or set while the move ran, stays) and only on a member's
  profile that isn't an account's own sign-in: an account of their own
  signs in with a password, and an administrator's profile isn't guarded
  by a 4-digit PIN. The report gives each protected person's outcome:
  kept, the profile had one already, not typed, or not taken (an account
  of their own or an administrator's profile).
- **A PIN Plex asks for, not at hand**: PINs typed aren't kept (only their
  hashes, for the profile), so after a restart, or on a catch-up, Plex
  asks for them again. That person's history stays behind, marked as
  needing their PIN, and the report says what to do: type it and choose
  **Move in again**. That takes only the PINs typed
  (`{ again: true, people: [{ plex_user, pin }] }`), checks each with
  Plex, and keeps every other choice as it was: a stopped move picks up
  and reads their history; a catch-up brings it then.
- **Restrictions** become [limits](accounts.md#limits), as Pley's import
  makes them: an age limit from the ratings Plex allows, and label rules
  from Plex's labels. A rule that can't be kept becomes the strictest that
  can, and the plan and the report say so in one line for each person,
  however many weren't kept exactly, asking to check their limits. Limits
  that couldn't be set at all on a profile the move made get a line of
  their own in the report, asking to set them. Someone who joins a
  profile, gets an account, is found again or is left out takes no limits,
  so nothing is said of theirs. Plex
  writes a filter for each kind of library (movies, TV, music): parts
  joined by `&` that must all hold, each a choice of terms joined by `|`
  of which one must (a rating is out only where every denial in the part
  has it and no list in it allows it). Of music's filter only labels
  never shown are kept: its ratings, labels shown and other fields
  would hold for movies and TV here, so they're left, and it's said. The age is:
  - **From a list of ratings allowed** (`contentRating=G,PG,PG-13`): the
    oldest one's age, 13. Where the list skips a rating of the library's
    kind between the youngest of that kind it allows and the oldest on
    the list (G and R, not PG; or G, PG and TV-14, not PG-13), the age
    stops below the gap (0; 10), which hides titles Plex showed, and it's
    said. Ratings younger than every one allowed are left alone: no age
    limit hides them. Two lists that must both hold are the ratings on
    both. An empty list allows nothing rated: age 0. A list none of
    whose ratings reads as an age is age 0, said.
  - **From ratings denied** (`contentRating!=R,NC-17`): the oldest rating
    under the youngest denied, 13. Where Plex still showed an older
    rating (it denies PG-13 alone, so R showed), the age is kept that
    strict and it's said. A denied rating not known here could be any
    age: age 0, said. So is denying one for all ages, which no age limit
    hides. Denying unrated titles is what any age limit does, so alone
    it's the system's oldest age (18 in the US).
  - **Unrated works** show with the age where every filter with ratings
    let them through on Plex, denying ratings but not unrated ones, and
    the filters' age is the one kept (not a preset's lower one). A list
    naming `NR` shows titles rated so on Plex, never those with no rating,
    so unrated works stay hidden, and it's said; so does a denial naming
    `NR`, since Plex still showed titles with no rating. A preset's age
    as low as the filters' keeps unrated works hidden.
  - **Ratings are read** by Bosh's tables
    ([accounts.md](accounts.md#age-limits)), in the system most of the
    filters' ratings are in: a country written before them (`gb/15`,
    `UK: 15`), else the country with most of the bare names; in a tie the
    server's country, then the US's (Plex writes another country's ratings
    with the country), then the first. One written with its country is read
    by that country's ratings only (Korea's `kr/A`, for all ages, is never
    India's adults-only "A"). Plain numbers ("12", "CSM 5") are ages, and
    when most of the ratings are, no gaps are looked for.
  - **Movies and TV** are filtered apart on Plex; here one age covers
    both, so the lower of the filters' ages, and it's said when the
    filters differ.
  - **Plex's managed presets** (5 for Little kid, 11 for Older kid, 14
    for Teen) and the filters: the lower age.

  `label!=` labels become "never shown". A `label=` label in a part of its
  own becomes "only show works with these labels" (Instead of the rest),
  exact for Plex's "only titles with these labels"; a rating that must hold
  too, in that filter or the other kind's (`label=Kids&contentRating=G`),
  isn't kept exactly, since only these labels shows a labeled work whatever
  its rating, and it's said. One
  beside a rating in the same part (`contentRating=G,PG|label=Kids`: what
  the ratings allow, or what has the label) becomes "also show works with
  these labels" (As well as the rest), with the age read from the ratings,
  which is exact: unrated works show only where the ratings let them
  through, and labeled ones whatever their rating. It isn't exact, and it's
  said, where another part's ratings hold labeled works back too, or two
  parts each show a label. Movies' and TV's filters make one rule: where
  one shows its labels alone and the other beside a rating, the labels show
  alone, the stricter, said; as well as the rest shows labeled works past
  the age in every library, so a filter limiting ratings without the same
  labels beside them is said. A plan saved before it read the difference
  shows its labels alone, as it did then. Labels match without ASCII case,
  so one written two ways keeps its first spelling. A label longer than
  the catalog's 255 characters stays behind; where Plex showed only titles
  with such labels, the age is 0 and unrated works stay hidden, since every
  title would show without them. Of the rest, the first 50
  are kept. A label lost is reported as `other_filter`. A part
  naming a field there's no match for (`genre!=Horror`) is said; alone,
  every title had to pass it, so it's age 0.

## Watch state and history

- **Watched**, **resume points** and **ratings** of each Home user, read
  as that user (switching to them as the Home's administrator). Plex's
  ratings (0 to 10) are stored as they are, as every rating here is 1 to
  10; a 0 is no rating ([catalog.md](catalog.md#peoples-data)).
- **History**: each Home user's plays, with when and on which device.
  Friends' plays in the server's history are left out. They're read from
  the server's history (`/status/sessions/history/all`, newest first, a
  page at a time, each at or before the oldest the last one held, so a
  play deleted on Plex as it's read shifts none past) as its administrator, asked for by the server's own
  account id for each Home user brought (1 for its owner, the plex.tv id
  for anyone else), so a friend's are never asked for, and any other
  person's play in an answer is left out. Each becomes a finished play in
  [History](web.md#activity) for the profile the person became: of the
  copy the title was found by, as long as that copy, ending when Plex says
  it was watched, on the device Plex names (by its platform where it has
  no name), played with Plex: History says "Played on Plex", and the
  Dashboard's plays leave them out (this server never streamed them),
  while learned quiet hours count them, as when the household watches.
  A copy whose length isn't known yet leaves the play's length unsaid.
  Read as the administrator, a protected Home user's plays come without
  their PIN. Plays older than History keeps
  ([ops.md](ops.md#history-and-the-dashboards-numbers)) aren't brought;
  a play of a title not found here, or no longer on Plex, in a library
  brought stays behind and is counted so in the report; one in a library
  left out isn't brought or counted. Each is named by Plex's history id,
  so moving in again brings none twice to a profile (a person who becomes
  another profile on a later move has theirs brought to that one too).
  Plex refusing its history leaves that person's plays behind with a note
  in the report ("Plex wouldn't give their plays"); the rest of theirs
  comes.
- A resume point goes to the copy the play was on, so it resumes in the
  right edition ([catalog.md](catalog.md#peoples-data)).
- **A title merged into its duplicate** once the move found it, before this
  is brought or as it is, brings it to the one its files went to. What the
  person already has there stays, as when [moving in
  again](#moving-in-again): one they've watched keeps its times watched and
  when it was last, and a rating isn't replaced. Where Plex has the
  duplicate too, what it knows of that one comes first if it's been found by
  then. The plays of both are in History.
- Plex refusing one person's data marks theirs incomplete in the report;
  the move goes on.

## Recording rules

The move brings Plex's DVR recording rules (Plex's recording schedules)
as [Live TV recording rules](live.md#recordings), each made from the
program's next airing in this server's guide, as a rule made from the
guide is, and as the administrator's:

| Plex | Becomes |
|---|---|
| Record this airing | A rule for one program |
| Record the series, all episodes or new only | A series rule, all or new only |
| Any channel, or one channel | Any channel the program airs on, or that channel |
| Start early, end late | Padding before and after |
| Keep all, keep the latest *n*, delete when watched | How many to keep: all, the latest *n*, or until watched ([live.md](live.md#recordings)) |
| Prefer HD, replace lower resolution | Not kept: the feed is chosen by [Tuning](live.md#tuning)'s order, and a copy already here isn't recorded again unless the rule says so |
| The library recordings go to | The library recordings go to, as Plex's libraries were mapped |

- **Channels** are matched to this server's by their guide id, then by
  number and call sign; **programs** by the guide's series id, then by
  title within the matched channels.
- **Live TV not set up yet** (no channel shown has a program to come in a
  guide, which may still be being read): each rule is listed in
  the report as waiting for Live TV; **Move in again** once it's set up
  brings them. From then on Moving in and Settings → Live TV → Providers
  both offer it while any rule waits.
- A rule whose channel or program isn't found, or whose library wasn't
  brought, is listed in the report with why and the channel Plex names,
  never dropped silently; Move in again tries it again.
- A rule made by an earlier move is found again, never made twice; one
  removed here since stays removed, and the report says so.
- Plex refusing its DVR rules (a server whose DVR needs a Plex Pass the
  account hasn't), or answering them unreadably, is said in the report;
  the move goes on.
- **Recordings Plex already made** are files in its libraries, so they
  come over as any episode or movie does, with their watched state.
- **Testing**: Plex's DVR takes anything that answers as an HDHomeRun, so
  rules are made in Plex against Threadfin (an IPTV-to-HDHomeRun bridge in
  Docker) with a playlist of free streams and their guide, and moved in;
  CI checks the translation against Plex's saved answers.

## The library's care

What the household did to its library in Plex. These are the move's
steps after finding Plex's titles, each in turn, library by library (or
person by person), saving as it goes, so a stop or a restart goes on
from the next library; each reads Plex again for what it needs, and
finds Plex's shows and seasons through their episodes found.

- **Collections** (collections and playlists on): each movie or show
  library's, ordinary ones first, then smart ones
  ([below](#smart-collections-and-playlists)). Each keeps its title,
  summary, sort title and order (Plex's by release or by title, else its
  own order as Plex lists it), holding movies, shows and episodes (a
  season Plex holds stays behind, as collections here hold none). A
  title removed here as they're added is left out like any not found
  here, and the rest are added; moving in again adds it once it's back.
  A title merged into its duplicate before the move comes to the
  collections is the one its files went to; one merged as they're brought
  is left out like one removed. A collection holds 10,000 titles: with no
  room for all of them it takes those that fit, in Plex's order, and the
  report counts only those and says the collection is full (its `problem`
  in the API is `catalog.collections.tooManyWorks`). A
  poster and a background chosen or uploaded on Plex (locked there) come
  too, as the collection's own poster and backdrop, shown unless an
  administrator chose another here since; moving in again brings them
  to collections an earlier move made, as Plex has them then, and keeps
  a choice made here (collections are read whole for their locks and
  labels, as edits are). Plex's
  visibility becomes rows: *Recommended in library* puts it on its
  library's home, *Home* (the owner's or shared) on Home, after the rows
  there, within the 50 rows a place holds. A collection a tool keeps on
  Plex (Kometa marks its own with a label) is a collection like any; the
  report marks it as kept by a tool, never naming the tool, and so does
  the collection ("Kept by another tool"): the tool's token takes it over
  at its first change, once the tool is pointed at this server
  ([plex.md](plex.md#kometa)). A Plex collection that is one of TMDB's
  film series comes as its box set instead
  ([plex.md](plex.md#plex-collections-that-are-box-sets)).
- **Playlists** (collections and playlists on): each person's video
  playlists, read as that person (a protected Home user's needs their
  PIN typed for the move; without it, the report says theirs weren't
  read). A title gone from here since it was found is left out, and the
  rest are added; one merged into its duplicate is treated as for a
  collection. A playlist holds 5,000 titles: with no room for all of them,
  whether it's new or already here, it takes those that fit, in Plex's
  order, and the report says it's full (`catalog.playlists.tooManyEntries`).
  One made here keeps a title as often as Plex lists it. One here already
  gets each title once, so the report counts a title Plex repeats once.
  Music and photo playlists stay behind.
- **Edits** (matches and edits on): fields Plex locks, because someone
  edited them, become the owner's, so refreshes don't undo them: titles,
  sort titles, original titles, summaries, taglines, release dates,
  content ratings (Plex's `gb/15` is `15`, a board's own slash kept, so
  `in/U/A 13+` is `U/A 13+`; a bare age stays as the owner
  wrote it, `06` too, and is read as that age:
  [accounts.md](accounts.md#age-limits)), genres. Studios, and a year
  locked without its date, have no field here, and the report counts
  them. Plex's listings never say which fields are locked, however asked,
  so the movies, shows, seasons and episodes found here are read whole,
  50 to a call (`/library/metadata/1,2,3`). The same read supplies
  the artwork locks. The move keeps the chosen picture paths in memory
  until every library's ratings and labels are in place. If interrupted,
  it reads the locks again for artwork still to bring. A title merged into
  its duplicate since it was found leaves its edits and pictures behind
  where Plex has the duplicate too, as the duplicate's own come; its
  labels are added.
- **Labels** (always): go on works (a show's on the show), only ever
  added, so label rules carry on. A tool's `Overlay` label stays behind.
  A work holds at most 50 and keeps those it has: where more would come,
  those that hide titles from a profile brought, now or before, come first, and the report
  counts the work.
- **Artwork** (matches and edits on): posters, backgrounds and logos
  someone chose or uploaded in Plex (Plex locks them, read as edits'
  locks are), of movies, shows and seasons, become the work's own artwork, stored once by hash, as
  JPEG, PNG, WebP or GIF up to 20 MiB; the rest is counted unreadable.
  Posters a tool drew overlays on (its `Overlay` label) are left behind,
  so the work shows its own poster until the tool draws its overlays
  again, never one on top of another.
- **Open pages** refresh as the move writes edits, labels, pictures and
  earlier dates, including Recently added on Home
  ([`works_changed`](api.md#events)), at most every 10 seconds.
- **Markers** (always): Plex's intro and credits markers go on the copies
  they were found for, where a copy's file has none from its chapters or
  its owner, for "Skip intro", Up next and watched at the credits
  ([playback.md](playback.md#progress-and-markers)). A copy of several files, or a part of a shared file, keeps none, as
  Plex's positions are in the whole. Commercial markers stay behind.
- **Dates added** (always, read with the markers): a movie or episode
  whose date added in the library it came into is later than when Plex
  added it takes Plex's, so Recently added, new arrivals and smart rules
  on when it was added keep the order the household knew. A season's and
  a show's are their newest episode's, so they follow; when each first
  had a copy here moves earlier with them. A date only ever moves
  earlier, never to one in the future, and a scan keeps it, as a work's
  date in a library only moves earlier as its copies come; a work merged
  into another (matched again, or an episode placed by its absolute
  number) gives it its date where earlier. Filling in a show's
  episodes goes by when their files came, not by these dates. The move
  counts the works moved. If a section has to start again, the report
  counts each date moved and each copy given markers once, including
  those written before the interruption. The date and
  markers of a title in two Plex libraries brought into one here are
  counted once. A stop ends the step between
  batches of titles.
- **Matches** (matches and edits on) come before all of this
  ([Matches](#matches)).

## Smart collections and playlists

A Plex smart collection or playlist is a filter: a listing's address with
its conditions
(`/library/sections/1/all?type=1&genre=12&unwatched=1&sort=addedAt:desc`).
The move turns it into a [smart rule](catalog.md#smart-rules):

| Plex | Becomes |
|---|---|
| `type` (movie, show, season, episode, artist, album, track) | The kind it lists |
| Tag fields by id (`genre`, `label`, `collection`, `actor`, `director`, `writer`, `producer`, `studio`, `country`, `network`, `contentRating`) | The same field by name: the ids are read from Plex's lists for that library and matched to this server's genres, labels, people and so on. A content rating's id is its text (`06`, `PG-13`), compared as Plex does, as text, whether or not Plex's list has it |
| `title`, `year`, `decade`, `duration`, `resolution`, `hdr`, `audioLanguage`, `subtitleLanguage`, `editionTitle` | The same fields |
| `addedAt`, `originallyAvailableAt`, `lastViewedAt`, absolute or relative (`>>=-30d`) | Dates, absolute or relative |
| `rating`, `audienceRating`, `userRating` | Critics', audience's, the viewer's own rating |
| `unwatched`, `inProgress`, `viewCount` | The viewer's own data, evaluated for each profile |
| Operators (`=`, `!=`, `==`, `>>=`, `<<=`, contains, doesn't contain) | is, is not, contains, before or after, at least or at most |
| Advanced filters (`push`, `pop`, `or`, `and`) | Nested *all* and *any* groups; a group joining some conditions with `and` and others with `or` is ambiguous and isn't kept |
| `show.` on a show filter (`episode.` on an episode filter, `movie.` on a movie filter) | The field of what it lists itself, as without the prefix; a show counts as watched only when the viewer has watched every episode here. `unwatched=1`, `show.unwatched=1` and `show.unwatchedLeaves=1` (Plex's Unplayed Episodes) include partially watched shows. The viewer's rating (`show.userRating`) is kept. The scope of `show.inProgress`, `show.viewCount` and `show.lastViewedAt` is unclear, so those stay behind |
| `episode.originallyAvailableAt` on a show filter | Shows with an episode here released then ("an episode's release date is in the last 7 days"); "before" a date, but not "more than 7 days ago", which no one episode says. Plex means any of a show's episodes, so it isn't the latest episode's date |
| Other `season.` and `episode.` conditions on a show filter | Not kept |
| `sort`, `limit` | The rule's sort and limit: `contentRating` is the content rating, youngest first (`:desc`, oldest first), a show filter's `episode.addedAt` is when its newest episode came, and its `episode.originallyAvailableAt` is the latest episode. A sort rules don't have (`userRating`) is kept only without a limit: the rule lists the same titles by title, and the report says so, naming Plex's sort in words ("Sorted by title. Bosh can't sort by your rating, as Plex did."); with a limit it would choose others, so it isn't kept |

- **People and tags** are matched by name and, for people, by their
  provider ids where Plex gives them; a tag the server doesn't have yet is
  made (a label), or the condition stays and matches nothing until a work
  has it (a genre, a person), so it never widens the collection.
- **What can't be translated** (a field this server doesn't have, an
  operator it can't express) never becomes a looser rule: that collection
  comes as an ordinary collection holding what Plex lists in it now, in
  Plex's order, and the report names it with the parts that couldn't be
  kept, so the owner can make it smart again by hand.
- **Smart playlists** come the same way, as their owner's. A Plex filter
  lists one library, and a playlist's rule here looks in every library the
  profile sees, so the rule [names the library](catalog.md#smart-rules)
  Plex's came to, even when it's the only one of its kind: another may be
  added later. One whose Plex library wasn't brought comes as Plex lists it,
  and the report says why.
- Each translated rule is checked by listing it here and comparing with
  what Plex lists, by the works found: a difference beyond titles not
  found here is noted in the report, so a surprising collection is
  explained. Only the check needs Plex's list: when Plex won't give it,
  the rule still makes the collection.
- Collections Kometa keeps as smart collections in Plex come over as
  smart collections too.
- **Moving in again** makes smart, in place, a collection an earlier move
  brought as Plex listed it, when its filter translates now and it's
  unchanged here since (its title, summary, order and titles as the move
  left them): it keeps its id, its rows and its pins, and the report says
  so. One changed here since stays as it is, gets the titles it lacks,
  and can be made smart by hand. So does one that a smart collection or
  playlist here is made from, as [smart, it would leave them
  empty](catalog.md#smart-rules): a later move makes it smart once neither
  uses it. A smart Plex collection or playlist whose filter names a
  collection that's smart here comes as Plex lists it.
  A move records when it last changed such
  a collection; for one from a move before that was kept, unchanged means
  made during that move and changed no later than its end.
  A smart playlist an earlier move brought as Plex listed it is made smart
  in the same way, unless its person changed it since (its name or its
  titles).

## Progress and the report

- **While it runs**, Settings → Moving in shows the move: which step it's
  on, how far it has come, each new library's scan (files found, then
  read, with time left once the pace can be told), the titles found, each
  person's history as it's read, and the steps checked off with what each
  brought. **Stop** keeps what came over. Home shows administrators one
  slim line above the rows (the step, the first scan it waits on as its
  progress, and the way to Moving in), in place of the scan's own.
  Pin the move under Needs attention in the bell only while Plex is
  unreachable or an administrator needs to sign in again.
- **When it ends**, Moving in says how it went, with each person's sum
  and what didn't come over, and **See the report** opens
  the report in a dialog for a week. The notification opens the same
  dialog, or Moving in with the reason if the move stopped. Under skip
  markers the report counts titles that kept an earlier date added from
  Plex. It names unread parts even when recording rules weren't chosen.
  The report lists per library, titles found and not found (listed,
  with why and what to do); per person, the profile, its limits and what
  couldn't be kept, watched titles, resume points, ratings, plays and
  playlists; collections made, smart ones translated, and those brought
  as ordinary collections, with why; collections and playlists Plex
  wouldn't give the titles of, and those too full for all of them, each
  playlist with whose it is; the titles matched as on Plex, how many of
  them had another match here, those matched by someone here, and those
  whose match couldn't be kept, by why; edits brought; recording
  rules; how long each step took. A step stopped partway through a
  library goes on from that library's start, finding what it made
  there as made, so nothing is counted twice: a collection or playlist
  is made whole, with the note that the move made it, in one change. A
  move halted at any moment leaves none of it or all.
- The move runs as Upkeep jobs in the server's queue
  ([overview.md](overview.md#work-and-the-scheduler)); the first scans of
  the libraries it makes are New, as files just arrived
  ([scanning.md](scanning.md#a-files-way-in)). Listed in Activity →
  Tasks as one job that opens Moving in: after a restart it is kept, and
  since the Plex sign-in is forgotten with the restart
  ([Security](#security)), it waits for the administrator to sign in with
  Plex again (Home, the bell and Moving in say so), while what needs
  no Plex (reading new libraries' files) goes on; then it goes on from
  where it was. They stop asking on every tab as soon as it has a sign-in it
  can go on with, though the step it's on may take minutes more; if Plex then
  refuses that one, they ask again. Until that step ends, a restart asks
  again too, as it forgets the sign-in. Only the account that owns the server the move is from can
  go on with it: signed in to another, one it's shared with included, the
  move still waits, and Home, the bell and Moving in ask for the account that
  owns the server, on every tab and after a reload. They say so at once
  where plex.tv says which servers the account owns, else once the move has
  asked; signing in with that server's address and a token, the form refuses
  the account instead. Such an account never takes the place of a sign-in the
  move can go on with: the tab that signed in to it says why, and that the
  move carries on with the one it has. If Plex can't be reached it waits, saying so and asking
  every minute, until Plex answers or the administrator stops it; **Move
  in again** picks up a stopped move. Its stopped job may still be
  waiting for Plex then: once the move is picked up, that job brings,
  saves and tells nothing more, and what it was writing at that moment is
  finished first, so the picked-up move goes on from all of it. A move
  whose job fails for good stops, saying so, unless it was picked up
  again since the job began, when it goes on; if even that can't be
  saved, it stops when the move is next read, or as the queue tries again
  ([overview.md](overview.md#work-and-the-scheduler)), or at the next
  start, which also stops a move left running with no job to go on with
  it, never leaving it running.
- **Profiles whose history is coming** see one line on Home while it is
  ("What you watched on Plex is on its way"), and nothing of the move's
  workings.
- **Undoing the move** restores the backup made before it, with the same
  question as any restore ([ops.md](ops.md#backups)): it replaces
  everything since, not only what came from Plex. That backup is kept a
  month, listed in Backups as Before moving in. After a catch-up
  ([below](#moving-in-again)), Undo restores the catch-up's own backup
  instead, and says so: it undoes that catch-up and everything since,
  and what came over before it stays. An earlier run is undone by
  restoring its backup in Backups. A move restored to its own backup
  stays stopped rather than start over: the restore notes the backup it
  came from in the database ([ops.md](ops.md#backups)), so the move tells
  a restore from a stop while it backed up, however the restore was made.

## Moving in again

Running it again brings what is new and nothing twice, and never takes
anything away:

- Labels are only added; a date added only moves earlier; a work watched
  here stays watched; a resume point further on or newer than Plex's stays.
- A play brought before isn't brought again.
- Overrides made here, and matches fixed here, stay; a match changed on
  Plex since comes over the one an earlier move brought
  ([Matches](#matches)).
- A collection or playlist found again (the one an earlier move made from
  it, else one by its title) gets the titles it lacks; nothing is
  reordered or removed, and a row it was taken off stays as it is. A
  smart one here keeps its rule and gets no titles, even when this
  version can't read the rule (it's from a newer one). One an earlier
  move made and that was removed here since stays removed, as does one
  removed while a move brings it.
- An edit, a picture or a marker brought before and changed here since
  stays as it was changed; one taken back here since isn't brought again.
  An edit or picture Plex locked that no move brought yet (an earlier move
  without matches and edits, or before Plex's locks were read whole)
  comes, unless the field was changed here since: that stays.
- An edit and a recording rule are written with the note that a move
  brought them, and a title's watched state with how far bringing it has
  come, each pair in one change. A move halted at any moment never takes
  what it brought for a change made here, nor brings it again over a newer
  one, nor says a rule it made wasn't.
- A recording rule made before is found again. One saved is reported as
  made, even if the schedule can't be worked out just then: it's tried
  again.
- What a move keeps of what it brought is what moving in again needs: as
  a move ends, what only it needed (the works it labeled) is forgotten,
  as is what was brought to works gone since.
- Profiles made by an earlier move are found again; they keep the limits
  set here, gaining Plex's new labels, and the PIN they have.
- Each move starts by signing in to Plex again: the sign-in is kept in
  memory only, and forgotten when the move ends or the server restarts
  (not when a move whose job couldn't be queued stops at once: the tab
  has it again, to start with; nor when a job gives up after someone
  signed in again).
- Each catch-up makes its own backup first, as the first move does (Before
  catching up with Plex, kept a month), so it can be undone on its own;
  Undo in Moving in uses the latest run's backup. Picking up a stopped
  move makes none: the stopped move's backup still stands for it.

## The API

The web client sends a random UUID in `X-Bosh-Plex-Tab` on these calls.
The sign-in and plan belong to that administrator and tab. Older clients
without the header share a plan per administrator. The server keeps up to
32 plans in memory, dropping those idle for an hour on the next request,
and past 32, those of tabs that never signed in first.
Only one move runs at a time. Starting it hands that tab's sign-in to the
job. A move waiting for sign-in takes a fresh one only if it was already
waiting when the administrator began signing in, even if Plex has gone
away since, unless another tab gave it one it can go on with since. One that
has such a sign-in, its step not over yet, gives it up only for one known to
be the owner's or, while plex.tv won't say whose either is, for a newer one. The tab that resumed it reads
as signed in while the move has its sign-in; the one that started it
doesn't.

`wrong_account` in the move's state, and in Home's line about it, says that whoever is signed in to Plex
doesn't own the server the move is from: the move's own sign-in while it's
under way, and the tab's once it has ended. In a sign-in's answer it says so
of that sign-in, for the move under way.

Administrators only, in the web client's own session
(`admin_session`; [api.md](api.md#scopes)), never apps:

| Method | Path | What |
|---|---|---|
| POST | `/api/v1/moving-in/plex/sign-in` | Starts Plex's PIN flow → `{ code, url }`; or `{ token }` signs in with a token |
| GET | `/api/v1/moving-in/plex/sign-in` | `{ signed_in, wrong_account }`, asked until `signed_in` is true |
| GET | `/api/v1/moving-in/plex/servers` | The account's servers, owned ones choosable |
| POST | `/api/v1/moving-in/plex/server` | `{ id }` or `{ address }` → the server chosen |
| GET | `/api/v1/moving-in/plex/plan` | Libraries with their folders and where they go; Home users with what they'll get |
| POST | `/api/v1/moving-in/plex/folder` | Checks where this server sees one of Plex's folders |
| POST | `/api/v1/moving-in/plex/pin` | `{ plex_user, pin }`: checks a Home user's Plex PIN with Plex ("Check with Plex"), writing nothing; the start checks it again |
| POST | `/api/v1/moving-in/plex/start` | The choices → `202`; `{ again: true }` is Move in again, with any PINs typed again in `people` (only `plex_user` and `pin` are read; each is checked with Plex, so it needs the sign-in); a catch-up's `libraries` are Plex libraries the last move didn't bring, merged with its choices (the server chosen again and looked through first) |
| GET | `/api/v1/moving-in/plex` | The move's state and progress (with the Plex server's id, which a catch-up chooses again), and the backup Undo restores |
| GET | `/api/v1/moving-in/plex/report` | The last move's report, for a week |
| DELETE | `/api/v1/moving-in/plex` | Stops it, and forgets the sign-in |

Undo is a restore of the backup the state names, through Backups' own
route (`POST /api/v1/server/backups/restore`), with its question. Home's
answer carries the move's line (`moving_in`) for administrators and for
profiles whose history is coming; canceling the move's job in Activity →
Tasks stops it as Stop does.

Progress also comes on the event stream ([api.md](api.md#events)). The
shapes follow Pley's (its API doc's Moving from Plex), with this server's
ids, works and profiles.

## From Jellyfin

Not planned ([PLAN.md](../PLAN.md#version-1)); a sketch for whoever
builds and tests it. The same steps from a
Jellyfin server, read through its API with an administrator's API key:

- libraries by their folders, found as above; titles by file, then by the
  provider ids Jellyfin keeps;
- each user as an account with one main profile (an administrator can
  merge accounts into profiles afterward), with their parental rating
  and tags as limits;
- each user's played state, resume points, favorites (as My List) and
  playlists; collections; locked metadata and chosen images.

## Errors

In the API's shape ([api.md](api.md#errors)):

| Code | When |
|---|---|
| `plex_signed_out` | Not signed in to Plex, or the sign-in was forgotten (`409`) |
| `plex_refused` | Plex refused the token (`422`) |
| `plex_not_owned` | The server chosen, or the one a move picked up or caught up with is from, isn't the account's own (`422`) |
| `plex_unreachable` | Plex can't be reached at any address (`503`) |
| `move_running` | A move is already running (`409`) |

While the move runs, Plex refusing the sign-in (a `401`) waits for one;
Plex refusing one thing to a sign-in it takes (a `403`: a library, a
collection list or one collection's titles, the DVR, a picture) leaves
that thing behind, saying so, and the move goes on. A library's list
Plex won't give, or a collection it won't give whole (brought as listed,
without its picture), is said in the care's problems (`collections_unread`,
`edits_unread`, `labels_unread`, `artwork_unread`, `markers_unread`);
a collection or playlist whose titles it won't give isn't made, and one
already here gets none, both saying so (`plex_unreadable`). A smart one
whose rule translates is made from its rule all the same, a collection
unchecked against Plex's list, and one already here needs no titles.

## Limits

- Plex's answers are bounded and checked like any outside input: pages of
  at most 1,000 items, pictures only as JPEG, PNG, WebP or GIF up to
  20 MiB (a profile's picture as any profile picture: JPEG, PNG or WebP
  up to 1 MiB), text fields trimmed to the catalog's lengths.
- Items read whole (for the fields Plex locks) at most 50 to a call; a
  batch Plex can't read is tried an item at a time, one that times out,
  loses its connection or ends in a proxy's error (502, 504) too. Even
  consecutive damaged titles (500 while Plex still answers its identity)
  stay behind without holding up the rest. The report lists `edits_unread`
  and, for titles whose pictures would come over, `artwork_unread`. A
  picture answered so, a collection's too, is counted unreadable. A rate limit, another server
  error, or a timeout or lost connection for one item pauses the move.
- Requests to Plex at most 20 a second, two at once, so Plex keeps serving
  its people while the move runs.

## Security

- The Plex token is kept in memory only, for the move; never stored,
  logged or shown, and forgotten when the move ends, is stopped, or the
  server restarts. A sign-in whose move is never started belongs to its
  browser tab, and lasts while the tab goes on asking about the move, as
  the bell does on every administrator's page. After an hour without
  asking, it's forgotten at the next request about the move from any
  administrator's web client; until one comes, it stays in memory. Past
  [32 plans](#the-api) it can go sooner.
- Nothing is written to Plex: the move only reads, and switching to a Home
  user is a read of Plex's.
- Only a server the account owns can be moved in, and only by this
  server's administrator.
- PINs typed are checked by Plex and stored as any profile PIN, hashed,
  only on a member's profile with none of its own
  ([above](#people-and-limits)), never over a password or another PIN.
- Plex's addresses go through `OutsideClient`'s rules
  ([integrations.md](integrations.md#outside-requests)): plex.tv over HTTPS,
  the chosen server at the address plex.tv or the administrator gave, and
  a Home user's picture where plex.tv says it is (a Gravatar, Plex's
  image host) over HTTPS, public addresses only, sent no token.

## Open questions

None at the moment.
