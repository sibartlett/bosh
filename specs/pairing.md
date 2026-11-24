# Pairing

Status: **draft**. Expect changes; nothing here is implemented yet.
Meets SRC-2, and the pairing side of SRC-3 and SRC-5, in the
[overview](overview.md#sources-src).

How two servers come to trust each other and talk, with no central service
between them: each server's key, how servers connect (by key, over
[iroh](https://iroh.computer)), how an invitation becomes a pairing, how
servers reach each other through home routers, and how a pairing changes
and ends. What a pairing shares and how its files and channels are used is
in [federation.md](federation.md) and
[live.md](live.md#live-tv-through-sources); this page is the layer under
both.

Contents: [Terms](#terms) · [Server identity](#server-identity) ·
[Connections](#connections) · [Relays](#relays) ·
[Port mapping](#port-mapping) ·
[Invitations](#invitations) ·
[Pairing your own servers](#pairing-your-own-servers) ·
[Sharing back](#sharing-back) · [Events](#events) · [Grants](#grants) ·
[Players and sources](#players-and-sources) ·
[Changing a pairing](#changing-a-pairing) · [Ending](#ending) ·
[Versions](#versions) · [Source mode](#source-mode) · [Errors](#errors) ·
[Limits](#limits) · [Security](#security) ·
[Measuring the transport](#measuring-the-transport) ·
[Open questions](#open-questions)

## Terms

| Term | Meaning |
|---|---|
| Server key | A server's Ed25519 key pair, made at first start; the server's identity, and its iroh endpoint's key |
| Server id | The public key, written `srv_` and its base32: what pairings name a server by, and what a server is dialed by |
| Source server | The server that shares: it makes the invitation and answers requests |
| Home server | The server that uses what is shared: it accepts the invitation and makes requests |
| Relay | An iroh relay: a server that carries encrypted traffic between two servers that can't reach each other directly, and helps them try |
| Invitation | A single-use link the source server's administrator makes, carrying what the home server needs to pair |
| Pairing | The agreement that results: on the home server a connection of the `server` integration, under Servers; on the source server an entry under Sharing ([integrations.md](integrations.md#pairings-are-connections-too)) |
| Grant | A short-lived permission for one file or channel, made by the source server for a home server's playback |

A pairing goes one way: the source shares, the home uses. Two servers that
share with each other have two pairings, one each way, under the same two
keys.

## Server identity

- At first start the server makes its key pair, keeps the private key in
  the data folder (readable by the server's account only), and shows its
  server id under Settings → Server.
- The private key never leaves the server: not in an API answer, a log, or
  a support bundle. A **backup** includes it only encrypted with the
  backup's passphrase, so a server restored from backup keeps its pairings.
- A **fingerprint** for people: the server id's first 20 characters in
  five groups of four (`srv_4QZK 7M2D …`), for comparing by eye or over
  the phone.
- **A new key** (Settings → Server → New key, or after a suspected leak):
  the server signs the new public key with the old one and offers it to
  each paired server on its next connection, which takes it after checking
  that signature. A paired server that was unreachable while it happened
  takes it when it next connects, for 90 days; after that the old key is
  forgotten and the pairing must be made again.
- **A lost key** (a server rebuilt without its backup) is a new identity:
  its old pairings can't connect to it, and must be made again by
  invitation.

## Connections

Servers talk only over iroh: QUIC connections dialed by public key, which
try a direct path first, through home routers where they can, and fall back
to a relay.

- **One transport.** Every request between servers goes over iroh; there is
  no HTTPS path between servers beside it. Where UDP is blocked, iroh's
  relays carry the traffic over HTTPS on port 443, so a server reachable
  over HTTPS stays reachable through its own relay ([Relays](#relays)).
- **Who is who.** A connection proves both ends' keys before any request
  (QUIC's TLS 1.3, with the server keys as raw public keys). The server
  knows which pairing a connection belongs to from the key alone; requests
  carry no signatures, tokens or nonces of their own.
- **Ciphers**: a server without AES instructions puts ChaCha20 first
  and, when it's the one dialed, chooses by its own order; one with them
  follows the dialer's. So a connection uses ChaCha20 whenever either end
  lacks AES instructions, where AES would cost it two to three times the
  CPU ([measured](../bench-results/2026-11-23-iroh-round-2.md#which-cipher-is-used)).
- **Two protocols** (QUIC's ALPN):
  - `bosh/federation/1` is accepted only from keys of the server's
    pairings; any other key's connection is closed at once.
  - `bosh/pair/1` is accepted from any key, for `hello` and `pair`
    only ([Invitations](#invitations)), with tight limits.
- **Requests** keep HTTP's shape: each is an HTTP/1.1 exchange on a QUIC
  stream of its own, with the paths, methods, headers and status codes
  federation.md and live.md give, so the protocol reads like any HTTP API
  and its routes are the same router either way. Many requests share one
  connection; a large transfer doesn't hold up others.
- **Addresses.** A server's address for iroh is its server id, with the
  relays it uses and the direct addresses it knows (its local network,
  public and VPN addresses). Servers send their current ones whenever they
  connect, and iroh follows a change of path (a new public address, Wi-Fi
  to wired) without the connection dropping. Servers on the same local
  network also find each other by mDNS, which an administrator can turn
  off.
- **Lookup.** No lookup service is used by default: a paired server is
  dialed with the addresses and relays it last gave. n0's public lookup is
  used only with n0's relays, when the owner chooses them.
- **Private networks only**: a setting (Settings → Network, off by
  default) for servers that should reach each other only over the local
  network or a VPN such as Tailscale: the server then offers and dials
  only private and VPN addresses (RFC 1918 and RFC 4193 ranges,
  Tailscale's and other VPNs' ranges and interfaces), uses no relay, and
  learns no public address. It does this by binding iroh only to those
  addresses: iroh tells the other end every address it's bound to and
  moves to the fastest, so filtering the addresses it dials wouldn't hold
  ([measured](../bench-results/2026-11-24-iroh-tailscale.md#iroh-leaves-the-tailnet-when-it-can)).
  An invitation from such a server says so, and pairing fails with a
  plain message when the two share no such network.
  The setting says what a tailnet costs where WireGuard isn't in the
  kernel (below).
- **What each side sees.** Settings → Servers and Sharing show each
  pairing's path: direct (and over which network, naming Tailscale when
  it's Tailscale's 100.64.0.0/10 range or its `tailscale0` interface) or
  through which relay, with the round-trip time.
- **Over Tailscale**, servers on one tailnet, or with a machine shared
  into it from another, connect directly over their Tailscale addresses,
  as over any VPN. They still know each other by their own keys and
  pairing: being on the same tailnet grants nothing by itself.
  - With another way to the same server (the same local network), iroh
    takes the faster path and moves off the tailnet, even when it was
    dialed at its tailnet address.
  - Over the tailnet alone, each byte is encrypted twice: by iroh, and by
    WireGuard. On a NAS whose kernel has no WireGuard, such as a Synology
    on Linux 4.4, `tailscaled` does that in software too. The Synology then
    spends about two thirds of a core per 100 Mbps, where iroh alone costs
    a fifth, and carries fewer players than TLS would. That is enough
    for a home's upload, but heavy
    ([measured](../bench-results/2026-11-24-iroh-tailscale.md)).
- All of it is one crate, `federation-transport`, on the `iroh` crate
  (1.x, MIT or Apache-2.0). Nothing above that crate uses iroh's types, so
  the transport could be replaced without changing the protocol.

## Relays

Two servers behind ordinary home routers usually connect directly once
iroh has punched through; it needs a relay both can reach to arrange that,
and to carry the traffic when it fails (carrier-grade NAT, strict
firewalls). Relays see only encrypted traffic and which keys talk. Each
server chooses its relays (Settings → Network → Relays):

| Relay | When |
|---|---|
| **Its own** | A server with a public address (a port forward, or behind its reverse proxy, at `/relay` on its HTTPS address) runs iroh's relay itself, on by default once its address checks out. It admits its own pairings' keys only, and those its administrator adds |
| **A paired server's** | A source server with its own relay offers it to its home servers; a home server behind carrier-grade NAT uses it to be reached by that source and any other server the relay admits |
| **One the owner runs** | iroh's relay on a small VPS or anywhere public, added by address |
| **n0's public relays** | Run by n0, iroh's makers. Offered in setup with what it means ("n0 sees which servers connect, never what they send"), never on unless chosen |
| **None** | Direct addresses only: servers on the same network or VPN, or with a public address the other can reach over UDP |

- An invitation names the source's relays, so the home server can reach
  it whatever the home server has chosen; a home server whose own relays
  the source can't use connects through the source's.
- Traffic relayed through a server's own relay counts against its
  bandwidth; the relay limits each key's rate (200 Mbps by default, enough
  for two 4K remuxes; no limit for the keys of its `own` pairings), and its
  administrator sees what it carries for whom.
- **Relays are slower than direct paths**: every byte crosses the relay's
  own connection, and n0's public relays are rate limited against abuse,
  so they suit arranging connections and light use more than 4K evenings.
  A pairing that stays relayed says so under Servers, with what would make
  it direct, including [port mapping](#port-mapping) when it's off.
- **Address discovery**: a server learns its public address from its
  relays, over QUIC on their UDP port (a server's own relay uses the
  server's, UDP 2674, [ops.md](ops.md#ports); iroh's relay on its own
  uses 7842), which needs the relay to have a certificate. Without it,
  two servers behind routers that drop incoming UDP they didn't ask for,
  as nearly all home routers do, never go direct
  ([measured](../bench-results/2026-11-23-iroh-round-2.md#nats-and-blocked-udp)).
  So a server's own relay, and one the owner runs, need their UDP port
  reachable as well as their HTTPS address; behind a reverse proxy alone,
  a relay carries traffic but doesn't help pairings go direct, and
  Settings says so.

### Port mapping

A server can ask the home router to forward its UDP port to it (iroh's
port mapping, by UPnP, NAT-PMP or PCP), so other servers reach it
directly where punching through fails: a router that gives each
destination a new port, facing one that drops what it didn't ask for.
It doesn't help behind carrier-grade NAT, and ordinary home routers go
direct without it.

- **Off by default**, because it makes the server reachable from the
  internet without the owner setting that up; the server never opens a
  port on the router any other way ([remote.md](remote.md)).
- **Offered where it helps**: a pairing that stays relayed offers, under
  Servers, *Let Bosh ask your router to open its port*, saying what that
  means (other servers can reach this one directly; the port answers
  only paired servers and invitations, `bosh/pair/1`), and the manual
  way beside it: forward UDP 2674 to this server in the router.
- **Settings → Network → Port mapping** turns it on and off. The server
  shows whether the router accepted, and the public address it was
  given; turned off, it removes the mapping from the router.
- Never with **Private networks only**, which learns no public address.
- Changing it restarts the server's iroh endpoint; pairings reconnect on
  their own.
- **Connections stay open**: the home server keeps each pairing's
  connection up (it holds the [events](#events) request), so a new
  connection's first seconds through a relay, before iroh finds a direct
  path, never delay pressing Play.
- A pairing with no relay in common and no direct path shows as
  unreachable, saying what would fix it (a relay for one side, or a VPN).

## Invitations

A pairing starts on the source server, whose administrator decides what to
share:

1. **Making it**: under Sharing → Invite a server, the administrator
   chooses the pairing's kind (`own` or `friend`), what it shares (media
   types, libraries, Live TV; [federation.md](federation.md#what-is-shared)),
   its rights (`play`, `transcode`, `download`) and limits (streams at
   once, bandwidth, Live TV connections), and a note ("For Bob"). The
   server makes the invitation, single use, valid for 7 days (1 hour to 30
   days, the administrator's choice).
2. **The link** carries the source's server id, its relays and direct
   addresses, and a secret of 256 random bits:
   `https://bosh.invalid/pair#v1.<server id>.<relays>.<addresses>.<secret>`
   (the host part only makes it a link; everything is after `#`, which is
   never sent anywhere). It is also shown as a QR code. The administrator
   sends it by whatever they trust.
3. **Accepting it**: the home server's administrator pastes the link under
   Servers → Add a server. The home server dials the source by its server
   id on `bosh/pair/1` and calls `pair` with its name and a proof: an
   HMAC-SHA-256 of both server ids under the secret, so the secret itself
   never travels.
4. **The source checks** the invitation is unused and in time, and the
   proof; makes the pairing with the home server's key; marks the
   invitation used; and answers with its name and the pairing's terms.
5. **Who can't stand in**: the connection proves the source holds the key
   the link named, so a server in between can't pose as the source; and
   it lacks the secret, so it can't pose as the home server.
6. Both sides show the new pairing with the other's name and fingerprint,
   and connect on `bosh/federation/1` from then on. The home server
   reads what is shared ([federation.md](federation.md#what-is-shared))
   and its administrator chooses where each library goes.

- An invitation can be withdrawn until it is used. A used, expired or
  withdrawn invitation answers `invitation_invalid`, without saying which,
  and the source's administrator sees the attempt.
- 5 wrong proofs for one invitation withdraw it.
- `hello` on `bosh/pair/1` answers any key with the server's id,
  name, version and the protocol versions and features it speaks, so a
  link can be checked before pairing; nothing about its pairings.

## Pairing your own servers

For `own` pairings, where one person administers both servers, the home
server can make the invitation itself:

- Under Servers → Add a server → One of mine, the administrator enters the
  other server's web address. The home server opens that server's sign-in
  page (in a new tab), where the administrator signs in as an
  administrator there and confirms "Let *Home* use this server", choosing
  what it shares.
- The other server then makes an invitation and hands it back to the home
  server through the browser (an OAuth-style redirect with a one-time
  code, exchanged by the home server), and pairing goes on as above.
- Its defaults suit one owner: every media type shared, all rights, no
  limits but the source's own, and each server's relay offered to the
  other.

## Sharing back

Friends who share with each other have two pairings, one each way. The
second needs no new link:

- Once a pairing is made, the home server's administrator is offered
  "Share back with *Alice*?". Choosing what to share, rights and limits,
  as for an invitation, sends an offer over the existing connection
  (`POST /federation/v1/offers`); the keys are already trusted, so no
  secret or link is needed.
- The source's administrator accepts or declines it under Servers;
  accepted, it is a pairing the other way, under the same two keys, changed
  and ended on its own. Each server can already reach the other over the
  connection they share, so nothing more is needed to make it work.
- An offer lasts 7 days, and a declined one can't be sent again for a day.

## Events

The home server holds one request open on each source's connection,
`GET /federation/v1/events` (server-sent events), on which the source
sends nudges:

| Event | Means |
|---|---|
| `changes` | The change feed has more; read it ([federation.md](federation.md#the-change-feed)) |
| `sharing` | What is shared, the rights or the limits changed; read `libraries` and `status` |
| `live` | A Live TV connection was taken back, or the pairing's Live TV allowance changed ([live.md](live.md#live-tv-through-sources)) |
| `grant_ended` | A grant was ended by the source (its owner, a limit) |
| `key` | The source has a new key; read `status` |
| `ended` | The pairing has ended |

- Nudges only say "look"; the home server reads the details by request. A
  lost connection loses nothing: the home server reconnects (after 1 s,
  doubling to 5 minutes) and reads `status` and the change feed from its
  cursor.
- `GET /federation/v1/status` answers the pairing as the source sees it:
  active or paused, its terms, the source's current relays and addresses,
  its player address ([below](#players-and-sources)), a new key if it has
  one, and its health.

## Grants

The protocol for the grants that [playback](playback.md#copies-on-other-servers)
and [Live TV](live.md#live-tv-through-sources) ask for:

```
POST /federation/v1/grants
{ "file": "f_…", "method": "direct" | "remux" | "audio" | "transcode",
  "settings": { … },               // the stream's settings, for a stream
  "start_ms": 0,
  "viewer": "Bob",                  // the home server's name for the person, for the source's activity
  "for": "server" | "player" }      // over this connection, or at the source's player address
```

```json
{ "grant": "g_…", "path": "/federation/v1/g/<key>/…",
  "url": "https://alice.example/g/<key>/…",
  "expires": "2026-11-22T21:30:00Z" }
```

- The source checks the pairing's rights (`transcode` for a stream it
  converts, `download` for a whole-file download) and limits (streams at
  once, bandwidth), and answers the grant or `limited`, `not_allowed`.
- **`for: "server"`**: the home server fetches `path` over its connection,
  to relay to a player or for its own transcoder to read. This always
  works, wherever the source is.
- **`for: "player"`**: only when the source has a player address
  ([below](#players-and-sources)). `url` is there, carries a key of 256
  random bits, opens only that file's bytes or that stream's playlists and
  segments, takes `Range`, and answers CORS to any origin.
- A grant **lasts** while it is used: it ends 2 minutes after its last
  request, when the home server ends it (`DELETE /federation/v1/grants/{id}`,
  as its session ends), when the source's owner ends it, or after 24 hours.
  A player grant the source sees fetched from two networks at once is
  ended.
- Each grant counts as one of the pairing's streams while it lasts; the
  source's activity view shows it with the pairing's name and the viewer.
- Live TV's grants (`POST /federation/v1/live/grants`) work the same way,
  for a channel, with Live TV's rules on connections.

## Players and sources

Players (browsers, Jellyfin's apps, Cast and AirPlay devices) don't speak
iroh, so a copy on another server reaches them one of two ways:

- **Relayed by the home server**, by default: it asks for a server grant,
  fetches it over its connection to the source, and passes the bytes on at
  the session's own keyed address, holding no more than the segments in
  flight. This works for every player and every source; it costs the home
  server's upload when its people watch away from home, and its
  administrator sees which sessions are relayed.
- **Straight from the source**, where the source has a **player address**:
  an HTTPS address on the internet (behind a reverse proxy or a port
  forward, with a certificate a browser trusts), or a plain HTTP address on
  a private network (the local network, a VPN's range such as Tailscale's)
  for players on it. The source's administrator sets it under Settings →
  Network, and allows it per pairing. The player then gets a player grant
  and its fallback, the relayed address, as
  [playback.md](playback.md#copies-on-other-servers) says.
- **Checking**: a source asks a paired server to try its player address
  ("Ask *Bob* to check"), since a server can't see itself from outside.
  The guides for a player address are the same as for any server reached
  from outside: Tailscale, a reverse proxy with a domain, or the away
  relay, whose address can be a player address within its speed limit
  ([remote.md](remote.md)). The server never opens ports on the router itself (UPnP,
  NAT-PMP), except iroh's UDP port when the owner turns on
  [port mapping](#port-mapping).

## Changing a pairing

- **The source's administrator** changes what is shared, the rights and
  limits at any time; the home server hears it by a `sharing` event. A
  narrower sharing applies at once: grants that no longer fit are ended.
- **Pausing**: the source's administrator can pause a pairing; requests
  then answer `paused`, except `status` and `events`, and the home server
  shows its copies as unavailable until it resumes.
- **Names**: each side names the other as it likes; the name is shown only
  on that side.
- **The home server's administrator** chooses where shared libraries go
  and can stop using a library, but can't change the terms.

## Ending

- Either side ends a pairing at once, under Servers or Sharing. The side
  that ends it tells the other (`DELETE /federation/v1/pairing`), ends its
  grants, closes the connection, and no longer accepts the other's key for
  that pairing (nor at all, if it was their only pairing). If the other
  can't be reached, it learns on its next connection, which is refused
  (`not_paired`).
- What the home server keeps afterward is federation's
  ([federation.md](federation.md#on-the-home-server)): copies unavailable
  at once, removed after 30 days unless the pairing comes back.
- A pairing comes back only by a new invitation. If it names the same
  server key and comes within those 30 days, the home server takes up the
  old copies again instead of making new ones.

## Versions

- The protocol is versioned twice: in its ALPN (`bosh/federation/1`)
  and its paths (`/federation/v1/…`). A version changes only by adding
  (new routes, optional fields, events); each side ignores what it doesn't
  know.
- `hello` and `status` list the versions a server speaks and the optional
  features it offers (`live`, `transcode`, `owner_metadata`, `relay`…);
  the home server uses only what both speak, and says plainly when a
  source is too old for something ("Alice's server needs an update to
  share Live TV").
- A server speaks the version before its current one for at least a year
  after a new one ships, so friends can update at their own pace. iroh's
  own versions follow the same rule: the transport moves to a new iroh
  major version only when the previous one stays able to connect for that
  year.

## Source mode

A server in source mode ([federation.md](federation.md#terms)) pairs the
same way. It has no library, metadata or accounts but its administrators,
who make invitations and set sharing. Its first-run setup asks for the
folders to share and offers to make an invitation straight away; it needs
no address, a relay being enough.

## Errors

The server's usual `{ "code", "message" }`, with
[federation.md](federation.md#errors)'s codes and these:

| Status | Code | Meaning |
|---|---|---|
| 400 | `invitation_invalid` | Unknown, used, expired or withdrawn invitation, or a wrong proof |
| 403 | `not_paired` | No pairing, or it has ended (also as the reason a connection is closed) |
| 403 | `paused` | The source's administrator paused the pairing |
| 404 | `version_unsupported` | A protocol version the server doesn't speak |
| 410 | `grant_ended` | A grant that has ended, at its address |
| 429 | `limited` | Over the pairing's limits or the request limits; `Retry-After` says when |

## Limits

- `bosh/pair/1`: 10 connections a minute per address, 100 a day in
  all; `pair` answered at most once a second.
- Requests: 50 a second per pairing, beyond the change feed's own paging;
  bodies at most 1 MiB except where federation says more; 100 streams
  open at once per connection.
- Events: one request per pairing; a second ends the first.
- Grants: as many at once as the pairing's streams, plus 2 kept while a
  player moves to a new stream.
- A server's own relay: the rate per key its administrator sets
  (default 200 Mbps; none for its `own` pairings), and 1,000 keys at most.

## Security

- **Identity is the key.** A connection is with a server key or not at
  all; addresses, relays and names only help find it, so a changed
  address, a hostile relay or a hijacked DNS record can't stand in for a
  server.
- **Encrypted end to end**: relays, routers and VPNs see only QUIC's
  encrypted packets and which keys talk. n0's relays and lookup are used
  only when the owner chooses them.
- **Invitations** are single use, short-lived, withdrawn after 5 wrong
  proofs; their secret is shown once, never stored in clear (only its
  hash), never logged, and never sent itself.
- **Only paired keys** reach the federation protocol; any key reaches only
  `hello` and `pair`, rate limited.
- The federation protocol is its own router, reached only over iroh: it
  takes no user's session or token, and the client API never accepts a
  server connection ([api.md](api.md#route-families)).
- A source sees only what the home server tells it: the viewer's name for
  the pairing and the file played. It never sees the home server's
  accounts, libraries or other sources.
- mDNS on the local network announces the server id; an administrator who
  doesn't want that turns it off.
- Everything a source sends is untrusted input, bounded as
  [federation.md](federation.md#limits) says.

## Measuring the transport

Phase 0 measures iroh before the sources phase depends on it
([PLAN.md](../PLAN.md#risks)), with `tools/iroh-bench` in the workspace,
against TLS over TCP on the same machines and paths as the baseline.

- **The program**: `iroh-bench serve` on the machine measured answers both
  transports with one protocol: a stream carries requests one after
  another, each a length answered by that many bytes, and one request
  that returns the server's CPU time so far. `iroh-bench fetch` on the
  other end prints one JSON line per result. Both use the same crypto
  provider (ring, as iroh does) and mimalloc, so neither is held back by
  musl's allocator. `run.py` beside it copies the binaries, starts the
  server, runs the client and appends every result to
  `bench-results/raw/`.
- **What it measures**:
  - **Bulk**: one and four streams fetching as fast as they can; Mbps,
    and the CPU each end spends, as a share of one core.
  - **Players**: paced players at 20 Mbps (a 1080p remux) and 80 Mbps (a
    4K remux), each fetching 6-second chunks up to 18 seconds ahead of
    playback, added a step at a time for 30 seconds each, until a chunk
    arrives after its playing time (a stall). The result is the most
    players with no stall, and the server's CPU at each step.
  - **Setup**: time from dialing to the first byte, and for iroh, how
    long until the connection runs on a direct path.
- **The paths**: direct on the home network; across a NAT (a VM behind
  the Proxmox host's masquerade, reached only by punching through it,
  with a relay to coordinate); through a relay only, with direct paths
  turned off; and each of these with latency, loss and an upload cap
  added by `tc netem`, to stand for a friend across town.
- **The machines**: the Synology DS920+ (Celeron J4125, Linux 4.4, so
  no UDP segmentation offload) and a Raspberry Pi 4 (no AES
  instructions, run with AES-GCM and with ChaCha20) as the servers
  measured; a wired VM as the client; Linux VMs on Proxmox for the NAT
  and relay paths. The Mac is on Wi-Fi, so it isn't an end of any
  measurement.
- **Passing**: on the Synology, the reference machine, iroh costs under
  25 % of one core per 100 Mbps, and several connections use more than
  one core between them; on the home network it carries at least 80 % of
  the 20 Mbps players TLS does; and the Synology carries two 80 Mbps
  players directly, and the Pi one 20 Mbps player. This replaced "at no
  more than twice TLS's CPU" after the
  [second round](../bench-results/2026-11-23-iroh-round-2.md): what a
  source pays is its cost at the rates a home sends, usually under
  100 Mbps, not its ratio to TLS, which a userspace transport can't
  approach on these CPUs; and players at 80 Mbps are compared with TLS
  only near gigabit Ethernet, beyond any pairing over the internet. A
  result short of that changes the defaults (direct paths preferred, relayed
  streams capped, ChaCha20 where there's no AES) or the transport, behind
  `federation-transport`, before phase 2.
- **Kept**: the results are written up with the versions, hardware and
  paths, and the program stays in the workspace and runs again whenever
  iroh is upgraded.
- **Results**: the first round, on 2026-11-23, is in
  [bench-results/2026-11-23-iroh.md](../bench-results/2026-11-23-iroh.md).
  It passes the minimums and fails the comparison with TLS on CPU; what
  to change is decided from it. The second round, the same day, in
  [bench-results/2026-11-23-iroh-round-2.md](../bench-results/2026-11-23-iroh-round-2.md),
  covers several connections, UDP buffers, harder NATs, blocked UDP and
  the cipher used. The third, on 2026-11-24, in
  [bench-results/2026-11-24-iroh-tailscale.md](../bench-results/2026-11-24-iroh-tailscale.md),
  measures pairings over Tailscale.

## Open questions

None at the moment.
