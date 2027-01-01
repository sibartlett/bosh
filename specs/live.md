# Live TV

Status: **in progress**. Built (wave 1, server only): the providers (M3U,
Xtream, HDHomeRun, XMLTV), lineups merged into channels, groups and their
order, guides, a large lineup's choice, and what each profile sees, with
its favorites and pins ([As built](#as-built)). Built (wave 2, server
only): tuning, who gets a connection and taking one over, and the pause
buffer ([As built: tuning](#as-built-tuning)). Built: Settings → Live TV
in the web client, and Live TV in Jellyfin's apps, with recordings and
timers ([jellyfin.md](jellyfin.md#live-tv)). Built (wave 3, server only):
programs matched to works, recording rules, the schedule and its
conflicts, and recordings imported into libraries ([As built:
recordings](#as-built-recordings)). Built in the web client: the guide,
the player with the pause buffer and the small player, and recordings,
their rules and the schedule ([web.md](web.md#live-tv)). Built: casting channels ([casting.md](casting.md#live-tv)) and Plex's
recording rules moved in ([moving-in.md](moving-in.md#recording-rules)).
The server also supports [Schedules Direct](#schedules-direct) guides.
To come: for phase 3, recordings on the calendar and their
notifications, HDHomeRun tested against Threadfin, and sharing with
paired servers; Live TV through sources; and the gaps the sections below list as not yet,
such as recordings in Activity.
Meets LIVE-1 to LIVE-6 in the [overview](overview.md#live-tv-live). Starts
from Pley's Live TV (its `livetv` module and the Live TV part of its API
doc), and changes how providers combine.

Contents: [Terms](#terms) · [Providers](#providers) · [Channels and
feeds](#channels-and-feeds) · [The lineup](#the-lineup) · [The
guide](#the-guide) · [Tuning](#tuning) · [Connections](#connections) ·
[Pausing and rewinding](#pausing-and-rewinding) · [Recordings](#recordings)
· [Live TV through sources](#live-tv-through-sources) · [Testing](#testing)
· [Limits](#limits) · [Open questions](#open-questions)

## Terms

The general terms are in the [overview's glossary](overview.md#glossary).
This page also uses:

| Term | Meaning |
|---|---|
| Provider | Where feeds come from: an IPTV subscription (M3U, Xtream), a tuner (HDHomeRun), or a source server sharing its Live TV |
| Feed | One provider's stream of one channel, in one quality |
| Channel | What people see and tune: one or more feeds of the same channel, with one name, number, logo and guide |
| Connection | Here, one stream a provider sends at a time; providers limit how many. (The configured provider itself, which the glossary calls a connection, is the provider on this page) |
| Tuner | A running pull of one feed, which every viewer of it shares |
| Local viewer | Someone watching through this server's own accounts |
| Paired viewer | Someone watching through a home server this server shares Live TV with |

## Providers

A provider is a connection to an integration with the `LiveProvider` role,
and usually the `GuideSource` role too ([integrations.md](integrations.md)).
Settings, secrets, the "Test" button, health and request budgets come from
the shared layer; the traits here say only how to read lineups and guides
and how to tune.

```rust
#[async_trait]
pub trait LiveProvider: Send + Sync {
    fn capabilities(&self) -> &LiveCapabilities;
    /// Every feed the provider lists, divider rows included (marked).
    async fn lineup(&self) -> Result<Lineup>;
    /// The connection limit and how many are in use, where the provider says.
    async fn connections(&self) -> Result<ConnectionStatus>;
    /// Starts one feed. The connection is held until the lease is dropped.
    async fn tune(&self, feed: &FeedId, quality: Option<Quality>) -> Result<Tuned>;
    /// A feed's logo, fetched through the provider (its address can be the
    /// provider's own); checked and kept by `live`.
    async fn logo(&self, logo: &Url) -> Result<Bytes>;
}

pub struct Feed {
    pub id: FeedId,                // the provider's own, stable across refreshes
    pub name: String,
    pub number: Option<String>,
    pub group: Option<String>,
    pub logo: Option<Url>,
    pub guide_id: Option<String>,  // tvg-id, Xtream EPG id, the tuner's guide number
    pub quality: Option<Quality>,  // from the name or the provider: SD, HD, FHD, 4K
    pub divider: bool,
}

pub struct Tuned {
    pub locator: Locator,          // usually Proxy: provider URLs hold credentials
    pub stream: Option<ByteStream>, // the feed's bytes, for the proxy to read
    pub lease: Lease,              // dropping it ends the stream and frees the connection
    pub taken_back: Option<BoxStream<'static, TakenBack>>, // the server provider only
}

pub struct LiveCapabilities {
    pub limit_known: bool,         // the provider reports its connection limit
    pub subscription_status: bool, // active, expired, trial, expiry date
    pub qualities: bool,           // can be asked for a quality (a source server's transcodes)
    pub catch_up: bool,            // past programs can be played (later)
}

#[async_trait]
pub trait GuideSource: Send + Sync {
    async fn guide_channels(&self) -> Result<Vec<GuideChannel>>;
    fn programs(&self, channels: &[GuideChannelId], window: Range<DateTime>)
        -> BoxStream<'_, Result<Program>>;
}
```

| Integration | Roles | Lineup | Connections | Guide |
|---|---|---|---|---|
| `m3u` | `LiveProvider` | The playlist | Set by the administrator | An XMLTV address in the playlist, as an `xmltv` connection |
| `xtream` | `LiveProvider`, `GuideSource` | The API's channels and categories | From the account | The provider's EPG |
| `hdhomerun` | `LiveProvider`, `GuideSource` | The tuner's lineup, found on the local network | The tuner's count | The tuner's own guide where it has one |
| `server` | `LiveProvider`, `GuideSource` (a pairing) | The source server's shared channels | What the pairing may use now | The source server's programs |
| `xmltv` | `GuideSource` | – | – | An XMLTV address or file |
| `schedulesdirect` | `GuideSource` | – | – | Schedules Direct's JSON service, for antenna, cable and satellite lineups ([below](#schedules-direct)) |

- A provider only reports and frees connections; `live` decides who gets
  one ([Connections](#connections)).
- An HDHomeRun lists its streams by its IP address, even when it was added
  by name (`hdhomerun.local`). `hdhomerun` takes the streams on the address
  typed, and those on the host the tuner names itself by (`BaseURL` in
  `discover.json`, read with each lineup), which it asks for at the address
  typed: at a stream's own port (5004), or at the port typed when the stream
  has the same port as `BaseURL`. A channel whose stream is on any other
  host is left out.
- A tuned stream is read through the read proxy
  ([integrations.md](integrations.md#locators-and-the-read-proxy)), so the
  transcoder never sees a provider's address or credentials.
- `live-api` has the conformance suite every provider passes: lineups with
  dividers and shared ids, a lease freeing its connection, a stream that
  stops, a limit reached.
- The traits are written with boxed futures, as the integrations' others
  are; `live-api` also has `Discover`, how a build finds tuners on the
  local network (HDHomeRun's discovery), which the server hands `live`.

Each provider also has, in `live`:

- connection limit, read from the provider where it says
  (`limit_known`), else set by the administrator (default 1);
- refresh schedule for its channels and guide, run as Live jobs in the
  server's queue ([overview.md](overview.md#work-and-the-scheduler));
- order among providers, used when choosing a feed and ordering groups;
- a **Sort groups A to Z** switch, for a provider that lists its groups in no
  sensible order (off by default; [Group order](#group-order));
- subscription status where the provider gives it (active, expired, trial).

A provider's feeds are read on its schedule. Feeds that never play (no
answer, a 404, no data) or that are divider rows ("##### UK #####") are
offline until they play again, as in Pley, and are tried again in the
background while nothing of that provider is being watched.

## Channels and feeds

There is one Live TV area per server. Every provider's feeds go into it,
and feeds of the same channel become one channel.

- **Matching.** Feeds are merged into one channel when they point to the
  same guide channel: the one the administrator set, else the provider's
  `tvg-id` or Xtream EPG id, else one matched by name in the guide. A feed
  whose guide channel is uncertain stays a channel of its own.
- **Names compared with a guide's**, as Pley compares them: accents and
  letters written otherwise folded (`ᴴᴰ` is `HD`; marks that make another
  letter stay, as in [titles](scanning.md#identifying), so `ガ` isn't `カ`),
  case and punctuation
  aside, quality words left out (`HD`, `1080p`, `HEVC`, and `(HD+)`, a
  quality's own plus), and bracketed tags (`[LIVE]`, `[Backup]`, `[Multi
  Audio]`). Brackets that say which channel it is stay: a feed (`(East)`),
  a shift (`(+1)`, `(+1 hour)`), the word Plus (`AMC (Plus)` is `AMC+`),
  and a region (`Sky Sports (UK)` is `UK| Sky Sports`, never another
  country's). A guide's channel is found by its name as written first, then
  with its bracketed words (`BBC One (Scotland)` finds `BBC One Scotland`),
  then compared, one with programs before one without. Guide channels
  named alike only without their brackets (`ITV (London)`, `ITV
  (Granada)`) are a guess, and a name finds neither, unless one is named
  without them; a provider's streams of a channel (`[Backup]`, `[VIP]`,
  `[Multi Audio]`, its qualities) are one channel. Feeds are merged by a channel
  found so only where their names weigh alike (a quality or a provider's
  stream aside): `ITV (Granada)` may take the programs of the guide's only
  `ITV (London)`, but isn't merged with a feed of it.
- **Ids shared by different channels.** Providers give East and West, or a
  channel and its +1, one id. Feeds whose names differ by a time-shift
  marker (`+1`, `East`, `West`, `Pacific`) are never merged automatically.
- **Variants.** "BBC One HD", "BBC One FHD" and "BBC One 4K" from one
  provider are feeds of one channel, each with its resolution read from the
  name and confirmed when it first plays. Variants are always merged; when
  one is really another channel (a 4K channel that only carries events),
  the administrator splits it off by hand.
- **By hand.** The administrator can merge channels, split a feed off, or
  keep two channels apart for good. These choices are kept by the feeds'
  provider and ids, and survive every refresh.
- **One of each.** A channel has one name, number, logo and group, taken
  from its first feed by provider order unless the administrator set them.
- **Names without their region.** Many IPTV providers start every
  channel's name with its region ("CA| A&E HD", "UK| BBC 1 HD"). A
  channel's name is cleaned by the rule its group's is
  ([A large lineup](#a-large-lineup)), but only of a country: ISO 3166-1
  alpha-2 or alpha-3, or UK, but never SD or TV, which in a name are a
  quality and a word ("[SD] BBC One"). "CA| A&E HD" is "A&E HD", region
  CA, as are `|US| News` and `DE: Sport`. The provider's own name stays the feed's, and everything that
  matches by name reads it as before: guide channels by name, feeds merged
  across providers, time-shift markers and variants. Search finds a
  channel by either ("CA| ABC" and "ABC"). A name an administrator gave is
  shown as given, with no region. Names that start with capitals that
  aren't a country keep them: "AMC HD", "BBC: Earth", "NFL: RedZone".
  Groups keep the looser rule (any two or three capitals, "ARA| MBC"):
  their regions are what a large lineup's choice is made by, and
  administrators' choices are kept by them.
  - **Twins.** When shown channels from more than one region share a name
    ("BBC 1 HD" from UK and from CA, or from UK and with no region), each
    with a region is shown with it, as a tag beside the name, wherever
    rows aren't under a heading of that region (Favorites, Recently
    watched, a search, the player). Under its region's group, it goes
    without saying. One country is one region however it's written: UK
    and GB, CAN and CA. The administrators' lineup editor, which lists hidden
    channels too, tags every channel that has a region. The
    Jellyfin-compatible API's apps show no tags, so a
    twin's name there, and a recording's channel, has its region after
    it: "BBC 1 HD (UK)". Twins are counted across the shown lineup, not
    per profile, so a profile limited to one region's groups still sees
    the tag.

### Logos

- **Fetched when first shown.** A channel's logo is fetched through its
  provider the first time it's asked for (`/live/channels/{id}/logo`),
  never all at import; checked to be JPEG, PNG, WebP or GIF by its bytes,
  kept in `blobs/` and served from there. Its address is never sent. One
  that can't be fetched isn't asked for again for a while (a minute that
  doubles, up to an hour), and a refresh tries them all again.
- **The plate it sits on** (DESIGN.md#live-tv) is read from the logo once,
  when it's fetched, by its outer edge: the opaque pixels next to
  see-through ones. Two fifths of the edge or more light (relative
  luminance 0.55 up), under a quarter dark: `dark` (the theme's night
  surface). Two fifths or more dark ink (0.05 down): `light`. A quarter
  or more each: `mid` (gray, #272). Otherwise, or with no see-through
  edge (a JPEG, a box of its own): `panel` (the theme's panel). A channel
  sends it as `logo_plate`, null until its logo's fetched and read: it's
  read after the logo's sent, so the first answer doesn't wait. A logo
  whose address changes is read again when it's next fetched.
- **Bounded.** Logos are untrusted pictures: one is read only when its
  header says 2048 by 2048 pixels or fewer (4096 a side at most), its
  decoder may allocate 32 MB at most, only an animation's first frame is
  read, two at a time on the processor pool pictures are made on; those
  waiting are held once each, by channel and logo, their bytes read only
  when their turn comes. One that can't be read, or whose reading panics,
  gets `mid`.
- **Logos kept without a plate** (not read yet) are read when they're next
  asked for, from their copies in `blobs/`, never fetched again for it; one
  whose copy is gone is fetched when it's next shown.

## The lineup

What the administrator sees and edits:

- every channel with its feeds, filtered by provider, group, state (shown,
  hidden, without a guide, offline) and name;
- for each channel: name, number, logo, group, guide channel, hidden;
- for each feed: provider, resolution, state, and whether it is in use.

Hidden channels are nobody's to watch. Groups come from the providers' group
names, cleaned of region prefixes as Pley does ("UK| Sport" is "Sport",
region UK), and the administrator can rename, merge or hide them. Channels'
names are cleaned the same way ([Channels and feeds](#channels-and-feeds));
the lineup shows each feed's name as its provider gives it.

Access is per group as well as for Live TV as a whole: a profile can be
limited to some groups (a kids' profile sees only "Kids").

Favorites are each profile's own: a star on a channel puts it in the
profile's Favorites, a group of its own at the top of the channel list and
the guide, kept with the profile's other data
([catalog.md](catalog.md#peoples-data)).

### Group order

The same everywhere: the web client's channel list and guide, the
Jellyfin-compatible API's channels, and what a source server shares.

1. **Favorites**, the profile's own, then **Recently watched**, its
   channels watched in the last 7 days, most recent first.
2. **The administrators' order**, where they've dragged groups into one
   (Settings → Live TV); it wins over what follows, and groups it doesn't
   name come after it in the order below.
3. **The providers' order**: the groups as the first provider (by the
   administrators' provider order) lists them, then groups only later
   providers have, in theirs. Many providers order groups on purpose (their
   own country first, then sports, news, movies), so this is the default.
4. **A to Z** within a provider that has **Sort groups A to Z** on: its
   groups by name, sorted by the rules of the language shown (accents,
   Chinese), in the places its groups take.

- A merged group takes the place of the first of the groups merged into
  it; a renamed one keeps its place.
- **Within a group**, channels go by number, then name.
- **A source server sharing Live TV** sends its groups in its order; on
  the home server they're one provider's groups like any other.

### A large lineup

Some IPTV providers sell the world: one account with 25,000 channels in
2,000 groups from 80 regions (mostly countries). Most of it is nothing anyone in the home
watches, so a large lineup comes in by choice, and every list of channels
is paged.

- **Large** means a provider whose first refresh has more than 2,000
  channels or more than 100 groups.
- **Regions** come from the group names' prefixes, cleaned as above:
  two or three capital letters before `|` or `:` (`UK| Sport`,
  `|US| News`, `DE: Sport`). Groups without one go under No region; the
  lineup editor's filter takes it as `no_region` (`GET /live/lineup`, and
  a bulk change's `all_matching`), with channels in no group; with a
  region as well it's refused (`regionAndNoRegion`). A country written two
  ways in one lineup (`CA| News`, `CAN| Sport`) is one region wherever
  regions are listed, chosen or filtered by: one row, by the shortest way
  it's written, with both's groups. Two groups of one name in it (`CA|
  Sport`, `CAN| Sport`) each show the tag their own name gives them; no
  other group in a region's row does. The filter's `region` takes any of
  them. It's the rule channels' twins are told by, so SD and TV are never
  a country's.
- **Choosing what to bring in.** Nothing from a large provider is shown
  until an administrator chooses its regions and groups (Settings → Live
  TV, as the provider is added). The choice starts with the server's
  country ([accounts.md](accounts.md#age-limits)), however the groups
  write it (CA or CAN), without its adult, shopping and radio groups. It
  never starts with everything.
- **What isn't chosen is hidden, and kept.** The groups that aren't chosen
  are hidden groups like any other ([The lineup](#the-lineup)). They're
  refreshed and matched, and an administrator can show them later. A small
  provider's groups are all shown, as before.
- **New groups** that a large provider adds in a later refresh come in
  hidden. Settings says how many are new, to look over.
- **Where a profile starts.** The guide and the channel list open on the
  profile's channels:
  - its Favorites;
  - its Recently watched;
  - the groups it pinned, up to 8;
  - until it pins any, the groups its administrators picked to start on
    ("Start here", up to 8).

  Pins are the profile's own, kept with Favorites. Every channel, by
  number, is one choice away, not the default.
- **Watched most in the home.** A profile with nothing of its own yet is
  shown the channels watched most in the home this week, of those it
  sees: the channel list and the guide take `watched_most=true`, most
  watched first. The server counts each watch of a channel that lasts a
  minute (a quick flick past doesn't count), a day at a time, for the
  whole home and never by whom.
- **Paged everywhere.** Clients never get a whole lineup:
  - The guide is asked for a window of rows (at most 100 channels) and a
    window of time (at most three days). Each row has the first 500
    programs in start order that end after the window opens and start
    before it closes. A channel with no such programs keeps its row.
  - The channel list is asked for by cursor (100 at a time).
  - Each answer says how many there are in all, so the client can draw a
    scroll of the full height and fill it as it's reached.
  - Groups come as one list, with their country and channel counts. 5,000
    groups is a small answer.
  - Search finds channels by name, whatever its case
    ([catalog.md](catalog.md#names-alike): "türkiye" finds "TÜRKİYE"), or
    by number on the server. A jump gives the zero-based place of the
    first channel in the filtered view whose number matches exactly,
    ignoring whitespace around the requested number. The guide also
    takes `channel=<id>` for that one channel's row, as the player reads
    it.
  - The administrators' lineup editor (`GET /live/lineup`) reads only
    what a page needs: a group's or a region's channels from those
    groups; every channel, or every shown or hidden one, in the lineup's
    order, stopping once the page is full; and a page's channels, feeds
    and kept-apart pairs in one query each. The counts are of the
    channels of each state the filter matches, not the page. A bulk
    change to "all matching" reads every id the filter matches at once.
    While another filter's page is on its way, the web client keeps the
    last one, dimmed, and says it's updating.
- **Hidden means not sent.** Hidden channels and groups reach only the
  administrators' lineup editor, never a profile's guide, the
  Jellyfin-compatible API ([jellyfin.md](jellyfin.md#live-tv)) or a paired
  home server.

### As built

Wave 1 settled these:

- **Crates.** Each integration is its own crate behind a Cargo feature of
  the server (`live-m3u`, `live-xtream`, `live-hdhomerun`, `live-xmltv`,
  and `schedulesdirect`; all on by default); the rules are `live`, which depends on none of them.
- **Feed ids.** M3U has none of its own: a feed's id is a hash of its
  `tvg-id` and stream address, so it's stable and never an address.
  Xtream's is its stream id, a tuner's its guide number.
- **One `GuideSource`.** The guide types are `live-api`'s as Schedules
  Direct built them: a guide's errors are `GuideError` (a provider's stay
  `LiveError`), moments are `jiff::Timestamp`s, and a `GuideChannel` has
  one name with its call sign, numbers and affiliate, and the other names
  it goes by. XMLTV's channels show their first name that isn't a number,
  keep their other names to match feeds by, and their numbers are the
  rest. A tuner's channels (a provider whose capabilities say `tuner`,
  as `hdhomerun`'s do) take their guide channel by
  `live_api::match_channel`, by number then call sign, in each guide in
  order, and a guide's refresh asks for those stations too. Two tuners'
  channels merge only when their number and name both agree, so two
  markets' channels on one number stay apart; a tuner's own guide is
  matched only to its own channels, and a tuner's guide id (its number)
  matches by id only there.
- **A playlist's guide.** The XMLTV address an M3U playlist names becomes
  an `xmltv` connection of its own, its address a secret.
- **A channel's user agent** (`#EXTVLCOPT:http-user-agent`, or `|User-Agent=`
  after its address) goes with every request for the channel. For one
  served as HLS, that's its playlists, initialization sections and segments
  too, on whichever host they are, as players send it: the hosts of a
  provider's segments may check it as well. A redirect to another host drops
  it, as it does [a call's other headers](integrations.md#outside-requests).
- **Groups** are one per cleaned name and region, whichever provider lists
  them; a provider's group names are kept (`live_group_sources`), so
  renames and merges survive refreshes.
- **By hand** is kept on the feeds: a merged or kept-apart feed is *held*
  to its channel (and gathers feeds that match it), a split-off feed stays
  *alone*. Two held channels never merge. "Let refreshes decide" lets go.
- **Lapsed accounts.** An expired or disabled subscription marks its
  provider's feeds offline until it's renewed: the account is read before
  the lineup, so one whose lineup is refused still shows its state. Its
  feeds are never marked missing meanwhile, and a lineup that comes back
  empty is kept the same way, offline, with `live.empty_lineup` as the
  provider's `refresh_error`.
- **Merging, carefully.** A guide id no guide has is taken for a
  placeholder, and merges nothing, once one provider gives it to more than
  three differently named channels. A provider's variants of a name don't
  merge when they point to guide channels that differ by more than quality
  ("Eurosport 1" in UK and in DE).
- **Guides** are read in one `programs` call each (a guide service counts
  each call), for the guide channels of feeds in groups or on channels
  shown, from providers chosen from. Programs are written as they come, a
  batch at a time, and those the read didn't see go at its end. Guides are
  read again when a lineup is added, removed or chosen from, and when an
  edit shows channels or gives one another guide channel.
- **A playlist's guide** (`url-tvg`) becomes a guide connection once, which
  goes with its provider in the same write, even one added just as the
  provider is removed, and whether it's removed through
  `/live/providers/{id}` or `/connections/{id}`. One an administrator removes isn't made again, and
  one that doesn't open is tried at a later refresh: 6 hours on, then 12,
  doubling to a week. A playlist that names another guide (another scheme, host, port or path;
  not only another query, where tokens that change each time go) has it
  tried at once. So is an Xtream-style guide (`xmltv.php` with a
  `username` and `password`) once its playlist's connection is changed,
  as new credentials are, its count started afresh: a token that changes
  on its own still waits. It reaches no further than its playlist: one
  set up with a public address can't name a guide on the local network. A connection's cache folder (a guide's copy)
  goes when the connection does.
- **Failed refreshes** of a lineup or a guide are tried again 15 minutes
  on, then 30, doubling to 12 hours, not at every due check.
- **A large provider's choice** leaves out a group another provider lists
  too for itself only: the group stays as it is for the other provider,
  and the large provider's feeds in it count for nothing (shown, tuned,
  named) while their channel is in it. Showing or hiding the group by hand
  applies to every provider's feeds in it, and a channel moved to another
  group by hand counts them again. A shared group the provider starts
  listing after its choice comes in left out, and new, to look over as its
  other new groups are (only a large provider counts new groups).
- **A to Z** sorts by the rules of the server's language (Settings →
  Server), else by Unicode's own order.
- **Limits.** A profile's Live TV groups are `live_groups` in its limits
  (null for every group), within its main profile's as libraries are.
- **Programs matched to works** after each guide refresh
  ([As built: recordings](#as-built-recordings)): a program's `work` is
  the catalog's episode or movie it is, when the catalog has one.

## The guide

- Each channel takes its programs from one guide: the administrator's
  choice, else the first by provider order that has programs for it.
- Guides are XMLTV (by address or file), the provider's own (Xtream, the
  tuner's), or Schedules Direct ([below](#schedules-direct)). A guide
  address can hold credentials, so it is treated as a secret.
- A program whose start or end isn't a time (the 31st of February, the
  25th hour) is left out, never rolled over into the next day or month,
  and the guide's read logs how many were.
- A guide that ends before its `</tv>` (a download that broke off, a
  provider that stopped writing part way, a gzipped stream cut short or
  damaged) is refused, never read as the whole guide: the source keeps the
  programs it had, and its refresh error says its guide stopped part way
  (`live.guide_cut_off`, apart from one that can't be read) until a
  later refresh reads it whole. The programs read before the cut are
  written; those it had that they overlap go, as do those over before the
  window kept, so a guide that's always cut off neither
  shows two programs at once nor keeps its past for ever. Its channels
  come first, so a guide cut among them is refused as it's opened or its
  channels read. Only the root's own `</tv>` ends it; what follows isn't
  parsed, but a gzipped guide is read to its stream's end for its check,
  and the read logs a warning where more than whitespace follows (two
  guides joined in one file: only the first is read). A read that fails
  part way matches the lineup's channels to the guide's channels and
  programs it wrote, as a whole read does.
- A lone `&` (a provider's `Tom & Jerry`) is read as written, not as a
  reason to refuse the guide.
- Days kept ahead: 1 to 14, default 7.
- **Programs are matched to works**: a program with a series and episode
  numbers, or a title and year, is matched to its show and episode or its
  movie in the catalog, by the metadata providers. Matched programs show
  the work's artwork and summary, and recordings of them land on the right
  work.

### Schedules Direct

An antenna's channels have no guide of their own worth having: an
HDHomeRun gives a few hours, and XMLTV for antenna lineups usually means
running a grabber by hand. Schedules Direct, a paid, non-profit service
built for this, sells the guide data TV makers use, for the US, Canada
and other countries it lists.

- **The connection** holds the owner's Schedules Direct name and password
  (kept as secrets; the service takes a hash of the password, never the
  password itself) and the lineups chosen: found by country and postal
  code, up to the number the service allows an account (4 by default at
  the time of writing; its support raises it on request), added to the
  account from the server.
- **Matching channels**: the server matches each lineup's stations to the
  tuner's channels by channel number, then by call sign, and asks the
  administrator about the rest, as for any guide
  ([Channels and feeds](#channels-and-feeds)).
- **Fetching**: daily, as a Live job, and when the lineup changes; the
  service says which days of which stations changed, so only those are
  fetched again. Programs come with series and episode ids, season and
  episode numbers, original air dates, and new or repeat, which matching
  programs to works and "new episodes only" rules use
  ([Recordings](#recordings)).
- **Limits**: the service's own (a token a day, requests per day), kept
  by the connection's budget ([integrations.md](integrations.md#budgets)).
  An account that lapses shows as unhealthy, and the guide runs out
  after the days it has.
- **Testing**: against recorded answers from the service in CI, with a
  lineup change and a lapsed account.

As built (`crates/schedulesdirect`, behind the `schedulesdirect` feature):

- **Signing in**: the user name and password are secrets; only the
  password's SHA-1 is sent, and neither is logged. The token lasts a day
  and is kept for each connection and its credentials across its opens
  (in memory: a restart signs in again), so a change of settings that
  doesn't open leaves the open connection's token alone. It's renewed ten
  minutes before it expires, and at most 12 sign-ins the service answered
  are made a day. After the service refuses the account (its password, a
  locked or disabled account) it isn't asked again for 6 hours, and after
  it says it's offline, for an hour, whatever reopens the connection:
  each sign-in counts against the account. A lapsed account still signs
  in and reads its status.
- **Health**: the account's status is asked for at most hourly. A
  lapsed account is offline (`schedulesdirect.lapsed`, with its date) and
  still opens, so the guide kept is served while it lasts, as does one
  whose service can't be reached when the server starts, once it has a
  guide kept: its stations then come from the lineups kept. When nothing
  kept covers a window and the service can't be asked, the guide says
  why. A service offline, or an account refused, makes it offline;
  one ending within 14 days is degraded (`schedulesdirect.expiring`), as
  is a busy service.
  "Test" says the lineups, the stations and the date the account is
  active until.
- **Lineups** are kept on the Schedules Direct account itself. Each
  lineup's map and stations are kept in the connection's cache folder,
  and fetched again only when the status says the lineup changed. A
  station's numbers are its virtual channel ("7.1") on an antenna, its
  channel on cable, across every lineup chosen; `live_api::match_channel`
  matches a tuner's channel to one by number, then by its name read as a
  call sign ("WLS-HD" is WLS), only where exactly one station has it.
- **Programs** are kept a file a station in the cache folder, by UTC day
  from yesterday, with the hashes the service gave the days in a small
  file beside it. A fetch asks for the hashes of the days the window
  covers and the day before it (an airing is filed under the day it
  starts), then for the days whose hash changed, then for the programs
  in them whose own hash changed; a day with a program the service
  hasn't ready is fetched again next time. Only changed stations' files
  are read to fetch, and the programs are then read a station at a time. A series id is
  the episode's with its last four digits as zeros ("EP012599310061" is
  of "SH012599310000"), as the service's examples show.
- **Limits**: the connection's budget allows 1,000 requests a day, two
  at once; a day's fetch of four lineups takes a few dozen.
- **Routes**, for administrators, under
  `/connections/{id}/schedules-direct`: the account (its end, its
  lineups, the most it may have), `countries`, `headends?country&postal_code`,
  `lineups/{lineup}` (`PUT` adds, `DELETE` removes) and `stations`. What
  the service refuses answers 422, and the service busy or out of reach
  503, each with `details.reason`.

## Tuning

A viewer asks for a channel; the server picks a feed:

1. A tuner already running for any of the channel's feeds: the viewer joins
   it. This costs no connection.
2. Otherwise, the feeds the viewer may use ([Connections](#connections)),
   in this order:
   - online before offline or erroring;
   - the provider with a connection free that this viewer may take;
   - the quality that fits the device and the network, as Automatic picks
     among a movie's copies ([playback.md](playback.md));
   - the administrator's provider order;
   - for a home server: its own providers before a source server's, whose
     connections can be taken back ([Live TV through
     sources](#live-tv-through-sources)).
3. If no feed has a connection free, the server answers with what is using
   them, and the viewer may take one over where the rules allow.

When a tuner's feed fails while people watch, the server moves them to the
next feed of the channel without them asking, keeping their place in the
pause buffer where it can.
A provider's clock can start again, within a connection or on the next, and
another feed has a clock of its own. The times of what comes after are moved to
[follow on](#as-built-tuning), so players and recordings see one clock.

### Watching together

A [live group](playback.md#live-tv-groups) requests HLS for every viewer.
Count each device against its profile's stream limit, including other
playback. For a replacement, set aside only the plays on selected
devices that this profile will replace. Check the count and the plays
again together before ending any of them. Count every reserved viewer
and any shared movie once if a player keeps it. A late join needs a
free device. Reject duplicate tuner ids. A browser and a TV using the
same tuner id cannot replace each other's viewers. A TV's tuner id
does not identify a title the TV can replace.
Choose a common size from the selected browsers' screens and
network estimates. Use the ordinary provider, tuner, recording reservation
and conversion rules. Never ask to take over a connection. Reuse a
running feed and its compatible live output. Each viewer still has a
separate stream key and lifetime. A missing transcoder, a forbidden
conversion or different output jobs refuse the start or join. Two
renditions can have quite different windows even on the same tuner.

The clock binds to one live job. Track its media sequence and add the
actual EXTINF durations of departing segments in microseconds. Never
multiply the sequence by a nominal segment length. Verify the overlapping
segments on every refresh. Stop on a rewind, lost overlap, changed
duration, explicit discontinuity, end marker or lost job. A provider
reconnect can continue while the same output stays continuous. Retry
transport errors and 5xx responses from that job every 250 ms for up
to three seconds. A missing job or malformed playlist ends the clock.

Each load requests a unique playlist naming its first segment. Serve
that window on first use, retaining the preceding origin for a request
that crossed one refresh. Further reads follow the window. The player
keeps the origin of the load and adds it to local readings, subtracting
it for seeks. The channel's ordinary playlist and raw transport stream
are unavailable with a group key.

## Connections

Each provider's connections are counted on their own. A tuner holds one
connection however many people watch it. It stops 20 seconds after
no viewer's stream is read and no viewer has reported, so a player that
opens its stream again keeps it (it reports first: [web.md](web.md#live-tv)),
and a tab closed without a word frees the connection soon. A player that
leaves on purpose (changing channel, closing the player) says so, and a
tuner it was the last reader of stops at once, so changing channel on a
provider with one connection free doesn't wait.

A small player ([web.md](web.md#live-tv)) is a viewer like any other: it
holds its connection while it plays, it's listed in "No connection free"
with who and where (and that it's a small player), and it can be taken
over. Closing it is leaving on purpose.

### Who comes first

From first to last:

1. **Local recordings** scheduled on this server.
2. **Local viewers**.
3. **Paired recordings** (recordings a home server asked for).
4. **Paired viewers**.

The rules that follow from that order:

- **Paired viewers use only what local ones leave.** When a local viewer or
  recording needs a connection and every one is in use, a connection held
  only by paired viewers or paired recordings is taken back, without asking
  ([Taken back](#taken-back)).
- **A reserve.** The administrator can keep some of a provider's
  connections for local use (default 1 when the provider has more than one).
  Paired viewers never take one of those, even when it is free.
  It is held under a limit set here whenever either is changed, since two
  administrators can each change one.
- **A limit per pairing.** Each pairing sharing Live TV has its own most
  connections at once (default 1), across all providers.
- **Joining is always allowed.** A paired viewer can join a tuner that is
  already running, local or not, since it costs no connection. A local
  viewer joining a tuner paired viewers started makes it local: it can no
  longer be taken back for another local viewer.
- **Paired viewers never take over** a connection from anyone, local or
  paired. Between pairings, the first to tune keeps the connection.
- **Who sees it.** When a connection is held by paired viewers, the source
  server's administrators see which pairing holds it; everyone else sees
  only that a shared server is using it.

### Taking over, among local viewers

As in Pley: when every connection is held by local viewers, the server says
which channels hold them and who watches (names only to administrators),
on which device by the name it has now
([playback.md](playback.md#an-accounts-devices)). A
viewer may take over a connection only they watch; an administrator may take
one no other administrator watches. Someone whose channel is still starting
holds its connection as much as someone watching: they're listed, named and
taken over by the same rules, and the words say they're starting it.
Everyone ended by a take-over is told, in words that name the taker only to
people in the same home. A recording is never taken over.

The words, as the web player has them: the person taking over sees each
connection in use, "Take over" beside each they may take, and, for an
administrator, "Taking over stops Alex's picture, and tells them why"; a
member sees another person's connection as "Someone in your home". One
whose channel is still starting is "Alex · Kitchen TV, starting the
channel", and as there's no picture to stop yet, "Taking over stops Alex's
channel, and tells them why". The person ended sees "Simon took over this connection", what Simon is
watching (where their profile sees that channel) and what still plays ("Channels from your HDHomeRun still
play"), with another channel and the guide; someone outside the home is
told only that someone needed the connection.

### Taken back

When a paired viewer's connection is taken back:

- the source server stops that tuner at once, ends the grant, and sends the
  home server a `live` event ([pairing.md](pairing.md#events)); the home
  server asks which grants ended, by request;
- the home server moves its viewers to another feed of the channel it can
  use (its own providers first) within a few seconds, at the same place in
  the pause buffer where it can;
- if there's none, its players stop and say the channel's provider needed
  the connection, without naming the source server's people.

A paired recording taken back moves to another feed the same way; if there
is none, the recording keeps what it has, is marked incomplete, and tries
again every minute until the program ends.

## Pausing and rewinding

Every tuner keeps a buffer, 1 to 60 minutes (default 5), that its viewers
can pause and rewind within. Joining a running tuner starts at live, with
the buffer behind it.

### As built: tuning

Wave 2 settled these:

- **Where.** The rules are `live::tuning`: sessions and tuners, who gets a
  connection (`tuning::connections`, rules alone, tested on their own), the
  pull and the pause buffer. `live-api` reads MPEG-TS (`ts`: the last
  keyframe of a chunk, the tables, the PMT's codecs) and follows an HLS feed
  segment by segment (`hls`), joining an audio rendition of its own into the
  picture's stream, as Pley's tuner did: every provider's `tune_address`
  takes either. When the two are cut alike, each segment of the picture gets
  the sound of its own moments, all of it from the picture's keyframe on,
  where a viewer joins: with no sound there, the transcoder's FFmpeg gives
  up. The two playlists' numbers needn't match (RFC 8216, 6.3.2),
  so the sound starts with the picture by their timestamps: sound that ends
  before the picture's first segment starts is passed over, and that segment
  waits up to 5 s for its own. If none comes by then it takes the last
  passed over, as the transcoder decides from the first segment whether the
  channel has sound. Sound that starts a segment of its own or more after the
  picture is read from further back in its playlist, as far as that lists
  any. Sound that comes back after an outage (three failures in a row, then
  30 s) starts with the picture the same way, but the picture doesn't wait:
  what's over already is passed over until some covers it, the newest listed
  is reached, or that went on for 15 s of the picture. The next sound is due
  by the timestamps too, not only by the durations listed, so sound cut at
  other places than the picture isn't late, and sound whose durations are up
  to a second short doesn't run further and further ahead. Sound that says no
  time, or one a minute or more from the picture's, is played as it comes.
  When either playlist skips segments, what was skipped is measured by that
  playlist's own timestamps, as the other may be on another clock or not past
  a break yet. The picture's segment after a skip is read before its sound, so
  how much to pass over of the sound is known by then; while what comes after
  that isn't listed, the sound is played late. Sound whose own playlist skips
  waits for its picture, though not again once what it waited for was gone
  when it was due. A skip that can't be measured, because the timestamps break
  in it too, isn't made up for. A segment of sound that doesn't come the
  second time it's asked for gives way to the one after it, or the next time
  to the second after it. The newest, as it may be listed before it can be
  read, is asked for three times, then left until one after it is listed.
  Sound for the picture's first segment is asked for as long as that waits.
  Requests for sound never wait past their time for the provider's limit,
  which holds for those after them. A sound playlist that alone starts its
  numbers again looks like one from a server that's behind: when for 15 s
  it lists only segments before the one that's due, the sound is looked for
  beside the picture afresh, as after an outage. Should the server have been
  behind after all, the last 8 segments heard are known by what they hold
  and aren't heard again: at worst, a few seconds before them are. A playlist
  that lists nothing new isn't behind, so a gap in the sound changes nothing.
  The read proxy is the tuner itself: the server reads the provider, writes
  the buffer, and players and the transcoder read the buffer, so neither ever
  sees an address.
- **HLS in fragmented MP4** is made into MPEG-TS as it's read (`hls::fmp4`,
  from Pley's), so the pause buffer, players, recordings and the transcoder
  get what other channels give them.
  - **What's read:** H.264 and HEVC, with AAC, AC-3 or E-AC-3, the sound with
    the picture or in a playlist of its own. A sound track in another codec is
    left out. In a playlist of its own, it's treated as sound that doesn't come.
  - **What's refused,** and the log says why: encrypted channels, and video in
    another codec (AV1, VP9, or Dolby Vision without a picture for other
    players). When a channel offers several versions, the best whose codecs
    can be read is taken, before one with a higher bitrate that can't. MP3 and
    DTS count as read, since MPEG-TS channels are in them too, but in
    fragmented MP4 they're left out.
  - **Initialization sections** (`#EXT-X-MAP`) are read again when their address
    changes and after each `#EXT-X-DISCONTINUITY`, so a channel may change its
    size or sound partway. An MPEG-TS channel may have them too, holding its
    tables.
  - **Byte ranges** (`#EXT-X-BYTERANGE`) are asked for as such, after a
    redirect to another host too. Where the
    server sends the whole file instead, the part is cut from it, if the file
    is within a segment's limit.
  - **Addresses** in a playlist, whichever tag they're in, are checked and
    counted against the provider's limit as a segment's are. A segment is at
    most 64 MiB (2 MiB of separate sound) and an initialization section 1 MiB.
- **One clock** (`live_api::times`). As it's written to the pause buffer, the
  stream's times (PTS, DTS and the program clock) are moved to follow on
  wherever the provider's start again, so direct play, recordings and the
  transcoder all read one clock. Left alone, they froze a player and gave a
  recording the wrong length, as FFmpeg takes a step back for the times' wrap,
  26 hours on. Up to the first break the bytes stay as they came.
  - **A break** is a step back of 10 s or more, or one forward of a minute or
    more. The first stream past it starts a frame after the latest time before
    it, and the others stay as far from that one as they are. Another feed
    always follows on that way.
  - **Not a break:** the times' own wrap at 33 bits; a smaller step back, as when
    a new connection sends a few seconds again; and a smaller step forward,
    where segments didn't come. The picture may skip those before its sound
    does, so moving one alone would part them.
  - **The picture and the sound** may meet a break a moment apart, or be on
    clocks of their own, so each stream has its own offset. The first past a
    break sets a new one, and the others take it once their times are near.
    They stay as far apart as the provider has them. Subtitles, seldom sent,
    may stay on the clock from before a break long after it, so a stream goes
    by the newest clock it's near, and never back to an older one.
  - **One wrong time**, damaged on the way, moves nothing after it: a stream
    goes by a time far from the rest once its next is near it too.
  - **What isn't MPEG-TS**, such as a radio channel's MP3, stays as it is. Four
    packets in a row tell.
  - **Lining up separate sound** (above) comes before this, by the times each
    playlist gives.
- **Choosing a feed.** A running tuner of the channel first. Then, among
  the channel's feeds whose provider is open: online before offline, a
  connection free before none, the quality nearest at or under the
  device's screen and what its network carries (then larger ones; a feed
  that doesn't say comes between), the providers' order, the provider's
  own order. What the network carries is the network's memory away from
  home ([playback.md](playback.md#automatic); at home, none), or what a
  Jellyfin app says it streams at most (`MaxStreamingBitrate`): a feed's
  lines are those of the fixed qualities whose bitrate it carries (2 Mbps
  480p, 4 Mbps 720p, 8 Mbps 1080p, 15 Mbps 2160p), 480 below all of them.
  A viewer joining a tuner already running keeps its feed; its HLS is
  sized to it (below).
- **Failing over.** A feed the provider refuses (no connection free, a
  refused account, not there) gives way at once. Not there is a `404` or
  `410`, or what an HDHomeRun answers for a channel it hasn't or can't
  receive (`X-HDHomeRun-Error` 801 and 807; no tuner free is 805): with no
  other feed the channel is offline at once, and marked so if the feed never
  played. Two of those may be a moment's: a playlist not there yet (a `404`
  at an HLS address, or at the picture's own playlist, which some providers
  make only once the channel is asked for), and a feed that played before
  then. Another feed is tried at once here too; with none, the same feed is
  asked again 5 times, over 12 s in all, before the channel is offline. A
  viewer whose wait for the first bytes (15 s, below) ends meanwhile, as a
  provider may be slow to answer, hears the channel is offline, and the
  asking ends with the last who waits for it. A playlist passed over for a feed that plays isn't marked offline, as being
  asked once may be what makes it. One that breaks, ends or sends nothing for
  15 s is connected again, 5 times at most with a wait
  doubling from 0.5 s, counted afresh after 4 MiB came; then the next feed
  not left before whose provider has a connection free (its own counted free).
  It's written on in the same buffer, positions going on from the last
  feed's, so viewers keep their place. Once none is, a feed left is
  moved to again, only where another still played 10 minutes after, so
  feeds that don't last can't take turns without end. Players see `failing_over` in their
  state meanwhile. When no feed is left the channel is offline and its
  sessions end (`offline`).
- **An HLS feed connected again** goes on from the segment after the last
  one that came, so nothing is played twice (`live_api::Place`, kept by the
  tuner and given to each `tune`). When the playlist has moved past that
  segment, or numbers its segments afresh, it joins two segments behind the
  last, as a first connection does. Of those it finds there, the ones that
  hold what one of the last 8 segments did came before under another number
  or address, and aren't sent again: of those above 192 KiB, the size and 64
  KiB at the start, middle and end are compared. A connection that brings a
  new segment counts as having worked, however few bytes it is; those listed
  when a playlist is joined again may have come before all the same, made
  anew for the connection, and count only by the 4 MiB. A connection whose
  playlist still stands where it did brings nothing and counts as failed, so
  the channel moves on after 5. A segment that doesn't come, or comes empty,
  breaks the connection and is asked for again on the next, whose playlist
  may give it another address. It's then passed over, with any others that
  don't come, once one after them does. A provider that lists its newest
  segment before it can be read is asked for it as the playlist is read, for
  two segments' length (at least 4 s), once anything has come of the feed.
- **Which segments are new** when a playlist is read again
  (`hls::numbering`) is what their numbers say: the first one's is
  `#EXT-X-MEDIA-SEQUENCE`, or 0 without it ([RFC
  8216](https://www.rfc-editor.org/rfc/rfc8216), 4.3.3.2), and the next to
  ask for is the lowest above the last that came (6.3.5). A provider that
  takes segments off the start must move the number on by as many (6.2.2);
  once one has, only its numbers are read. Some send no number, or always
  the same. The standard has a client check that each segment keeps its
  address under its number, and stop if it doesn't (6.3.4). Bosh plays on:
  while the number stands still, the addresses the two playlists share say
  how far it moved, from one connection to the next too, compared whole,
  else without their query, else by their last part, as a token may change
  at every read. An address listed twice on purpose plays twice. When a
  playlist without a number, or whose number was wrong before, shares none,
  its segments are new if some address held from one read to the next:
  they're read as far back as the ones that came can be told by what they
  held (8 at most), and those left out. If none held, or one read turned out
  to be a new one of a segment that came, addresses may be made anew at
  every read, and only the numbers are followed until one holds again. A
  playlist of one segment whose number never changes isn't followed: it
  gives way as one that stands still.
- **Feeds that don't play.** A feed tuned that gave nothing is offline
  (`live_feeds.unplayable_since`) until it plays, and its channel is when
  every feed is. Every 10 minutes, up to 8 of them whose provider has no
  tuner running are tuned for their first bytes; one that sends is online
  again. A lineup refresh leaves the mark alone.
- **The limit** is the administrator's, else the provider's own where it
  says (asked at most once a minute), else 1. While the provider can't be
  asked, the last limit it gave (else 1) is used, and it's asked again
  every 5 s in the background: a tune doesn't wait on it. **The reserve** is kept only
  from paired viewers and recordings, and only when the limit is more
  than 1; the stored value is used as it is (its default of 1 comes with
  pairings). A tuner no one watches, lingering, lets its connection go to
  anyone who needs it.
- **Recordings** have `Tuning::record`, the hook wave 3 builds on: a
  claim comes before every viewer, takes a local viewer's connection when
  none is free (its viewers end with `recording`, told the channel), and
  is never taken over.
- **No connection free** answers `409 no_connection_free`, its
  `details.connections` each connection the channel could use: the
  provider, its channel (null where the asker's profile doesn't see it;
  administrators see every one), a recording or not, its viewers (names and
  devices only to administrators and the viewer's own account, whether each
  is a small player, and whether its channel is still `starting`), how many
  people, `yours`, and
  `can_take_over`. Asking again with `take_over` takes it. Those ended
  get a `live_session_ended` event and their next report or read answers
  `410` with `reason: taken_over`, `by` and `channel`. One whose channel was
  still starting has no session: its `watch` answers the same `410`, its
  message saying who took it, and a Jellyfin app is told on its socket. So
  it is where a recording takes the connection (`recording`). A start on
  the taker's own device, given up for the one taking over, answers
  `replaced`. Every local viewer
  is in the home for now, so the taker is always named. `channel`, here and
  where a recording took the connection, goes by the channels the ended
  session's profile sees as it ends, as `details.connections` does: null
  for one it doesn't see, or where that can't be read.
- **Sessions.** A session lives while its stream is read or it reported
  in the last 20 s. Each read of its `stream.ts` counts apart, so a
  player that opens it twice as it starts and keeps either (an LG TV's)
  holds it while either is read. A session's raw streams end with it,
  whatever ends it (`replaced`, stopped, no longer allowed), rather than
  play on uncounted while anyone else watches the channel. A tuner with
  no session lingers 20 s; one whose last
  viewer stopped on purpose (`DELETE /live/sessions/{id}?on_purpose=true`)
  stops at once. Watching ends what played on the device (a film, or the
  last channel: `replaced`), and a film starting ends the device's
  channel. The last channel ends once the new one plays, so a change of
  channel that fails (offline, no connection free, no transcoder) leaves
  it playing; meanwhile its connection counts as free where only it
  holds it, and where that connection has to be let go for the new
  channel, it ends then. A channel the device asked for before, still
  starting, gives way by itself too, before the one that plays where the
  same provider holds both; one starting on another device, even the same
  person's, doesn't. It gives way to a film cast there after it as well
  ([casting.md](casting.md#live-tv)). Of two changes at once on a device,
  the one asked later stays, whichever plays first, and even once it was
  stopped (kept 5 minutes a device): the earlier is answered `410` with
  `reason: replaced`. A film on the device ends the same way,
  once the channel plays, so a channel that fails to start leaves the film
  playing; through the transcoder, as soon as the channel's tuner sends,
  before its HLS needs the slot the film's conversion holds (so a channel
  whose HLS then can't be made has ended it). Watching records the
  channel for Recently watched, and, once it has been watched a minute
  (up to the last its stream was read or its player said it played, so a
  player gone or a cast that never loaded isn't counted for the time it's
  kept; counted with each sweep, or as it ends), for the home's Watched
  most (`live_plays`: a count a channel a day, not whose, kept a week),
  for the channel its feed is in by then, should a merge have moved it.
- **How it's sent.** The raw MPEG-TS (`/live/streams/{key}/stream.ts`)
  when the device lists `ts` and plays the PMT's codecs (a viewer who finds
  the buffer empty waits until the PMT arrives, at most 15 s); else the transcoder's HLS
  (`…/index.m3u8`), live channels fed from the tuner's buffer, keeping as
  much as the buffer does. The channel's own is at the picture's own size
  and shared. A session whose screen or network (as a feed's lines are
  bounded, above), taken a rung down the ladder 480, 720, 1080, 1440,
  2160 (480 at least; over 2160 as it is), fits fewer lines than the picture reads a smaller channel of that
  many lines instead, shared by the sessions of that size and ended with
  the last of them. A session's state holds only what its channel came
  to hold since it was made (or made again), every reader of it told as
  it's made again. The picture's size is read from a live channel the
  tuner has already, and kept on the tuner till it moves to another feed
  (a failover, its own 1080p feed); before there's one, the first
  session's channel is made at its own size, and a later one waits for the
  picture, 5 s at most, while one is made or being made, then one whose
  screen fits the whole picture reads the channel's own where it's made,
  else that one, rather than another. A smaller channel the transcoder
  can't make (its slots all busy, found as it reads the input, and asked
  of the channel's status where that answer is lost) isn't made again for
  a minute: its sessions read the channel's own, made for them if need be,
  except for a player that asked for a smaller picture. A raw stream's
  session falling back to HLS is sized as it first reads it. A
  live channel being made when its request is canceled is ended once
  made, and a smaller one ends on the transcoder that made it, whether or
  not one is connected now. Where there's a transcoder, the HLS address
  comes too, as the raw stream's fallback.
  With no transcoder, a device that can't play the raw stream is refused
  `not_playable`; where one of the PMT's codecs is what it lacks, the
  message names it ("the channel's E-AC-3 sound"), and `details` gives
  `video` and `audio`, by FFmpeg's names, null for what it plays. HLS the
  transcoder can't make is refused `unavailable`, as a play's stream it
  can't make is; `offline` where the tuner stopped meanwhile.
  A device's audio codecs count here whatever their channels: a channel's
  AAC is copied whatever its channels, though a film's 5.1 AAC is
  converted for a device that decodes AAC in stereo only
  ([playback.md](playback.md#how-a-copy-plays)).
- **A smaller picture.** A player that can't decode the channel's picture
  as the transcoder makes it (a browser and 4K H.264) asks
  `POST /live/sessions/{id}/smaller`: where the HLS it reads is taller
  than 1080 lines (or than its screen and network fit, where that's
  fewer), its session's HLS, read again, comes from a smaller live
  channel of at most that many lines, made from the same buffer when
  first read and shared by the sessions of that size, while every other
  viewer keeps theirs; asked again, it answers `true` still. It answers
  `{ smaller: false }` where the picture it reads isn't known to be
  taller (no transcoder, a radio channel, a channel made for a 1080-line
  screen). The smaller channel ends with the last session reading it,
  and with the tuner.
  - **The channel's own 1080p feed first.** Where the session is the only
    one on its tuner (no other viewer, no recording), the channel has a
    feed whose name says 1080p (FHD), and that feed's provider has a
    connection free (the tuner's own counts as free, as it's let go),
    the tuner moves to that feed, written on in the same buffer as a
    failover is, and the tuner's HLS is made again from it at the next
    read. The picture then comes from the source and the transcoder does
    far less. Quality is read only from feed names, so a mislabeled feed
    may still need the smaller picture. Not moved within the first bytes'
    wait (15 s), the smaller channel is made as above. A tuner others
    share keeps its feed: their picture isn't changed for one player.
  - **What's held.** A live channel made for the session after it asked
    holds only what came since: its state's `held_ms` is no more than
    that, so its player's bar doesn't offer a pause buffer it can't
    reach.
- **The pause buffer** is on disk in `cache/live/<tuner>`, files of 2 to
  8 s cut at keyframes, bounded by time (`buffer_minutes`, 1 to 60,
  default 5) and by size (`buffer_megabytes`, 64 to 65,536, default
  4,096), the oldest going first. A tuner's size is also held to a quarter
  of the space free where the cache is when it starts, less what the
  buffers running may still take (64 MB at least), so a small disk isn't
  filled; where that can't be read, the setting alone. What a running
  buffer may still take is up to its size, or, once it has held 30 s, up
  to what its time lets it reach at half again the rate its feed came at
  (up to its last write, and leaving out each gap of more than 14 s
  between its writes, so a feed that stalls, or stalled while what it
  holds came, doesn't seem slower), where that's less. Tuners start one at a time, so two asked at once
  count each other's. `stream.ts?behind_ms=` starts at the
  keyframe at or before that far back, tables first: pausing a raw stream
  is closing it and opening it again from where it was. A reader whose
  place went starts again from the oldest keyframe held.
- **Activity** lists live sessions in Now playing with their channel
  (`work.kind` is `live`, its title the program on now, `channel` beside
  it) and counts them in its totals; Stop with a message ends one with
  `reason: stopped`, `stopped_by` and `message`. The program on each
  channel is held until it ends or the next starts, a minute at most, and
  forgotten when the channels are rebuilt or a guide is read.
- **Streams.** A live session counts toward its profile's streams limit
  with its plays (accounts.md#limits): watching over it answers `429
  limit_reached` (`details.limit`: `streams`, `sessions` those holding
  it), as a play does, and a Jellyfin app is told on its socket. A play
  counts the profile's live sessions the same way. What a new one ends
  doesn't count: the channel or film on its device, and the session it
  replaces. Playback and tuning count and start in one shared count, so
  a film and a channel started at the same moment can't both get past
  the limit; a cast's channel is counted again there as it starts, but
  what it ends ([casting.md](casting.md#live-tv)).
- **Access taken away.** Every 10 s each session is checked against its
  profile's Live TV access and groups as they are now: one it may no
  longer watch ends (`not_allowed`), whether or not its player reports.
  Limits that can't be read leave sessions playing.
- **Signed out.** A session ends with the sign-in that watches
  ([accounts.md](accounts.md#what-ends-with-a-sign-in)), as when its viewer
  leaves (`left`): its raw stream stops, and the tuner with it when nobody
  else watches.
- **Starting.** Buffers a stop left behind in `cache/live/` are taken away
  in the background, so the server doesn't wait on them to start.

## Recordings

- **Rules**: one program, every episode of a series, new episodes only, a
  movie when it airs; with padding before and after, and how many to keep
  (all, the latest *n*, or each until the rule's profile has watched it).
  A series rule skips an episode already in the library (as a file or an
  earlier recording); a new-only rule records what the guide marks new.
- **Whose**: a rule belongs to the profile that made it, which picks its
  library. A member sees and changes only their own profile's rules and
  recordings; another's appears to them only as "another recording" when
  it is the reason for a conflict. Administrators see and change
  everyone's. Each rule and recording carries its profile's name
  (`profile_name`), so whose it is shows without an administration read;
  a member is only ever given their own.
- **Where**: recordings are written to the recordings folder (Settings →
  Live TV, beside the pause buffer), then imported into the rule's
  library as a copy.
- A rule wants works in automation ([automation.md](automation.md#wants)):
  the same work can be wanted by two rules, or from phase 7 by a rule and
  someone's request, and the first copy to arrive meets them all.
- A recording uses whichever feed of the channel has a connection free, by
  the order in [Tuning](#tuning), and moves to another feed if its own fails.
- A finished recording is imported as a copy of the program's work (an
  episode or a movie), so it sits beside downloaded copies and plays like
  them. Under consideration, its ad breaks would be marked
  ([playback.md](playback.md#ad-breaks)); channels can be marked ad-free,
  so their recordings aren't searched for breaks. A program matched to no work becomes a work of its own, with the
  guide's metadata.
- **Conflicts.** Each rule has a priority its owner or an administrator
  can set (default normal). When recordings need more connections than there are, the
  higher priority gets one; on a tie, the one that starts first keeps it.
  The other moves to another airing where the guide has one, else is marked
  as missed with the reason. Conflicts are worked out as soon as the guide
  shows them, and listed ahead of time in the schedule, so people can change
  a priority or a rule before it happens.

### As built: recordings

In `crates/live/src/recordings` and `crates/live/src/matching.rs`, with
the routes in `crates/api/src/live_recordings.rs`.

- **Matching.** After each guide refresh, its programs not yet matched are
  looked up in the catalog (`Catalog::find_work`): by the guide's ids, then
  by title (or original title or alias) and year within one, an
  identified work first, and for an episode by its numbers, its air date or
  its title under the show found. A program is matched once, and again
  only when its title, subtitle, numbers or year change. Nothing is made
  for a program that matches nothing until a rule records it: then its
  want makes the work from the guide's metadata (an episode under its show,
  made too if missing), which the metadata matcher may identify later.
- **Rules** (`/live/rules`): made from an airing (channel and start) into
  one of the profile's libraries (a shows library for episodes, a movies
  library for movies); kinds `program`, `series`, `new`, `movie`; padding
  0 to 3 hours each side; keep `all`, `latest` (1 to 1,000) or `watched`;
  priority `lowest` to `highest`, `normal` by default; a series on one
  channel or on any. A series is the guide's series id where it has one,
  else the title. At most 1,000 rules a profile, and one a program or
  series, kept by the database: one program or movie by its program key,
  whatever its kind and airing; a series, or its new episodes, by its
  series id or title, on any channel or on one (two rules). A second is
  refused (`liveTv.invalid.ruleExists`), as is a change onto another,
  unless the profile's one-program rule has nothing left to record (it
  recorded the program, or its recording was deleted or taken off): then
  that rule takes up the airing asked for, a repeat, with the library,
  padding, keeping and priority asked for, and is the one answered. What
  it finished before then (`live_rules.picked_up`) no longer keeps it
  from recording the program. A movie rule isn't taken up: a movie the
  library has isn't recorded again. Rules brought by moving in never take
  one up. A
  series rule made from an airing with the guide's series id and one made
  from an airing without one are two, though both record the airings
  matched by title.
  A change (`PATCH`) keeps what it doesn't send, as saved at that moment,
  and the client sends only what the person changed, `keep` with
  `keep_latest`: two people changing different things both keep theirs, and
  of two changing the same thing the later one stays.
  A rule whose library was removed stays, records nothing, and says why
  with `reason: library_gone` until it's given another library. The Rules
  list says so, and its dialog shows none chosen, and asks for one before it
  saves any other change. A rule says whether it records a `movie`, whether
  or not its library is there, so only libraries it can go into are offered.
- **Wants**, the minimal form of [automation.md](automation.md#wants):
  each scheduled recording wants its work, with the rule as its reason. A
  copy arriving meets every want of the work (from a recording or a scan);
  a recording missed or failed marks its want missed; a canceled one drops
  it. A wanted work joins its library only once its copy arrives, so
  listings never show works with nothing to play. Radarr, Sonarr and
  requests are left out.
- **The schedule** (`/live/schedule`, at most 15 days at a time) is worked
  out when a rule changes, as a library is removed, after each guide
  refresh, and every 5 minutes.
  Where it can't be (the database busy), what changed is kept all the same,
  and it's tried again at once, then every 10 seconds. A rule added or
  changed, and a recording stopped, answers from what its own write knows,
  so once it's saved it never answers with an error, and the schedule is
  worked out at once.
  Each rule's airings in the guide ahead are its candidates (the airing it
  was made from first); a program already recorded, canceled, or (for a
  series or movie) already in the library is skipped. Two rules recording
  the same work into the same library share one recording: the second
  `shares` the first and gets its copy. A program the library gets
  meanwhile comes off the schedule. Recordings are placed in order: those under way first,
  then by priority, start, and the rule's age. A recording fits when every
  provider can still give each channel recording at once a connection
  (recordings on one channel share it); a recording under way that has
  none now (its feeds went, or its provider's limit fell) keeps its place
  but takes none, so it never keeps another provider's recording out; one
  only on channels none of whose feeds played when last tuned is placed
  after the rest, whatever its priority; one that doesn't fit moves to its
  next airing that does (`moved_from`), else is a `conflict` with the
  recordings it lost to. A member sees another's recording in a conflict
  only as "another recording", with no title or channel.
  - For a conflict the first eligible airing's earliest failed assignment
    gives `shortage.at` including padding. The connections reachable by
    reassigning channels give `available`. Their holders and the unmatched
    channel give `required`. Only recordings on those channels at that
    instant are blockers. Older schedules may only list recording IDs.
  - The detail response can include `priority_preview`. Simulate a one-step
    raise for the entire rule against the last plan, including alternative
    airings, sharing and recordings already running. Return whether this
    program would record, the newly displaced titles the caller can see
    and only a count for the rest. A preview reserves nothing.
- **States**: `scheduled`, `conflict`, `recording`, `recorded`, `missed`,
  `failed`, `canceled` and `deleted`, with a `reason` for the conflict,
  miss or failure: `conflict` (another recording took its connection),
  `no_feed` (the channel has no feed to record from: every one gone, or
  its account lapsed or lineup came back empty; where none plays, those
  that only didn't play count, as a recording tries them again when its
  airing comes),
  `not_started`,
  `no_connection`, `offline`, `channel_gone`, `folder` (the recordings folder can't be
  written), `no_data`, `import`, `stopped` (deleted while it recorded). Ended recordings older than 30
  days, and their met or missed wants, are forgotten.
- **Recording** claims a connection with `Tuning::record`, which comes
  first and is never taken over, and fails over between the channel's
  feeds. When every feed fails it retries each minute until the end,
  marking the recording `incomplete`; a server stopping pauses it and
  takes it up at the next start. The file is written to
  `<folder>/.partial/<id>.ts`. Its times run on
  ([one clock](#as-built-tuning)) from one tuner to the next too, and from the
  end of what it holds when it's taken up again. What was missed
  meanwhile is left out, so its length is that of what was recorded.
- **The recordings folder** is `recordings_folder` in Live TV's settings
  (`/live/settings`): an absolute path, made if missing; empty for the
  default, `recordings/` in the data folder.
- **Works that go.** When the catalog merges a recording's work into
  another, the recording follows it, by its copy or its want, which the
  merge moved; when it prunes one, the recording's work is cleared. The
  database does it as the work goes (`live_recordings_work_goes`).
- **Import.** A finished file moves to
  `<folder>/<library>/<Show>/Season NN/<Show> - SxxEyy - <subtitle>.ts`
  (or `<Movie (Year)>/<Movie (Year)>.ts`), `<folder>/<library>` becomes a
  location of the library, and the file is added as a `recorded` copy of
  the work that scans keep (`work_by_owner`), in the same transaction
  that writes the recording `recorded`, and only while it's still
  `recording`: one deleted meanwhile stays canceled, and its file and
  copy go, unless another recording shares it: then that one is recorded
  with them. A work the import made for it (its own having gone) goes
  too, with its want, where nothing else keeps it. It is then probed and the
  library's metadata matched, as a scan's new files are. A file that
  can't be imported stays in `.partial`, the recording `failed` with
  `reason: import`, until it's deleted.
- **Keep** runs after each import and every 5 minutes: `latest` deletes
  the rule's oldest recordings past *n*; `watched` deletes those the rule's
  profile has watched. Deleting a recording (`DELETE
  /live/recordings/{id}?ended=true`) removes its copy and its file in the
  recordings folder, with the last recording sharing them (counted in the
  same write as the delete, so two deleted at once leave neither).
- **Stopping.** `DELETE /live/recordings/{id}` alone takes one scheduled off
  the schedule, not to be scheduled again, and stops one that records,
  dropping what it wrote. A rule for one program or movie goes with it, in
  the same write: both go, or neither. The answer has the `rule` that went,
  for a client's Undo to make again (null where none did). Sent
  again, it changes nothing, and answers none. It never touches one that has ended: `422
  invalid`, with `details.reason: recording_ended`. A recording has ended
  once its task has finished recording, before its file is imported, and the
  check and the stop are one step, so one that ends as its stop comes is
  either stopped or kept whole. One sharing another ends with it, or when
  its own time is over. A client asks for `ended=true` only to
  delete what was recorded, which leaves the rule. One stopped while it records is `canceled` at
  once, but is still stopping until its task
  lets go: meanwhile it holds its connection in the schedule (nothing
  shares it), keeps its row when its rule goes or is replaced, and can't
  be put back (`stillStopping`, with `details.reason: still_stopping`, so
  a client may ask again in a moment); one being deleted can't be put back
  either (`404`).
- **Access.** Every route needs Live TV's `watch` and `record` in the
  profile's limits (`live_tv.record`), except an administrator's; a rule
  needs a library and channel the profile sees. A profile that loses
  `record` keeps its rules, but they schedule nothing.
- **Events**: `recording_changed` (a recording's id and state) and
  `schedule_changed`, to the recording's profile and administrators.
- **Jellyfin's apps** record through timers and series timers, and list
  finished recordings as their works ([jellyfin.md](jellyfin.md#recordings-and-timers-as-built)).
- **Not yet**: a main profile managing its other profiles' rules; recordings
  in Activity; the wanted list and calendar of automation.md; ad breaks.

## Live TV through sources

A source server can share Live TV with a pairing, as a media type
([federation.md](federation.md#what-is-shared)).

- **What it shares**: its channels (not its providers), each with its guide
  channel, name (cleaned of its region, with the region beside it), logo, group, the qualities it has, and its programs for
  the days ahead. The source server sends programs itself; it never sends a
  provider's address, a guide's address or any credential.
- **Which channels**: all, or chosen groups, set by the source server's
  administrator. Hidden channels are never shared.
- **On the home server**, each shared channel is a feed from a provider of
  kind `server`, and is merged into the home server's channels like any
  other feed. A channel only the source server has becomes a channel of its
  own.
- **Watching**: the home server asks for a live grant (`POST
  /federation/v1/live/grants` with the channel and the quality). The source
  server applies [Connections](#connections) and answers with a short-lived
  stream address, or `429 limited` when the pairing may take none
  ([federation.md](federation.md#errors)). The stream is the source server's
  own tuner, so the provider sees one connection from the source server,
  never the home server.
- **Free connections**: after a `live` event, the home server asks the
  source server (`GET /federation/v1/live/channels`) which channels a new
  tuner is possible for now, so it can choose a feed before trying.
- **The home server's allowance.** The home server uses only what the
  source server gives the pairing (its limit, after the source's reserve
  and its own people). It keeps no reserve of its own on a source's
  channels: its people share the allowance, first to tune first, and a
  home server that needs certainty for some channels adds a provider of its
  own.
- **Recordings** through a source are paired recordings: the home server
  asks for a grant as for watching, and records on its own side.

## Testing

- Each provider passes `live_api`'s conformance suite
  ([integrations.md](integrations.md#testing)) against a local fake of its
  service: an M3U and XMLTV server, an Xtream API, and an HDHomeRun, whose
  network API is small (`discover.json`, `lineup.json`, stream addresses,
  tuner status).
- **HDHomeRun** will also be tested before each release against Threadfin,
  which presents an IPTV playlist as an HDHomeRun on the network (not done yet). Real
  tuners are checked by the people who have them, and the docs say so.
- Recordings, conflicts and taking connections over are tested with the
  fakes, with time sped up.

## Limits

- Lineups up to 50,000 feeds a provider, 5,000 groups; listings paged
  ([A large lineup](#a-large-lineup)).
- A provider's playlist at most 64 MiB, a guide at most 512 MiB unpacked.
- Names, groups and program text trimmed to set lengths; a web address a
  provider lists (a channel's, a logo's, or a guide's a playlist names)
  at most 4,096 bytes, and an
  XMLTV guide's pictures' at most 2,048, or it isn't kept; logos and program
  pictures fetched, checked and served only as JPEG, PNG, WebP or GIF.
- A source server's shared programs bounded as its channel list is: at most
  14 days, and at most 200 programs a channel a day.

## Open questions

None open. Answered:

1. **How long a tuner outlives its readers**: 20 seconds after the last
   read or report, and at once when its last viewer leaves on purpose
   ([Connections](#connections)). The web player's reopening takes a
   second or two and reports first; the design's channel up and down, and
   "No connection free" with Try again, need a channel left on purpose to
   free its connection at once (2026-11-27, with Live TV's design).
