# The away relay

Status: **under consideration** ([PLAN.md](../../PLAN.md#under-consideration)).
Not committed; kept as a design so the decision to take it on starts from
something. Part of reaching the server from away
([remote.md](../remote.md#the-away-relay)), whose terms and check it uses.

Off unless the owner turns it on.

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
- **The client's address**: the server sees relayed connections arrive
  on its own iroh stream, not from the client, so the relay starts each
  stream with the client's address in a PROXY protocol v2 header. The
  server believes that header only on streams from its away relay, never
  on its TCP port. A relayed connection is never local, whatever the
  header says: the Jellyfin public profile list shows no one on it
  ([jellyfin.md](../jellyfin.md#profiles-on-the-sign-in-screen)), and sign-in
  limits count each relayed client by its own address
  ([accounts.md](../accounts.md#security)), so one person guessing can't
  lock out everyone else who comes through the relay.
- **The certificate**: the server gets its own from Let's Encrypt for its
  relay address, by the TLS-ALPN-01 challenge, which reaches it through
  the relay like any connection. The key is kept encrypted with
  `secret.key` ([ops.md](../ops.md#keys)); the certificate is renewed when
  two thirds of its life has passed. This is the one place the server gets
  certificates itself for now; for other addresses it comes
  later, as [ops.md](../ops.md#ports) says.
- **Watching for false certificates**: the relay's operator controls the
  relay domain's DNS, so could get a certificate for a server's address
  and read its traffic. The server can't prevent that, but sees it: it
  watches Certificate Transparency logs for its relay address, and a
  certificate it didn't ask for tells administrators
  (`away_certificate_unexpected`, which can't be turned off) and shows in
  health. The docs say this plainly, and that a reverse proxy with a
  domain of one's own, or Tailscale, avoids it.
- **What players get**: an ordinary HTTPS address. It works in browsers
  (web push included, and passkeys if taken on), in Jellyfin's apps and Infuse, and as
  a source server's player address
  ([pairing.md](../pairing.md#players-and-sources)). Players never see the
  home's own address.
- **Speed**: the project's relay pays for every byte it carries, so it
  limits each server: 8 Mbps across its connections to start with, enough
  for one 1080p conversion or two at 720p, and 100 connections at once.
  Playback treats a session on the relay address as a slow network, so
  Automatic chooses sizes that fit
  ([playback.md](../playback.md#automatic)). The numbers are the relay's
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

## Testing

In CI: `newserver-relay` with Pebble as the ACME server; a server
joins, gets a certificate through the relay, and a Jellyfin client
signs in and plays through the relay address; the relay restarts and
the server reconnects; the certificate renews; a name with no server is
closed; a check against an answer not signed by the server fails, and
reads no more than the signed answer's 4 KiB; many keys asking to check
one address are refused past the per-address limit; through the relay,
the server sees each client's own address, `/Users/Public` lists no
one, and wrong passwords from one client don't lock out another.

On devices: Swiftfin and Infuse on an iPhone on a mobile network, through
the project's relay.

## Open questions

- **Paying for the project's relay.** Carrying video costs money. Decided
  before it's taken on: who runs it, how it's paid for (donations, a paid
  higher limit, or both), and the starting limits.
- **The Public Suffix List.** Applied for as soon as the name and domain
  are chosen; the list's review takes weeks to months, so it gates opening
  the project's relay to everyone, not building it.
