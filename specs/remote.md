# Reaching the server from away

Status: **draft**. Expect changes. Built so far: named proxies'
forwarded headers ([below](#named-proxies), RP1), and the list in
Settings → Network (RP3); Settings → Network → Address with its ways and
both checks, the phone's check page, and both addresses where Bosh hands
its address out (SEC5, [DESIGN.md](../DESIGN.md#boshs-address)). SEC5b adds the owner prompts,
daily DNS check, Address health and administrator alerts. SEC5d adds what
the check from away says [through a proxy Bosh doesn't
trust](#through-a-proxy-bosh-doesnt-trust), and [through a trusted one
that sends no address](#through-a-trusted-proxy-that-sends-no-address). Still planned:
the away relay and the home's public addresses from iroh.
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

Contents: [Terms](#terms) · [One address](#one-address) · [The ways](#the-ways) ·
[Setting it up](#setting-it-up) · [The check](#the-check) ·
[The away relay](#the-away-relay) · [Being on the internet](#being-on-the-internet) ·
[Testing](#testing)

## Terms

| Term | Meaning |
|---|---|
| Bosh's address | The one HTTPS address the household uses, at home and away (`bosh.example.com`) |
| Away relay | A service that forwards encrypted connections to a server with no public address, without being able to read them |
| Relay address | Bosh's address when an away relay gives it: `<label>.<relay domain>` |

## One address

Decided 2026-12-20 (decision 69 in #492). Once the server can be reached
from away, everyone uses that one HTTPS address, at home as well as away.

- **Why**: the installed web app, offline downloads, passkeys and web push
  subscriptions all belong to one address (the browser keeps each per
  origin), and passkeys, downloads and push need HTTPS. A home address
  beside an away one splits them: downloads made at home aren't there
  away, a passkey made at one doesn't work at the other, and the app is
  installed twice.
- **So the address must work at home too**, and well: from home it should
  reach the server directly, not out to the internet and back through the
  home's own connection, where it would count as away and be converted.
  [The check from home](#from-home) makes sure, and each way's guide gives
  its at-home path.
- **On this network**: the server's own address on the home network
  (`http://192.168.1.10:2674`) keeps working, before Bosh's address is
  set and after (decided 2026-12-20, taste call 10 in #691). Bosh
  encourages Bosh's address without hiding or hindering this one, which
  suits a TV or a Jellyfin app at home that can't use Bosh's address (it
  can't run Tailscale, say). Its label is "On this network", with its
  address and a short purpose ("For a TV or app at home"); never
  "primary", "secondary" or "main".
  - **Shown ranked**: Network's summary and its Address page show both,
    Bosh's address first and larger, then On this network, smaller, each
    with Copy. Wherever an address is handed out (an invitation, Quick
    Connect's page, the hint for adding Bosh to a Jellyfin app), both go
    together in that order. Before Bosh's address is set, only this one.
  - **What HTTPS gives** (the installed app, downloads, passkeys and
    notifications, at home as well as away) is said once, on the Address
    page while it's home only, as the reason to set Bosh's address up.
    Once it's set, nothing lists what this address lacks.
  - **Said in place, only when it matters**: at this address (plain
    HTTP), the Download menu and the Downloads page (where an install tip
    would be), on a device that could keep downloads, and passkeys, in Account → Sign-in and on the sign-in page,
    say they need Bosh's address ("Downloads to this device need Bosh's
    address", "Passkeys need Bosh's address"), with a
    link opening the same page at Bosh's address; before it's set, that
    an administrator sets it up in Settings → Network → Address. No
    banner, no redirect. Browsers allow none of these over plain HTTP (a
    service worker, a passkey, web push and installing all need a secure
    origin), so nothing was made at this address for the link to strand.
  - **Copying it**, as an administrator, confirms with "Downloads and
    passkeys need Bosh's address" once Bosh's address is set.
- **HTTPS at home only**: a household that gives the server an HTTPS
  name only at home (its own domain pointed at the server in the home's
  DNS, the HTTPS guide's first way) sets that as Bosh's address too, and
  gets the installed app, downloads and passkeys at home. Away, nothing
  plays; only the check from home applies, and the sign-in isn't on the
  internet.
- **Who sets it**: the owner alone, with administration confirmed, as
  for [named proxies](#named-proxies): it decides whether the sign-in is
  on the internet and where passkeys, downloads and push belong. Other
  administrators see it and run the checks. Or
  [the server's environment](#from-the-environment) does.

## The ways

| Way | What the owner does | Suits | Costs |
|---|---|---|---|
| **Home only** (the default) | Nothing | A household that watches at home | Nothing; away from home, nothing plays |
| **HTTPS at home only** | Its own domain pointed at the server in the home's DNS, with a certificate ([the HTTPS guide](https://bosh.media/docs/managing-your-server/https/#with-your-own-domain)) | A household that watches at home and wants the installed app, downloads and passkeys | A domain; away from home, nothing plays |
| **Tailscale** | Tailscale on the server's computer and each device; Tailscale Serve gives the server an HTTPS address inside the tailnet | A household whose devices all run Tailscale | Tailscale's account; every friend's device joins or is shared in |
| **Tailscale Funnel** | Funnel on top of Serve, for a public HTTPS address | A few people outside the tailnet | Funnel's own bandwidth limits |
| **A reverse proxy with a domain** | Caddy, nginx or Traefik in front of the server, with a domain pointed at the home's address and a port forward | Owners who already run one | A domain, a port forward, a home address that can be reached (not behind carrier-grade NAT) |
| **Cloudflare Tunnel** (never the recommended way; no guide) | `cloudflared` beside the server, with a domain on Cloudflare, and `cloudflared`'s address named as a proxy | Owners already on Cloudflare who accept the two costs | Cloudflare's terms for the network Tunnel's traffic crosses forbid serving video, or a large share of other big files, through it outside its paid media products, so it may slow or close an account that streams; and Cloudflare ends TLS, so it sees everything in plain text: passwords, sessions, what's watched and the video itself |
| **The away relay** | Turns it on | Everyone else: no router, domain or VPN | The relay sees who connects and how much; the project's relay limits speed ([below](#the-away-relay)) |

- One address at a time, Bosh's address, which is what invitations,
  Quick Connect's page and the hint for adding the server to a Jellyfin
  app show first, with the address [on this network](#one-address) beneath
  it. The others stay as they are: a household on Tailscale can also have
  the relay for friends.
- Links in [verification emails](accounts.md#account-email) use Bosh's
  address, and none is sent before it's set. Those in [invitation
  emails](accounts.md#email-invitations) use it too, or before it's set the
  address on this network; with neither, sending fails. A web push opens
  Bosh at the address where its browser turned push on. Notifications by
  email, ntfy and Discord have
  [no links yet](notifications.md#what-a-notification-holds).
- The server never opens ports on the router itself (UPnP, NAT-PMP), as
  [pairing.md](pairing.md#players-and-sources) says, except iroh's UDP
  port for pairings when the owner turns on
  [port mapping](pairing.md#port-mapping). Port mapping never opens the
  TCP port, so it is never a way of reaching the server from away.

## Setting it up

- **Where**: Settings → Network → Address, and asked at the moments
  it matters: the first invitation to someone outside the household, the
  first Jellyfin app added with Quick Connect, and the first sign-in from
  a phone at home ("Watch away from home too?"), of the owner alone and
  while nothing plays away (Home only, or HTTPS at home only). The
  server remembers each occasion once across devices. Address setup
  from an invitation opens in a new tab to keep the link available. The
  first-run setup doesn't ask ([web.md](web.md#first-run-setup)).
- **Each way has a guide** on the website
  ([Watch away from home](https://bosh.media/docs/managing-your-server/away-from-home/),
  one section a way), linked from the way where it's chosen: what to install, the settings to use (the paths the event
  stream and the remote socket need through a proxy, as
  [ops.md](ops.md#ports) says), the at-home path, and the checks at the
  end. The page finds what it can: Tailscale's name when the server sees
  its interface, the address the browser used.
- **Saving it**, for a way that puts the sign-in on the internet (Funnel,
  a reverse proxy), says so first ([Being on the internet](#being-on-the-internet));
  then an administrator without two-step sign-in is offered it
  ([accounts.md](accounts.md#two-step-sign-in)). Moving to another name,
  or back to Home only, asks first: the old address stops working for
  everyone, and what was made at it (installed apps, downloads, push
  subscriptions, passkeys) stays behind. Keeping the name but reaching
  fewer people (a reverse proxy to HTTPS at home only, Funnel to
  Tailscale) asks first too. HTTPS at home only and Tailscale ask no
  internet question. Saving the same name the same way changes nothing
  and keeps the checks.
- **A proxy on the server's own computer** (Tailscale Serve and Funnel,
  or Caddy or nginx beside the server) hands it every connection from the
  computer itself, which would look local: Jellyfin's public profile list
  would show names to the internet
  ([jellyfin.md](jellyfin.md#profiles-on-the-sign-in-screen)), and every
  outside client would share one address for sign-in limits
  ([accounts.md](accounts.md#security)). So the server has to learn each
  client's own address from the proxy, by a forwarded header: the guide
  names that proxy as trusted, and the server reads the header it adds
  ([Named proxies](#named-proxies)). Caddy, nginx and Traefik add one,
  and so do Tailscale Serve and Funnel: their HTTP proxy sets
  `X-Forwarded-For` to the client's address, replacing any the client
  sent (Tailscale's source; checked in SEC4), so their guide names
  `127.0.0.1` and `::1` too (a Serve target of `localhost` may connect
  over either). A tailnet client arrives as its 100.64.0.0/10
  address, a Funnel client as its own public one.
  - **PROXY protocol** isn't used. It was planned for Tailscale (RP2) on
    the belief that Serve adds no forwarded header; Serve's HTTP proxy
    does, so it was dropped (decided in SEC5). It comes back only if a
    way that forwards raw TCP is added.

  On the server's own computer, direct connections count as local.
  Forwarded requests count as away unless a named proxy gives a home
  address. A named proxy that gives no address makes its clients
  outside ones, sharing one address for limits.
- **Before going on the internet**, the guide shows what changes
  ([Being on the internet](#being-on-the-internet)), as saving the
  address does.

### From the environment

`BOSH_ADDRESS` (the name, as Settings takes it) and `BOSH_ADDRESS_WAY`
(`proxy`, `funnel`, `tailscale` or `home_https`) set Bosh's address
[from the environment](ops.md#settings-from-the-environment). They go
together, as a name doesn't say how it's reached: Tailscale Serve and
Funnel share one, and only the way says whether the sign-in is on the
internet.

- **Settings** shows the address and runs its checks. No one changes it
  there, the owner included (409 `address.setByEnvironment`), and the
  address the owner had saved stays, unused.
- **When a start changes the address in use** (the variables set, changed
  or taken out), the last checks are cleared, as saving another does, and
  the log says so in its Settings area. The database notes the address
  the environment set, to tell.
- **Nothing is asked**, so what Settings asks before saving is in the
  guides instead: that a public way puts the sign-in on the internet, and
  that apps, downloads and push subscriptions stay at the old address.
  Nor is the owner offered to set an address up.
- **Passkeys** follow Bosh's address at each start, unless the owner chose
  another for them ([accounts.md](accounts.md#passkeys)), and only when
  none would stop working: none was made, or the name is the same on
  another port. Otherwise they stay, so a mistyped variable never costs
  anyone a passkey or their two-step sign-in. The log says so at each
  start while they do, and the owner moves them: open at the new address,
  Settings → Users asks first.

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
chain is believed. The owner sets it, as
[the guide](https://bosh.media/docs/managing-your-server/away-from-home/#trust-the-proxy)
says.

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
  forwarded headers and isn't on the list; else the nearby peer noticed
  doing so in the last day, one at a time (not on the home's
  global IPv6 prefix, which a hosting provider may share with strangers:
  only the owner's own request through it is believed to be theirs). The
  log says so once a run. Settings suggests trusting it, and the top bar
  shows it under Needs attention, until it's trusted or a day passes
  without a forwarded request from it, so a proxy taken away, or a device
  that sent the headers once, isn't suggested for good. Any device nearby
  can send the headers, so the owner trusts only one they know is their
  proxy. Each entry's last request, and the one noticed, are kept in
  memory: a restart starts them again. A proxy that hid a phone from the
  check from away comes before both, while [its result is
  kept](#through-a-proxy-bosh-doesnt-trust): Settings and the check name
  the same one.
- **Docker's gateway**: when the server runs in a container and the address
  suggested is its own default gateway, read from the kernel's routing
  tables, or Docker Desktop's 192.168.65.1 or the Podman machine's
  192.168.127.1, the suggestion says so (`gateway`). On the host's own
  network (it sees the host's bridges) the default gateway is the home's
  router, where a proxy may run, so that one isn't. Docker can pass on other
  connections from that address as well as the proxy's, so Settings has no
  button to trust it, and links to
  [the guide](https://bosh.media/docs/managing-your-server/away-from-home/#trust-the-proxy).
  The owner can still add it.
- **How this request was seen**: Settings shows the browser's own address
  as the server believes it, and the proxy it came through.
- **Removing one** in use asks first, and the question warns when everyone
  who comes through it would then count as at home (`home_if_removed`).
  That's so for a proxy that sends no forwarded header at all, whose own
  address counts as home: off the list, its clients look like a device at
  that address (but not for the owner's password, whose home is
  [stricter](accounts.md#password-sign-in)). One that sends any forwarded
  header, with an address in it or not, is noticed instead, and its clients
  count as away.
  - An entry sends none when requests came without one, and none has come
    with one since, nor in the last day: a browser on the proxy's own
    computer sends none either. Checks of the server's health don't count,
    as the server's own computer makes them ([ops.md](ops.md#health)), and
    a proxy trusted after Bosh noticed it is known to have sent some. A
    network's proxies are taken together, so one that sends a header keeps
    the warning away for all of them.
  - The addresses are those such requests came from, the latest 8 of a
    network, and one that counts as home is enough. Tailscale's count as
    away, unless the proxy connects straight from the home network
    ([From home](#from-home)).
  - An address that another entry names too doesn't count: a proxy there
    stays trusted.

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
- **A peer that isn't named but sends forwarded headers** is taken for a
  proxy: its clients count as away, at the peer's address for limits,
  however near the peer is. A
  proxy is how outside players reach a server that looks local, so
  counting them as home would give the internet the original quality and
  Jellyfin's public profile list. Settings' suggestion and **Needs
  attention** in the bell ask the owner to trust it, and Settings →
  Network says the owner's own request counts as away until it is.
- **On the server's own computer**, with loopback named for a proxy
  there, a browser opening Bosh at `localhost` reaches it from a named
  proxy's address with no forwarded header, so it's an outside client
  at `100::`, away: it can't be told from a proxy that forwards none,
  whose clients from the internet must not count as this computer.
  Opened at the computer's own network address, it's home.
- **Connections are capped** before a request is read
  ([ops.md](ops.md#connections)), so by the connection's peer: a named
  proxy's connections aren't capped as one network's (each request's
  limits then count its client), and a nearby peer's count only in all.
  A proxy on the internet that isn't named holds everyone behind it to
  one network's cap together. The sign-in failures counted from one
  address across every name count only a client on the internet at its
  own address ([accounts.md](accounts.md#passwords)): never a nearby
  one, which a proxy that isn't named may share among everyone.
- At `100::`, an app password's sign-in never replaces another's by
  their app and device names alone
  ([accounts.md](accounts.md#apps-and-tools)): two installs with no
  `DeviceId` behind it would end each other's.

## The check

Two checks, both on Settings → Network → Address: from away, that
Bosh's address reaches this server from the internet, and from home, that
it reaches it directly.

### From away

A server can't see itself from outside, so it asks something outside to
fetch `https://<Bosh's address>/.well-known/away-check?nonce=…`, which the
server answers with the nonce signed by its identity key
([pairing.md](pairing.md#server-identity)). What's signed is a fixed
label, the address asked for and the nonce, so the answer can't stand in
for any other signed message; the endpoint takes no sign-in, answers
nonces of 32 bytes or fewer, and is rate limited per address.

- **Who checks**: a phone, from phase 1d. Settings shows a QR code of
  `https://<Bosh's address>/away-check#<check>`, where the fragment holds
  a one-time id for the check and the server's public key (a fragment
  never reaches a proxy or its logs), and a short code for typing in at
  `/away-check` instead. Opened on a phone on mobile data, the check page
  (no sign-in) fetches the signed answer and checks it against that key,
  downloads 10 MB, reads `/Users/Public`, shows what it found on the
  phone, and sends it back through the same address, needing no one else.
  The id works once, for 10 minutes, and the 10 MB download only while
  its check is open. A phone whose request comes from home is told to
  turn Wi-Fi off and scan again, and that attempt doesn't use the id up.
  From home here means narrowly the server's own LAN networks or the
  home's public address, not every address that counts as home: a phone
  arriving from a container bridge's gateway (Docker Desktop's
  192.168.65.1, say) is the failure "outside taken for home". Through a
  proxy nobody named, or a named one that sends no address, every phone
  counts as away ([Named proxies](#named-proxies)), one at home too, so
  there the check [doesn't run](#through-a-proxy-bosh-doesnt-trust). A check
  opened at another name for the server (an old one, say) isn't started:
  the page is sent to Bosh's address, so a pass is always of that
  address (a host that's an IP address isn't a name: a proxy that
  rewrites it is the check's to find). A download that comes through
  short measures nothing: the phone shows the check stopped, and once a
  phone that started hasn't reported in five minutes, Settings offers a
  new code. On a phone, Settings also offers to open the
  check there.
- **The typed code** carries no key, so the phone can't check the
  signature itself. Only this server knows the code, though: a report
  that reaches Settings shows the right server answered (short of a
  server that holds a certificate for the name and relays to this one,
  which no check here claims to catch), and a server
  that doesn't know the code says so, and the page asks for it again.
- **When no phone gets through**, the server can't hear why, so after two
  minutes Settings asks what the phone showed (it couldn't open the
  page, couldn't find the name, warned about the certificate, or
  something else opened) and gives that failure's fixes. It also looks
  the name up itself: a name that isn't found, or for a reverse proxy
  one that leads to an address other than the home's public one, is said
  before any phone (the second only as a caution, since a service in
  front of the server may stand at another address).
- **Others, later**: a paired server ("Ask
  *Bob* to check", as [pairing.md](pairing.md#players-and-sources) has
  it), from phase 2. Or, if it's taken on, the away relay's check, which any server may ask for once a minute whether or
  not it uses the relay. Asking sends the relay the address and the nonce,
  nothing else, and the setup says so.
- **What it says**, as steps, each passed or failed: reached or not; the certificate valid for the address;
  the right server (the signature); the path (direct, or through which
  relay); the round trip; the speed of a 10 MB download; and that the
  address doesn't take outside requests for local ones:
  `/Users/Public` lists no one from there. A failure
  names the step: the name doesn't resolve, nothing answers, the
  certificate is wrong, another server answered, too slow for 1080p (a
  caution, not a failure), outside taken for home. Each failure says what
  to do, for the way in use (DESIGN.md's [Bosh's address](../DESIGN.md#boshs-address)).
- **Its routes are limited per address** (an IPv6 one by its /64), and
  past 4,096 addresses in a minute the count forgets one rather than
  refuse a newcomer.
- **Again daily** while Bosh's address is set, by a paired server or the
  relay where there is one, and when the server's
  network changes. With only a phone, the server looks the name up daily
  and when its networks change, and a name that failed or leads elsewhere
  again every 15 minutes until it's right. A Tailscale name isn't looked up: only the
  tailnet finds it, and the server's own DNS may not ask the tailnet. A
  missing name or a timeout fails the check. When the system says the
  name isn't found, the server looks up `example.com.` too, and if that
  also fails it's a timeout: DNS is down, and the check from away goes on
  without the lookup. Neither lookup changes the shared
  [DNS problem](ops.md#health), as the home's own DNS may answer for
  Bosh's name alone. For a reverse proxy, a
  name that leads only to public addresses outside the home's known set
  is a caution in Settings, never a failure or an alert: a service in front
  of the server may stand there. A local answer can be split
  DNS. Finding the name alone never proves the connection works. Health shows the last result
  ([ops.md](ops.md#health)); `away_unreachable` tells administrators once
  every check has failed for a day (not counting time the server
  was off), and is over once the name is found or
  isn't looked up any more. Changing the address starts the day again but
  doesn't end the alert ([notifications.md](notifications.md#for-administrators)).
- **The relay's check can't be turned on anyone else.** Anyone can make an
  iroh key, so a limit per asking key alone would let many keys use the
  relay to flood a site. The relay first fetches only the small signed
  answer, at most 4 KiB; it runs the 10 MB speed test only once the
  signature proves the address is the asking server's, and only against
  that server's own check address. It also limits checks per address
  checked (a few an hour), whoever asks, fetches only public addresses,
  and follows no redirects.

#### Through a proxy Bosh doesn't trust

Built (SEC5d). When a phone's request comes with forwarded
headers from a peer that isn't named, the server can't tell a phone at
home from one away, so the check doesn't run and can't pass.

- **When it's known.** Before any phone: this browser's own request came
  that way, or a nearby peer was noticed in the last day, as [the
  suggestion](#named-proxies) has it. Settings then asks about that proxy
  first, but still offers the check: another device nearby may have sent
  the headers. For certain, when the phone opens the check: its own request
  decides. One that came another way is checked as usual, and its pass
  stands whatever else is noticed.
- **The phone's attempt** doesn't use up the id or the code, as one from
  home doesn't. Nothing is downloaded. The phone is told to go back to
  Settings, then to turn Wi-Fi off and check again. It isn't given the
  proxy's address.
- **The result is kept**, with the proxy's address: neither passed nor
  failed, so it never counts toward `away_unreachable`. It ends once
  that proxy is on the list, however it got there, or after a day.
- **Trusting it** follows [Named proxies](#named-proxies)' rules: the owner
  alone, one on the internet only in Reverse proxies, which asks again (it
  may be a service the owner put in front of Bosh, not a proxy they run),
  and where the configuration sets the list, there. Trusted from the
  check, it goes on with it: the code that's open, its 10 minutes started
  again, else a new one. The 10 minutes start again only when the owner
  trusts the proxy that code's own phone came through, and once for each
  phone that does.
- **A pass kept from before** this was built doesn't say how its phone
  arrived. While an unnamed proxy is noticed, it's shown as proving
  nothing. Trusting any proxy in Settings drops it for good, as its phone
  may have come through that one; so does a configured list that names one
  noticed since (the last eight are kept).
- **Outside taken for home** is a different failure: that request carries
  no forwarded header and comes from an address at home, such as Docker
  Desktop's. There's no proxy to trust, so its fix is where the proxy runs.

DESIGN.md has [the states and their words](../DESIGN.md#checking-through-a-proxy-bosh-doesnt-trust).

#### Through a trusted proxy that sends no address

Built (SEC5d). A named proxy that gives no address for the
phone leaves it at `100::` ([Named proxies](#named-proxies)), which counts
as away everywhere. That's the safe answer for what an outsider may do, but
it proves nothing here: a phone at home gets it too. So when the phone that
opens the check is at `100::`, the check doesn't run and can't pass.

- **The phone's attempt** is treated as one through a proxy Bosh doesn't
  trust: the id and the code aren't used up, nothing is downloaded, and the
  phone is told only to go back to Settings, then to turn Wi-Fi off and
  check again. It isn't given the proxy's address.
- **The result is kept**, with the address of the proxy that connected, as
  its own outcome: neither passed nor failed, so it never counts toward
  `away_unreachable`. It ends with the next check's result, once that
  proxy is off the list, or after a day. Off the list, a proxy that sends
  some other forwarded header is noticed and asked about as [one Bosh
  doesn't trust](#through-a-proxy-bosh-doesnt-trust). One that sends none
  can't be told from a device at its address, so it's not asked about.
- **A pass kept from before** Bosh asked where its phone was may have come
  through such a proxy. The first request at Bosh's address that a named
  proxy gives no address for sets that pass aside: it's shown as proving
  nothing, until the next check's result.
- **The fix is the proxy's**: Settings says to set it to send the phone's
  address in `X-Forwarded-For`, then check again, whether it sent no header
  or one with no usable address. Nothing changes in who's trusted, so
  it's the same for every administrator and wherever the list is set.
- **Everything else at `100::`** stays as it is: such a request still
  counts as away for sign-in, quality and Jellyfin apps.

DESIGN.md has [its words](../DESIGN.md#a-trusted-proxy-that-doesnt-say-where-the-phone-is).

### From home

That devices at home reach Bosh's address directly, not out to the
internet and back. The server learns its home's public addresses from its
iroh endpoint's reports ([pairing.md](pairing.md); not built yet) and from
the check from home, when a browser at home came the long way (it keeps
the last four; not an address a proxy hides: one a named proxy didn't
forward, or a public proxy's edge Bosh doesn't name); a request at Bosh's address that arrives from one of them, or from
a relay (Funnel's, or the away relay's) for a device whose own address is
the home's, came the long way.

- **This browser**: from a browser at home, Settings fetches the signed
  answer at Bosh's address itself and the server says how it arrived:
  directly (from the home network, or through a named proxy passing on a
  home address), the long way, or through a proxy Bosh doesn't trust.
  Over Tailscale, Bosh checks the peer's current direct endpoint with
  the local service. The address must be one of the peer's Tailscale
  addresses in `status`, `CurAddr` must be on the home's own network,
  outside container bridges, and then the node id must match `whois`. One
  answer serves every device for five seconds, or one second for a device
  it gives no direct endpoint, as a connection often starts through a
  relay. When a question fails, the last answer stays until it's
  ten seconds old. A relay, a missing answer or an endpoint
  elsewhere counts as away and the check says "Over Tailscale". So does
  every Tailscale device while Bosh runs in a container's bridge network
  (sharing a Tailscale container's network among them), where it can't
  see the home's networks to tell one.
  This check grants no sign-in rights.
  Through a named proxy that gives no address for the browser, it can't
  tell either: the check says so, neither passed nor failed, and the result
  ends as [the phone's](#through-a-trusted-proxy-that-sends-no-address)
  does. Settings opened through that proxy may still run it, though the
  browser may be away, so no address is learned from it as the home's.
  A browser away from home is told to run it from
  home; one that can't open the name at home fails with the same fixes as
  the long way.
- **Every device, all the time**: the server notes requests at Bosh's
  address that came the long way, by device (each at most once a minute),
  and Settings names them as they come ("The living room TV and Priya's
  iPad did too", this week). A check from home that passes clears them:
  they came before the fix.
- **The fixes**, for the way in use: the home's DNS pointing the name at
  the server or its proxy (a router's or Pi-hole's local DNS), the
  router's NAT loopback (requests then come from the router, at home),
  Tailscale on the device; for a proxy Bosh doesn't trust, trusting it
  ([Named proxies](#named-proxies)).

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

When it's built, it must keep an at-home path, for [one address](#one-address):
the server holds its relay address's certificate itself, so the home's
DNS can point the name at the server, and streams at home don't go
through the relay.

## Being on the internet

Any way but home only and Tailscale puts the server's sign-in on the
internet. That is what accounts.md is built for, and the setup says so:

- Passwords are rate limited and attacks reported
  ([accounts.md](accounts.md#passwords)); two-step sign-in is offered to
  administrators as the address is saved.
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
  the phone check reports the right server; a check id works once and
  expires; a request from the home's public address counts as the long
  way, and one from a home address through a named proxy as direct; behind a named proxy (Caddy,
  and Tailscale Serve), the server sees each client's own address,
  `/Users/Public` lists no one, and wrong passwords from one client don't
  lock out another. The relay's own tests are in
  [considered/away-relay.md](considered/away-relay.md#testing).
- **On devices**: Swiftfin and Infuse on an iPhone on a mobile network,
  through Tailscale Funnel, as part of phase 1d's done-when.
