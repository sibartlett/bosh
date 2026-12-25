# Integrations

Status: **draft**. Expect changes. Built so far, in `crates/integrations`:
the `Integration` and `Connection` traits, the registry, settings and
secrets, health and its check, budgets, `OutsideClient` and `Locator`; the
first role crate, `sources-api`, with the `local` integration
(`crates/sources-local`); `metadata-api` with the `tmdb` integration
(`crates/metadata-tmdb`); `live-api` with the `m3u`, `xtream`,
`hdhomerun`, `xmltv` and `schedulesdirect` integrations (`crates/live-*`,
`crates/schedulesdirect`), and `OutsideClient::stream` for answers read as
they come; `automation-api` with the `radarr` and `sonarr` integrations
(`crates/radarr`, `crates/sonarr`, sharing `crates/servarr`); the `smtp`,
`ntfy` and `discord` integrations (`crates/smtp`, `crates/notifications`),
whose role has no crate; "Test" for a connection not yet saved
(`Connections::test`); and for administrators, adding, listing, changing
and removing connections in the API. The other roles' traits and the read
proxy come with the first integrations that use them.
Meets GEN-5 in the [overview](overview.md#general-gen).

Everything the server reads from or drives outside itself is an
*integration*: file sources, Live TV providers, guides, download clients,
indexers, metadata providers, Radarr and Sonarr, subtitle providers and
notifiers. They differ in what they do, so each kind
of work is a *role* with traits of its own. What they have in common
(settings and secrets, testing, health, request budgets, outside requests)
is one shared layer, specified here, so each integration implements only its
roles.

Contents: [Terms](#terms) · [Roles](#roles) · [The traits](#the-traits) ·
[One connection, several roles](#one-connection-several-roles) ·
[Pairings are connections too](#pairings-are-connections-too) ·
[Settings and secrets](#settings-and-secrets) · [Health](#health) ·
[Budgets](#budgets) · [Outside requests](#outside-requests) ·
[Locators and the read proxy](#locators-and-the-read-proxy) ·
[Crates](#crates) · [Testing](#testing) ·
[Integrations outside the core](#integrations-outside-the-core) ·
[Open questions](#open-questions)

## Terms

| Term | Meaning |
|---|---|
| Integration | The code for one kind of outside thing: `local`, `xtream`, `debrid.real_debrid`, `server`, `tmdb` |
| Connection | One configured use of an integration: these settings, these secrets. The NAS's folder, the Xtream subscription, the pairing with Alice's server |
| Role | One kind of work a connection does, with its own traits (but for `Notifier`): `Source`, `LiveProvider`, `GuideSource`, `DownloadClient`, `Indexer`, `MetadataProvider`, `Fulfiller`, `SubtitleProvider`, `Notifier` |

A *source backend* ([sources.md](sources.md)) is an integration with the
`Source` role, and a Live TV *provider* ([live.md](live.md#providers)) one
with the `LiveProvider` role.

## Roles

| Role | Does | Spec |
|---|---|---|
| `Source` | Lists files, finds changes, reads ranges, says how others can read a file; writes where it can | [sources.md](sources.md) |
| `LiveProvider` | Lists feeds, reports connections, tunes a feed | [live.md](live.md#providers) |
| `GuideSource` | Lists guide channels, gives programs for a window of time | [live.md](live.md#providers) |
| `DownloadClient` | Takes a release, reports progress, says where the result is | [automation.md](automation.md#under-consideration), if built-in downloads are taken on |
| `Indexer` | Searches for releases, reads RSS | [automation.md](automation.md#under-consideration), if built-in downloads are taken on |
| `MetadataProvider` | Searches for works, fetches their metadata and artwork | [scanning.md](scanning.md#providers), [catalog.md](catalog.md#metadata) |
| `Fulfiller` | Takes a wanted work and gets it by its own means, reporting progress until a file arrives (phase 7) | [automation.md](automation.md#phase-7-requests-through-radarr-and-sonarr) |
| `SubtitleProvider` | Searches subtitles by a file's fingerprint, a work's ids and languages, and fetches them (phase 1e) | [playback.md](playback.md#subtitles) |
| `Notifier` | Sends a notification to a target: an email address, an ntfy topic, a Discord webhook. Has no traits: each integration's sender is used directly | [notifications.md](notifications.md#the-notifier-role) |

A role's traits say only how to talk to the outside thing. The rules above
it stay in the part that owns them: which copy plays (`playback`), who gets a
Live TV connection (`live`), which release to take (`automation`).

## The traits

```rust
/// A kind of integration.
#[async_trait]
pub trait Integration: Send + Sync + 'static {
    /// "local", "xtream", "debrid.real_debrid", "server", "tmdb"…
    fn id(&self) -> &'static str;
    /// The roles its connections can take.
    fn roles(&self) -> &'static [Role];
    /// Its settings as JSON Schema, with secrets marked. Each `title` and
    /// `description` is a key of the server's catalogs, never words: the
    /// API words them in the request's language as it serves the schema
    /// (`GET /integrations`, `settings_schema`). The web app writes each
    /// integration's form itself rather than drawing it from this.
    fn config_schema(&self) -> schemars::Schema;
    /// Checks the settings and connects, without saving: also the "Test"
    /// button. The answer says what was found ("1,240 channels, 3
    /// connections, expires 2027-03-01").
    async fn open(&self, ctx: ConnectionContext, config: Config, secrets: Secrets)
        -> Result<Opened>;
}

pub struct Opened {
    pub connection: Arc<dyn Connection>,
    pub summary: Summary,          // what "Test" shows
}

/// One configured connection, and the roles it has.
#[async_trait]
pub trait Connection: Send + Sync {
    async fn health(&self) -> Health;

    /// What it does for `role`, type-erased: each role's crate reads it
    /// with a typed accessor (`sources_api::source_of`), since those
    /// crates build on this one.
    fn role(&self, role: Role) -> Option<RoleHandle> { None }

    /// What its integration offers beyond its roles, for the API's own
    /// screens (Schedules Direct's lineups): read only through that
    /// integration's crate.
    fn controls(&self) -> Option<RoleHandle> { None }

    /// Called when settings change or the connection is removed.
    async fn close(&self) {}
}

/// What the server lends every connection.
pub struct ConnectionContext {
    pub http: OutsideClient,       // [Outside requests](#outside-requests)
    pub budget: Budget,            // [Budgets](#budgets)
    pub cache_dir: CacheDir,       // its own folder in the data folder's cache/
    pub log: Log,                  // secrets redacted
    pub language: LanguageTag,     // the server's, for what it shows people
}
```

- A connection takes only the roles the owner turned on for it, of the ones
  its integration offers. A role turned off returns `None`.
- Integrations are compiled in and register in one registry at start. Each
  is a [crate of its own](#crates), but for `ntfy` and `discord`. Those for
  Live TV, Radarr and Sonarr are behind Cargo features; the others built so
  far are in every build.

## One connection, several roles

One connection, one set of credentials, one budget, one health, whatever roles
it takes:

| Integration | Roles |
|---|---|
| `local` | `Source` (with writes) |
| `object` | `Source` (with writes) |
| `smb` | `Source` (with writes) |
| `server` (a pairing) | `Source`, `LiveProvider`, `GuideSource` |
| `debrid.*` | `Source`, `DownloadClient` |
| `m3u` | `LiveProvider` |
| `xtream` | `LiveProvider`, `GuideSource` |
| `hdhomerun` | `LiveProvider`, `GuideSource` |
| `xmltv` | `GuideSource` |
| `schedulesdirect` | `GuideSource` |
| `qbittorrent`, `transmission`, `sabnzbd`, `nzbget` | `DownloadClient` |
| `torznab`, `newznab`, `prowlarr` | `Indexer` |
| `tmdb`, `tvmaze`, `tvdb`, `fanart`, `musicbrainz`, `openlibrary`, `audnexus` | `MetadataProvider` |
| `radarr`, `sonarr` (phase 7) | `Fulfiller` |
| `smtp`, `ntfy`, `discord` | `Notifier` |

So a debrid connection's searches can't use up the requests its playback
needs, and an Xtream connection's guide refresh is counted against the same
limits as its tuning.

### Pairings are connections too

A pairing with another server ([federation.md](federation.md)) is more than
a connection: it is an agreement between two servers, made by invitation,
with keys on both sides and sharing chosen by the source server. But on the
home server, what a pairing gives is used like anything else from outside,
so each pairing appears there as a connection of the `server` integration,
with the roles its sharing allows: `Source` for shared libraries,
`LiveProvider` and `GuideSource` for shared Live TV. Its health, budget and
locators come from this layer, and its libraries and channels mix with the
rest.

- **People see pairings as pairings**: under Servers (your own servers and
  friends'), where they are invited, accepted, limited and ended, not among
  Live TV providers or library locations. A pairing's libraries and
  channels then show in Libraries and Live TV beside the others, marked with
  the server's name.
- **On the source server**, a pairing is not a connection: it uses nothing
  from outside. It appears under Sharing, as who the server shares with and
  what.

## Settings and secrets

- Settings are JSON, checked against the integration's schema.
- Secrets (keys, passwords, tokens, and anything else the schema marks) are
  stored apart, encrypted with `secret.key` ([ops.md](ops.md#keys)), as
  Pley keeps two-step secrets.
- Secrets are never returned by the API (an answer says only that one is
  set; a key an integration marks may show its last four characters, so
  people can tell which they set: TMDB's, and only one of 12 characters or
  more), never logged, never in an error people see, and never in an export.
  A backup holds them only encrypted, with `secret.key` in it only under a
  passphrase ([ops.md](ops.md#backups)). Editing a connection without
  sending a secret keeps the saved one.
- Changing a connection's settings opens it with them, as Test does. One
  that doesn't open is saved back as it was, and the answer says why at
  once: what was open with the old settings stays open, and one that
  wasn't opens again with them in the background, so the answer waits on
  one open, never two. Opens of one connection keep their order: one that
  started earlier (with settings since changed, perhaps) never overtakes
  one that started later; and an open still going when the connection
  closes or is removed stays closed. A health check's retry that fails
  decides nothing: it doesn't close what another open opened, nor hold
  back one still opening. A change that can't be put back leaves the
  connection closed and offline with what didn't open, as a start would.
- A connection says when it was last saved (`updated`); one saved back as it
  was wasn't saved since. `DELETE /connections/{id}?updated=` removes it only
  if nobody saved it since then and no library sends its requests to it, and
  otherwise answers `409`: a Test's leftover goes, never what somebody added.
- An address that carries credentials (an Xtream stream URL, a guide URL
  with a key in it) is a secret as a whole.
- A secret is a top-level setting of text that the schema marks
  `"writeOnly": true`. Sending one as `null` removes it.
- Each secret is sealed with XChaCha20-Poly1305, under a key derived from
  `secret.key` by HKDF-SHA256 for this purpose alone. It is bound to its
  connection and its name, so a sealed value moved elsewhere doesn't open.
  Secrets sealed with another `secret.key` don't open either: their
  connection shows offline (`secrets_unreadable`) until they're entered
  again.

### Mail server

Settings → Connections holds one SMTP connection. Account verification
and email notifications share it.
Neither depends on enabling the other. Changing notification preferences
never changes this connection.

- A confirmed administrator supplies the SMTP host, port, encryption,
  sender address, username and password. Require STARTTLS (default 587)
  or TLS from connection start (default 465), with certificate checks.
  Keep credentials in the shared secret store. Never fall back to clear text.
- **Test and save** checks the connection and sign-in before committing.
  A failed replacement leaves the old server working. Test a saved
  connection without returning its credentials or sending mail. Confirm
  disconnection, which stops future sends.
- Apply connection health, timeouts and budgets. Limit tests and sends
  per administrator and server, and sends per recipient,
  counting retries. Enforce one mailbox per address, reject header
  breaks, escape substitutions and use fixed templates. Return a safe
  failure category without provider replies or message contents.
  Local SMTP tests cover refusal and lost connections.

A confirmed administrator creates the connection with `POST /connections`
and `integration: "smtp"`. The settings are `host`, `port`, `encryption`
(`STARTTLS` or `TLS`), `from`, `username` and `password`. Both sign-in
fields are write-only. On `PATCH /connections/{id}`, omit settings to
test the saved connection. To replace it, supply all six fields again.
Bosh never sends the saved credentials to a replacement host.
`DELETE /connections/{id}` removes the settings and both secrets.
The connection takes no `name`: it's listed as "Mail server" in the
request's language. A second mail server, or one replaced meanwhile,
answers `409`. Past a test limit the answer is `429` with `Retry-After`.
Other failures are `422`, with why in `details.reason`.

A test signs in and checks for a reply to NOOP. Each test or delivery
waits up to five seconds for one of two connection slots. It then has 12
seconds to connect, sign in and name the recipient, and a delivery has 12
more to send the message. Connecting to each of the host's addresses gets
four seconds, so an address that never answers leaves time for the next.
In a rolling minute Bosh allows five administrator tests per account
and 12 in total, 20 send attempts per account and 60 in total, and
three attempts per recipient across accounts. The counters live in
memory and survive replacement. Scheduled health checks run separately.
Bosh reports a failure by category. The mail connection never retries.
A connection lost once submission starts can mean the server accepted the
message, so callers never send it again. [Notifications](notifications.md#errors)
are tried again only after a definite failure.

A failed lookup, connection, certificate or sign-in takes the connection
offline. A message or recipient the server refuses doesn't, as the server
works. A submission whose end is unknown leaves the health as it was.

#### The mail server from the environment

`BOSH_SMTP_HOST`, `BOSH_SMTP_FROM`, `BOSH_SMTP_USERNAME` and
`BOSH_SMTP_PASSWORD` (the last two, or their `_FILE`) set the mail server
in place of the one saved, as
[every setting from the environment](ops.md#settings-from-the-environment)
is. `BOSH_SMTP_ENCRYPTION` is
`starttls` or `tls`, and `BOSH_SMTP_PORT` its port: STARTTLS on 587 by
default, and either says the other where it's 465 or `tls`. Kubernetes
sets `BOSH_SMTP_PORT` itself, to an address (`tcp://…`), beside a service
called `bosh-smtp`: with nothing else set, that's ignored; otherwise the
start stops and says to set the port.

It's a connection like a saved one, with an id that's the same at every
start, opened, checked and tested alike. `GET /connections` marks it
`set_by: "environment"` and leaves out the one saved, and it can still be
tested. Bosh keeps its id, and nothing else of it, in the database, checked
at each start, so [email notifications](notifications.md#errors) go through
it. If the variables go and none is saved, emails still waiting are
dropped, as when one is disconnected.

## Health

```rust
pub enum Health {
    Online,
    Degraded { reason: Reason },   // slow, rate limited, the service account expiring soon
    Offline  { reason: Reason, since: DateTime },
}
```

- `Reason` is a stable key and values, never words and never text from
  the outside service shown as it is. The server sends both (`reason`,
  `reason_values`; an event carries them as `key` and `values`), and the
  client words them in the language it shows, as it does the facts an
  open finds (`tmdb.key` with `which`): clients decide by these keys (a
  key refused is said beside the key's field), so they're codes, as a
  remote control's are ([api.md](api.md#languages)). The web app words those
  any connection can give (`cant_connect`, `not_answering`,
  `secrets_unreadable`…) for any of them, saying what to do, where an
  integration hasn't words of its own for one. A key a client
  doesn't know yet it shows by its error's `message`, or as offline alone,
  never as it is.
- The server checks health on a schedule and when calls fail, and sends a
  change on the event stream. A connection that couldn't open is tried
  again at each check, and one waiting after a "slow down" shows as
  degraded at once. Administrators see every connection's health in
  one place, and with each library, Live TV and automation's settings.
- What each role does while its connection is offline is in its spec (copies
  shown unavailable, feeds skipped when tuning, downloads waiting).

## Budgets

Each connection has one budget, shared by its roles:

- **Rate**: requests per window, from the integration's defaults, the
  service's own headers where it sends them, and the owner's settings.
- **Concurrency**: requests or reads at once.
- **Priority**: *interactive* calls (playback, tuning, a person's search)
  go before *background* ones (scans, guide refreshes, automation's
  searches). Background calls wait while interactive ones need the room.
- **Back-off**: on `429`, `503` or the service's own "slow down", calls wait
  as `Retry-After` says, else with growing delays, and the connection shows
  as degraded meanwhile.

Live TV's connection limits aren't a budget: they are counted and shared
out by `live` ([live.md](live.md#connections)).

## Outside requests

Integrations make HTTP requests only through `OutsideClient`, which:

- times out (connect and whole request) and bounds every answer's size,
  per call. A call can also limit how long it waits for the
  [budget](#budgets), and fails unsent past that;
- sends a generic user agent, never the owner's name or address;
- follows redirects only to addresses the connection may reach: a connection
  set up with a public address can't be redirected to the local network
  or to the server itself; a connection set up with a local address (a
  tuner, a NAS) may reach the local network;
- redacts secrets from everything it logs.

When checking a connection's address, connecting to the mail server or
resolving a request (including a redirect), a failed or empty lookup
triggers one lookup of `example.com.` through the same system resolver.
One that takes more than three seconds starts the check beside it, and
both end within nine, inside the ten-second connect limit: a system whose
first DNS server is down asks the next one only after five. No request
goes to the check address. If it resolves, the reason is
`name_not_found`. If both fail, it's `dns_down` ([server health](ops.md#health)).
These keys reach connection tests, opening and health checks, including
the key check in setup. A server with no internet access can't look the
check name up either, so a local name that isn't found there is reported
as `dns_down`. A resolved but forbidden address, a connection timeout and
a certificate failure aren't lookup errors. A lookup's reason replaces
only `cant_connect`: an integration that knows more (a refused key) keeps
its own.

Which addresses a connection may reach is checked when a name is looked up
(only allowed addresses are kept) and for each address given as it is, the
first request's and every redirect's. *Public* means neither this computer,
the local network, nor an address set aside for something else (the
shared, link-local, documentation and similar ranges, and those inside
IPv6 forms of them). The connection's reach comes from the address its
integration says it was set up with. A system proxy isn't used, as it
would bypass these checks. Redirects are followed by the client itself, at
most five: one from https to plain http fails, and one to another origin
goes without the headers the call set (an API key in a header stays with
its own service).

For [notification destinations](notifications.md#security), only a
confirmed administrator can grant reach through the configured ntfy
origin. A profile supplies a topic and optional token. Discord uses
only its official webhook endpoint with public reach, and its public
gateway address for a [health check](notifications.md#the-notifier-role). Neither service
follows redirects, even for a test. For ntfy, Discord and email
notifications enforce the [service audience](notifications.md#the-notifier-role)
at setup, test and send time. SMTP stays in Settings → Connections
independently of notification availability. Connections starts ntfy
and Discord setup. Notifications owns their configuration afterward.

Integrations that don't speak HTTP (`local`, `smb`, HDHomeRun discovery)
use their own I/O, with the same bounds.

## Locators and the read proxy

Files and live streams are both read by others: the server, the
transcoder, a client. Both roles say how with one type:

```rust
pub enum Locator {
    Path(PathBuf),                                // a path this computer can open
    Url { url: Url, expires: Option<DateTime> },  // an address the reader may fetch itself
    Proxy,                                        // read through the server's read proxy
}
```

- The **read proxy** is an address the transcoder already trusts, with its
  token: loopback for the managed transcoder, the server's own address for
  one on another computer ([ops.md](ops.md#what-runs)). The server answers
  it from the role: a `Source`'s ranges, or a tuned live stream.
- A locator that holds a secret is always `Proxy` for the transcoder, so
  no credential appears in an FFmpeg command line, where every account on
  the computer can read it.
- A `Url` goes to a client only where the owner allowed direct links for
  that connection, and only when it holds nothing but a short-lived grant or
  presigned signature.

## Crates

| Crate | Holds |
|---|---|
| `integrations` | `Integration`, `Connection`, `ConnectionContext`, the registry, settings and secrets, health, budgets, `OutsideClient`, `Locator`; the read proxy (planned) |
| `sources-api`, `live-api`, `automation-api` (`Fulfiller`; `DownloadClient` and `Indexer` if built-in downloads are taken on), `metadata-api` (`MetadataProvider`; `SubtitleProvider`, planned) | Each role's traits and types, so integrations depend on them and not on the rules; `Notifier` has none. `live-api` also reads HLS for its providers, and for `live` reads MPEG-TS and matches a tuner's channel to a guide's |
| `servarr` | What Radarr's and Sonarr's v3 APIs share (settings, opening, health, root folders, quality profiles, the queue, history, commands), for their two integrations, and a fake of both for tests |
| `sources` (planned), `live`, `automation`, `metadata` | The rules above the roles: change cursors, the read cache, feed choice and connections, requests, matching; release choice if built-in downloads are taken on |
| one crate per integration | Its implementation. `ntfy` and `discord` are in `notifications` instead, beside its rules |

Crates are named from the integration's id, with `-` for `.` and `_`
(`debrid-real-debrid`).

An integration crate depends on `integrations` and the role crates it
implements, never on the parts with the rules. So a new integration can't
reach into the catalog, and the rules can change without touching it.
`ntfy` and `discord`, inside `notifications`, are the exception.

## Testing

- Each role has a conformance suite in its `-api` crate
  (`sources_api::conformance`, `live_api::conformance`…), run against every
  integration with that role, using recorded answers or a local fake of the
  service. `GuideSource`, `MetadataProvider` and `Notifier` have none: their
  integrations have tests of their own.
- `integrations` tests the shared layer: secrets never appear in API
  answers, logs or errors; budgets hold under load; redirects to forbidden
  addresses fail.
- An integration is done when it passes its roles' suites, and tests of its
  own for a role without one.

### Radarr and Sonarr

The `Fulfiller` role ([automation.md](automation.md#phase-7-requests-through-radarr-and-sonarr)),
in `automation_api::Fulfiller`, says only how to talk to the service; which
want asks for what, and what's unmonitored or taken out when, are
`automation`'s:

- **Settings**: the service's `address` (its URL base included, never a
  sign-in in it), its `api_key` (a secret, sent as `X-Api-Key`), and the
  `root_folder` and `quality_profile` titles are added in, each optional:
  without one, the first the service lists (the first folder it can
  reach). Opening reads the service's status (a key refused, or the other
  service's address, says so at once: another of the services built as
  they are, Radarr, Sonarr, Lidarr, Readarr, Prowlarr or Whisparr, by its
  name, `fulfiller.not_the_service` with `found`; anything else, or an
  answer that isn't the service's, without one,
  `fulfiller.not_as_the_service`) and looks for those chosen; "Test"
  shows what it found and what titles go into. One chosen that's gone (or,
  with none chosen, no folder it can reach) opens all the same, said in
  what "Test" shows, and the connection is degraded until it's back or
  another is chosen. The connection's address decides what it may reach,
  so one on the local network may.
- **What it does**: finds a title by the ids the catalog keeps (a movie by
  its TMDB id; a show by its TVDB id, or its TMDB id); adds one from the
  service's own look-up, monitoring the whole of it (a show's seasons but
  its specials, and its new seasons), its coming episodes, or only the
  seasons asked for, and searching for them if asked (Sonarr lists a new
  show's episodes only once it has read them, and then monitors them as
  the add said: so a show wanted for some episodes is added with none
  monitored, and they're monitored and searched for once listed: until
  then, monitoring them is unavailable, to try again); monitors
  and unmonitors a movie, a show, its seasons or its episodes; searches
  for them; takes a title out, its files always left where they are; lists
  its titles and a show's episodes; and reads the queue, the history since
  a time, and the searches running, for progress.
- **Progress** is a state, never the service's words: waiting,
  downloading with how much is done, importing, or failed with why
  (`download_failed`, `import_blocked`, `ignored`). Health is offline while
  the service can't be reached (`cant_connect`), refuses the key
  (`fulfiller.key_refused`) or answers that it's busy or failing (a 408, a
  429 or a 5xx: `fulfiller.failing`, except a proxy's 502 or 504, which is a
  service that can't be reached), and while something else answers
  (`fulfiller.not_as_the_service`). It's degraded while the root folder or
  quality profile chosen is gone, or the service reports
  errors of its own (`fulfiller.errors`, with their count).
- **Sonarr 3** adds a series only with a language profile: its first.
  Sonarr 4 has none.
- A show's series is changed whole, as Sonarr takes it: read, its
  monitoring set, and sent back with the rest as Sonarr gave it.

## Integrations outside the core

Later, the same roles can be offered to extensions
([overview](overview.md#extensions-ext)): as programs speaking a small HTTP
protocol that mirrors the role traits, adapted by a `remote` integration in
the core; or as WebAssembly components with only the network access they are
granted. The traits use no types that only make sense in one process, so
either can implement them unchanged.

## Open questions

None at the moment.
