# Reaching the server from away

Status: **draft**. Expect changes; nothing here is implemented yet.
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
| **The away relay** | Turns it on | Everyone else: no router, domain or VPN | The relay sees who connects and how much; the project's relay limits speed ([below](#the-away-relay)) |

- One away address at a time, which is what invitations, emails, Quick
  Connect's page and the hint for adding the server to a Jellyfin app
  show. The others stay as they are: a household on Tailscale can also
  have the relay for friends.
- The server never opens ports on the router itself (UPnP, NAT-PMP), as
  [pairing.md](pairing.md#players-and-sources) says.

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
- **Before going on the internet**, the guide shows what changes
  ([Being on the internet](#being-on-the-internet)) and offers two-step
  sign-in for administrators.

## The check

A server can't see itself from outside, so it asks something outside to
fetch `https://<away address>/.well-known/away-check?nonce=…`, which the
server answers with the nonce signed by its identity key
([pairing.md](pairing.md#server-identity)):

- **Who checks**: a phone, from phase 1c: the guide shows a QR code of
  the away address, and opening it on a phone on mobile data loads the
  check page from there, which checks the signature and reports back
  through the same address, needing no one else. Or a paired server ("Ask
  *Bob* to check", as [pairing.md](pairing.md#players-and-sources) has
  it), from phase 3. Or, from phase 10, the away relay's check, which any server may ask for once a minute whether or
  not it uses the relay. Asking sends the relay the address and the nonce,
  nothing else, and the setup says so.
- **What it says**: reached or not; the certificate valid for the address;
  the right server (the signature); the path (direct, or through which
  relay); the round trip; and the speed of a 10 MB download. A failure
  names the step: the name doesn't resolve, nothing answers, the
  certificate is wrong, another server answered, too slow for 1080p.
- **Again daily** while an away address is set, by a paired server or the
  relay where there is one, and when the server's
  network changes. Health shows the last result
  ([ops.md](ops.md#health)); `away_unreachable` tells administrators after
  two failures in a row ([notifications.md](notifications.md#for-administrators)).
- The relay's check fetches only public addresses, follows no redirects,
  reads at most the 10 MB it asks for, and counts nothing it was given as
  true unless the server's signature is right.

## The away relay

After version 1, in phase 10 ([PLAN.md](../PLAN.md#phases)). Off unless
the owner turns it on. Until then, the other ways and their guides cover
reaching the server from away.

- **What it is**: a service that gives a server an address on the internet
  with a certificate browsers trust, with no port forward, domain or VPN.
  The project runs one, at a domain chosen with the name; the program,
  `newserver-relay`, is in the repository under the same license, for
  anyone to run. A server uses one away relay at a time, the project's or
  one the owner adds by address and key.
- **What it sees**: which addresses connect to the server, when, and how
  many bytes go each way. Never what: connections are encrypted end to end,
  with a certificate whose key only the server holds. Turning it on says
  so in those words.
- **The address** is `<label>.<relay domain>`, the label made from the
  server's id (the first 16 characters of its base32 form), so it's
  stable and the relay can't hand it to anyone else. It isn't secret:
  certificates are published in Certificate Transparency logs, as every
  public HTTPS address's are. Getting in still takes a sign-in.
- **Joining**: the server dials the relay over iroh by the relay's key
  (the project's is built into each release; another relay's is added
  with its address). The connection proves the server's key, and the
  relay binds the label to it. No account, no email.
- **Connections**: the relay listens on TCP 443, reads the name a client
  asks for in its TLS hello, and passes the connection's bytes, still
  encrypted, along a stream of the server's iroh connection. It never
  ends the TLS. Port 80 only redirects to HTTPS. A name with no server
  connected is closed.
- **The certificate**: the server gets its own from Let's Encrypt for its
  relay address, by the TLS-ALPN-01 challenge, which reaches it through
  the relay like any connection. The key is kept encrypted with
  `secret.key` ([ops.md](ops.md#keys)); the certificate is renewed when
  two thirds of its life has passed. This is the one place the server gets
  certificates itself for now; for other addresses it comes
  later, as [ops.md](ops.md#ports) says.
- **Watching for false certificates**: the relay's operator controls the
  relay domain's DNS, so could get a certificate for a server's address
  and read its traffic. The server can't prevent that, but sees it: it
  watches Certificate Transparency logs for its relay address, and a
  certificate it didn't ask for tells administrators
  (`away_certificate_unexpected`, which can't be turned off) and shows in
  health. The docs say this plainly, and that a reverse proxy with a
  domain of one's own, or Tailscale, avoids it.
- **What players get**: an ordinary HTTPS address. It works in browsers
  (passkeys and web push included), in Jellyfin's apps and Infuse, and as
  a source server's player address
  ([pairing.md](pairing.md#players-and-sources)). Players never see the
  home's own address.
- **Speed**: the project's relay pays for every byte it carries, so it
  limits each server: 8 Mbps across its connections to start with, enough
  for one 1080p conversion or two at 720p, and 100 connections at once.
  Playback treats a session on the relay address as a slow network, so
  Automatic chooses sizes that fit
  ([playback.md](playback.md#automatic)). The numbers are the relay's
  settings, revised with its costs, and shown where the relay is turned
  on. A relay the owner runs has no limits unless they set them.
- **At home**: players on the home network that use the relay address go
  through the relay too. An app that keeps a local and an away address
  uses the local one at home; the docs say which do.
- **What the relay keeps**: for each server, its key, its label, when it
  was last connected and bytes a day for 30 days; for each connection,
  the client's address and times for 7 days, for limits and abuse only.
  Nothing more, shared with no one but as the law requires, and said so in
  the relay's privacy notice.
- **Abuse**: the relay can't see what a server serves. On a complaint it
  can act on, the operator suspends a label; the server's administrators
  are told why over the relay's connection, and the server keeps working
  at home. The relay also closes connections that don't start TLS for a
  connected label, and limits new connections per client address, so it
  is a poor general-purpose tunnel.
- **When it's down**: away access through it stops; nothing at home
  depends on it, and health and `away_unreachable` say so. The owner can
  keep another way ready.
- **Public Suffix List**: Let's Encrypt limits certificates per registered
  domain (50 a week), so the project's relay domain must be on the Public
  Suffix List, which makes each server's address count as its own. Until
  it is, the project's relay can't take more than a few dozen new servers a
  week ([Open questions](#open-questions)). A relay for one household
  isn't affected.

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

- **In CI**: `newserver-relay` with Pebble as the ACME server; a server
  joins, gets a certificate through the relay, and a Jellyfin client
  signs in and plays through the relay address; the relay restarts and
  the server reconnects; the certificate renews; a name with no server is
  closed; a check against an answer not signed by the server fails.
- **On devices**: Swiftfin and Infuse on an iPhone on a mobile network,
  through the project's relay and through Tailscale Funnel, as part of
  phase 10's done-when.

## Open questions

- **Paying for the project's relay.** Carrying video costs money. Decided
  before phase 10: who runs it, how it's paid for (donations, a paid
  higher limit, or both), and the starting limits.
- **The Public Suffix List.** Applied for as soon as the name and domain
  are chosen; the list's review takes weeks to months, so it gates opening
  the project's relay to everyone, not building it.
