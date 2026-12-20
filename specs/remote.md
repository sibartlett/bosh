# Reaching the server from away

Status: **draft**. Expect changes. Built so far: named proxies'
forwarded headers ([below](#named-proxies), RP1), and the list in
Settings → Network (RP3); the rest isn't yet.
Meets REACH-1 to REACH-5 in the [overview](overview.md#reaching-the-server-reach).

How players reach the home server when they aren't on its network: the web
client on a phone away from home, Jellyfin's apps at a friend's house, the
native apps later. Servers reach each other another way, over iroh by their
keys ([pairing.md](pairing.md)); this page is for players, which speak only
HTTPS.

Plex makes this work with no setup, through plex.tv. This server has no
central account and needs no hosted service, so it offers a choice of ways,
a guide for each, a check from outside, and one optional hosted piece: an
away relay that carries encrypted connections and can be replaced by one
the owner runs.

Contents: [Terms](#terms) · [The ways](#the-ways) ·
[Setting it up](#setting-it-up) · [The check](#the-check) ·
[The away relay](#the-away-relay) · [Being on the internet](#being-on-the-internet) ·
[Testing](#testing) · [Open questions](#open-questions)

## Terms

| Term | Meaning |
|---|---|
| Away address | The HTTPS address players use from outside the server's network |
| Away relay | A service that forwards encrypted connections to a server with no public address, without being able to read them |
| Relay address | The away address an away relay gives a server: `<label>.<relay domain>` |

## The ways

| Way | What the owner does | Suits | Costs |
|---|---|---|---|
| **Home only** (the default) | Nothing | A household that watches at home | Nothing; away from home, nothing plays |
| **Tailscale** | Tailscale on the server's computer and each device; Tailscale Serve gives the server an HTTPS address inside the tailnet | A household whose devices all run Tailscale | Tailscale's account; every friend's device joins or is shared in |
| **Tailscale Funnel** | Funnel on top of Serve, for a public HTTPS address | A few people outside the tailnet | Funnel's own bandwidth limits |
| **A reverse proxy with a domain** | Caddy, nginx or Traefik in front of the server, with a domain pointed at the home's address and a port forward | Owners who already run one | A domain, a port forward, a home address that can be reached (not behind carrier-grade NAT) |
| **Cloudflare Tunnel** (never the recommended way; no guide) | `cloudflared` beside the server, with a domain on Cloudflare, and `cloudflared`'s address named as a proxy | Owners already on Cloudflare who accept the two costs | Cloudflare's terms for the network Tunnel's traffic crosses forbid serving video, or a large share of other big files, through it outside its paid media products, so it may slow or close an account that streams; and Cloudflare ends TLS, so it sees everything in plain text: passwords, sessions, what's watched and the video itself |
| **The away relay** | Turns it on | Everyone else: no router, domain or VPN | The relay sees who connects and how much; the project's relay limits speed ([below](#the-away-relay)) |

- One away address at a time, which is what invitations, the links in
  emails, web push and notifier messages (ntfy, Discord), Quick Connect's
  page and the hint for adding the server to a Jellyfin app show. The others stay as they are: a household on Tailscale can also
  have the relay for friends.
- The server never opens ports on the router itself (UPnP, NAT-PMP), as
  [pairing.md](pairing.md#players-and-sources) says, except iroh's UDP
  port for pairings when the owner turns on
  [port mapping](pairing.md#port-mapping). Port mapping never opens the
  TCP port, so it is never a way of reaching the server from away.

## Setting it up

- **Where**: Settings → Network → Away from home, and asked at the moments
  it matters: the first invitation to someone outside the household, the
  first Jellyfin app added with Quick Connect, and the first sign-in from
  a phone at home ("Watch away from home too?"). The first-run setup
  doesn't ask ([web.md](web.md#first-run-setup)).
- **Each way has a guide** in the web client: what to install, the
  settings to use (the paths the event stream and the remote socket need
  through a proxy, as [ops.md](ops.md#ports) says), and the check at the
  end. The guides find what they can: Tailscale's address when the server
  sees its interface, Docker's network mode, the address the browser used.
- **A proxy on the server's own computer** (Tailscale Serve and Funnel,
  or Caddy or nginx beside the server) hands it every connection from the
  computer itself, which would look local: Jellyfin's public profile list
  would show names to the internet
  ([jellyfin.md](jellyfin.md#profiles-on-the-sign-in-screen)), and every
  outside client would share one address for sign-in limits
  ([accounts.md](accounts.md#security)). So the server has to learn each
  client's own address from the proxy, in one of two ways:
  - **A forwarded header**, from Caddy, nginx or Traefik: the guide names
    that proxy as trusted, and the server reads the header it adds
    ([Named proxies](#named-proxies)).
  - **PROXY protocol**, from Tailscale: Serve's HTTP proxy adds no
    forwarded header (its docs list only Tailscale's identity headers), so
    the guide sets Serve, and Funnel on top of it, to forward TLS-ended TCP
    with PROXY protocol v2 (`--tls-terminated-tcp` with
    `--proxy-protocol=2`) to the server's PROXY port, which listens only
    on the computer itself ([ops.md](ops.md#ports)).

  While an away address is set, a connection from the server's own
  computer counts as local only when it comes from no named proxy, or
  from a named one whose forwarded address is local. A named proxy that
  gives no address makes its clients outside ones, sharing one address
  for limits, and the guide's check says so. (Until away addresses are
  built, this holds whenever a proxy is named.)
- **Before going on the internet**, the guide shows what changes
  ([Being on the internet](#being-on-the-internet)) and offers two-step
  sign-in for administrators.

### Named proxies

Built (RP1 and RP3, the `proxies` crate). The owner names proxies in
Settings → Network ([web.md](web.md#administration)): addresses and
networks (`127.0.0.1` and `::1` for a proxy on the same computer), none
by default, kept in the database. `trusted_proxies` in the config file,
`BOSH_TRUSTED_PROXIES` or `--trusted-proxies` set the list instead, and
Settings then shows it read-only, naming which
([ops.md](ops.md#configuration)). A named network must hold proxies
alone: a client inside one is taken for a proxy, so its own connections
count as outside ones (it adds no forwarded header) and what it puts in a
chain is believed. The guides will set it; until they're written, the
owner does.

- **Who changes it**: the owner alone, with administration confirmed
  ([accounts.md](accounts.md#confirming-for-administration), the usual
  window); other administrators read it. A change holds from the next
  request, without a restart, and is a line in the log's Settings area
  ([ops.md](ops.md#logs)).
- **Refused**, each with its reason, and then nothing typed is added: what
  isn't an address or network; every address (`0.0.0.0/0`, `::/0`); a
  public network wider than /12 for IPv4 or /28 for IPv6 (Cloudflare's
  widest, 104.16.0.0/13 and 2a06:98c0::/29, fit); the home network, or
  one holding it (one of the server's own private networks, but its
  containers' bridges; none in a container's bridge network, where the
  home can't be seen); one on the list already, however it's written
  (`127.0.0.1/32` is `127.0.0.1`, `::ffff:127.0.0.1` too), or typed twice;
  and more than 64 in all. A network is private only when all of it lies
  in one private block (this computer, 10/8, 172.16/12, 192.168/16,
  link-local, 100.64/10, fc00::/7): `10.0.0.0/1` is mostly the internet.
- **One on the internet** (any that isn't private, nor inside the home's
  own networks, as its global IPv6 prefix is) asks again: the server
  refuses it (`on_the_internet`, [api.md](api.md#errors)) until the request
  says the owner confirmed, and keeps who did and when.
- **The suggestion**: the peer the owner's own request came from, when
  it's nearby (this computer, a local network, 100.64.0.0/10, or one of
  the home's own networks as places read them, its global IPv6 prefix
  among them), sent
  forwarded headers and isn't on the list; else the first nearby peer to
  do so this run, noticed once, as the log says (not on the home's
  global IPv6 prefix, which a hosting provider may share with strangers:
  only the owner's own request through it is believed to be theirs). Settings suggests
  trusting it until it's trusted; any device nearby can send the headers,
  so the owner trusts only one they know is their proxy. Each entry's
  last request is kept in memory: a restart starts it again.
- **How this request was seen**: Settings shows the browser's own address
  as the server believes it, and the proxy it came through.

One helper reads who each request is from, for every route of both APIs:

- **The client's address.** From a connection whose peer isn't named, the
  peer, and no forwarded header is read. Through a named proxy, the
  forwarded chain (`X-Forwarded-For`, else `Forwarded`'s `for=`) is read
  from the right, past named proxies' addresses: the first that isn't
  one is the client, so what a client puts in the chain itself is never
  believed. A chain of named proxies alone gives its first address.
- **A named proxy that gives no address** (no header, `unknown`, an
  obfuscated name, or a hop that isn't an address before the client is
  found) gives `100::`, in RFC 6666's discard-only prefix: an address no
  network has, so the client counts as outside everywhere and every such
  client shares it for limits.
- **`X-Forwarded-For` wins over `Forwarded`** whenever it's there, odd
  bytes and all (a node that isn't text is an unknown hop): the proxies
  the guides give all add it, and one that adds only it passes a
  client's own `Forwarded` through. A proxy that sends only `Forwarded`
  must drop the client's `X-Forwarded-For`.
- **What it asked for** comes from the same headers as the address:
  with `X-Forwarded-For`, the first values of `X-Forwarded-Proto` and
  `X-Forwarded-Host` (which the proxy must set, not append to; a proxy
  that adds `X-Forwarded-For` and gives the scheme and host only in
  `Forwarded` isn't read for them); with `Forwarded` alone, the client's
  hop's `proto=` and `host=`. A `Forwarded` line that ends inside a quote
  is one unknown hop, so behind a proxy that sends `Forwarded` alone a
  client can put itself at `100::`, never at an address of its choosing. Believed from
  named proxies alone: the remote socket's
  same-origin check ([api.md](api.md#remote-control)) and the port the
  Jellyfin-compatible API reports.
- **Addresses** are matched and kept as IPv4 when a dual-stack listener
  gives them IPv4-mapped (`::ffff:192.0.2.1`).
- Everything that counts an address takes the client's: home or away
  (playback's quality, Activity, sessions' `home_network`), sign-in and
  code limits ([accounts.md](accounts.md#security)), Quick Connect, places
  ([ops.md](ops.md#places-for-addresses)), the sessions list, Jellyfin
  apps' tokens and plays, and what each answer sends, counted (at `100::`, which
  stands for many, Activity joins a profile's own requests from one
  device alone). Jellyfin's public profile list
  lists no one yet, so it reads no address; it will read this one.
- **Forwarded headers from a peer that isn't named** are ignored. When
  that peer is on this computer, a local network or 100.64.0.0/10, the
  log says so once a run (for the first such peer), naming
  `trusted_proxies`.
- **On the server's own computer**, with loopback named for a proxy
  there, a browser opening Bosh at `localhost` reaches it from a named
  proxy's address with no forwarded header, so it's an outside client
  at `100::`, away: it can't be told from a proxy that forwards none,
  whose clients from the internet must not count as this computer.
  Opened at the computer's own network address, it's home.
- At `100::`, an app password's sign-in never replaces another's by
  their app and device names alone
  ([accounts.md](accounts.md#apps-and-tools)): two installs with no
  `DeviceId` behind it would end each other's.
- Not yet: PROXY protocol on a local port, for Tailscale; the guides.

## The check

A server can't see itself from outside, so it asks something outside to
fetch `https://<away address>/.well-known/away-check?nonce=…`, which the
server answers with the nonce signed by its identity key
([pairing.md](pairing.md#server-identity)):

- **Who checks**: a phone, from phase 1d: the guide shows a QR code of
  the away address, and opening it on a phone on mobile data loads the
  check page from there, which checks the signature and reports back
  through the same address, needing no one else. Or a paired server ("Ask
  *Bob* to check", as [pairing.md](pairing.md#players-and-sources) has
  it), from phase 2. Or, if it's taken on, the away relay's check, which any server may ask for once a minute whether or
  not it uses the relay. Asking sends the relay the address and the nonce,
  nothing else, and the setup says so.
- **What it says**: reached or not; the certificate valid for the address;
  the right server (the signature); the path (direct, or through which
  relay); the round trip; the speed of a 10 MB download; and that the
  away address doesn't take outside requests for local ones:
  `/Users/Public` lists no one from there. A failure
  names the step: the name doesn't resolve, nothing answers, the
  certificate is wrong, another server answered, too slow for 1080p.
- **Again daily** while an away address is set, by a paired server or the
  relay where there is one, and when the server's
  network changes. Health shows the last result
  ([ops.md](ops.md#health)); `away_unreachable` tells administrators after
  two failures in a row ([notifications.md](notifications.md#for-administrators)).
- **The relay's check can't be turned on anyone else.** Anyone can make an
  iroh key, so a limit per asking key alone would let many keys use the
  relay to flood a site. The relay first fetches only the small signed
  answer, at most 4 KiB; it runs the 10 MB speed test only once the
  signature proves the address is the asking server's, and only against
  that server's own check address. It also limits checks per address
  checked (a few an hour), whoever asks, fetches only public addresses,
  and follows no redirects.

## The away relay

Under consideration ([PLAN.md](../PLAN.md#under-consideration)); the design
is in [considered/away-relay.md](considered/away-relay.md). In short: a
service, run by the project or by the owner, that gives a server an HTTPS
address with no port forward, domain or VPN. It passes TLS connections
through to the server over iroh by the name asked for, so it never sees
inside them; the server holds its own Let's Encrypt certificate and
watches Certificate Transparency logs for any it didn't ask for. Until
it's taken on, the other ways and their guides cover reaching the server
from away.

## Being on the internet

Any way but home only and Tailscale puts the server's sign-in on the
internet. That is what accounts.md is built for, and the setup says so:

- Passwords are rate limited and attacks reported
  ([accounts.md](accounts.md#passwords)); two-step sign-in is offered for
  administrators before the address goes live.
- The Jellyfin-compatible API is reachable too, as it must be for apps;
  its sign-in follows the same rules ([jellyfin.md](jellyfin.md#signing-in)).
- Administration can be refused on connections that come through the
  away relay (Settings → Network, off by default), which the server tells
  apart for certain, since they arrive on the relay's stream. Behind a
  proxy it can't tell, so it doesn't try.
- The Plex-compatible API stays off unless turned on, and a tool token
  used from outside the home network is shown under Apps.

## Testing

- **In CI**: a check against an answer not signed by the server fails;
  the phone check reports the right server; behind a named proxy (Caddy,
  and Tailscale's PROXY port), the server sees each client's own address,
  `/Users/Public` lists no one, and wrong passwords from one client don't
  lock out another. The relay's own tests are in
  [considered/away-relay.md](considered/away-relay.md#testing).
- **On devices**: Swiftfin and Infuse on an iPhone on a mobile network,
  through Tailscale Funnel, as part of phase 1d's done-when.

## Open questions

- **Funnel with PROXY protocol.** Tailscale's docs show PROXY protocol on
  Serve's TCP forwarding and link it from Funnel's page; the Tailscale
  guide confirms it works through Funnel when it's written in phase 1d,
  and until then a Funnel's clients count as outside ones sharing one
  address.
