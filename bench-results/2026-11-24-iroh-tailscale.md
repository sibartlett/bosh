# Measuring iroh: over Tailscale

This round was run on 2026-11-24 to cover what the
[second round](2026-11-23-iroh-round-2.md) left for later: iroh and TLS
between servers over a tailnet. It used the same program, method and
machines as the earlier rounds, except where this file says otherwise.
The raw results are in `bench-results/raw/2026-11-24.jsonl` (not
committed), labelled `over tailscale`.

## Setup

- **Tailscale 1.104.7** on all three machines.
  - On the Synology: the DSM package, with `tailscale configure-host` run
    as root at boot. That gives it a real `tailscale0` interface rather
    than userspace networking. Linux 4.4 has no WireGuard in the kernel,
    so `tailscaled` still encrypts in userspace.
  - On `bench-lan` and `bench-nat` (Linux 6.12): installed from Tailscale's
    packages.
- **Paths:** each path has Tailscale's own path between the two ends,
  checked with `tailscale ping`.
  - **The Synology ← `bench-lan`:** both on the home network.
    `tailscale ping` reported the path as direct, at 1 ms.
  - **The Synology ← `bench-nat`:** `bench-nat` is behind the Proxmox
    host's NAT. Tailscale punched through it to a direct path (via the
    Synology's LAN address), without its relays.
- **Forcing the tailnet:** iroh was given only the server's tailnet
  address (`--addr 100.x.y.z:7700 --relay none`), and TLS dialed the same
  address.
  - `tailscale0`'s byte counters on the client matched each run's
    throughput, so the traffic did go over the tailnet.
- **`tailscaled`'s CPU:** WireGuard's encryption costs CPU outside the bench
  program, so the runner also records `tailscaled`'s CPU on the server
  (`sidecar` in `hosts.json`), read from `/proc`.
  - It's averaged over the whole fetch, SSH and connection setup included.
    For the 10-second bulk runs it's a little low, perhaps by a tenth.
- **The Synology's own load:** it ran its usual services throughout. They
  used about half its CPU, with a 15-minute load average around 3.4. CPU
  is counted per process, so the cost per 100 Mbps holds. Throughput and
  player edges may be a little lower than on an idle machine.

## Results

### Cost on the Synology

Bulk transfer, 10 seconds per run. CPU is a share of one core: the bench
program plus `tailscaled`.

| Path | Transport | Streams | Mbps | Bench | `tailscaled` | Per 100 Mbps |
|---|---|---|---|---|---|---|
| Home network, no Tailscale (round 2) | iroh | 4 | 683 | 120 % | — | **18 %** |
| Home network, no Tailscale (round 2) | TLS | 4 | 935 | 18 % | — | 2 % |
| Tailnet, the Synology ← `bench-lan` | iroh | 1 | 416 | 108 % | 152 % | **62 %** |
| | iroh | 4 | 446 | 114 % | 161 % | **62 %** |
| | TLS | 1 | 803 | 15 % | 113 % | 16 % |
| | TLS | 4 | 886 | 16 % | 142 % | 18 % |
| Tailnet, the Synology ← `bench-nat` | iroh | 1 | 601 | 121 % | 81 % | **34 %** |
| | iroh | 4 | 510 | 103 % | 60 % | **32 %** |
| | TLS | 1 | 874 | 15 % | 135 % | 17 % |
| | TLS | 4 | 885 | 16 % | 137 % | 17 % |

### Players

Players at a steady rate, in steps of 30 seconds. Each number is the most
players that played with no stall.

| Path | 80 Mbps: TLS | 80 Mbps: iroh | 20 Mbps: TLS | 20 Mbps: iroh |
|---|---|---|---|---|
| Tailnet, ← `bench-lan` | 6 | 8 | 24 | 24 |
| Tailnet, ← `bench-nat` | 6 | 4 | 24 | 16 |

### Which path iroh picks when it's offered both

The Synology served `bench-lan`, which was given both the server's LAN
address and its tailnet address, in each order.

| Run | LAN address | Tailnet address | Which path the bytes took |
|---|---|---|---|
| 1 | Given first | Given second | The LAN, at 660 Mbps |
| 2 | Given second | Given first | The LAN, at 692 Mbps |

In both runs about 440 MB arrived on `eth0` and nearly nothing on
`tailscale0`. Given both, iroh takes the faster path, whatever the order.

## What it shows

1. **iroh over Tailscale costs the Synology 32–62 % of a core per
   100 Mbps.** That's above the pass mark of 25 %.
   - Each byte is encrypted twice in software: once in iroh's QUIC, and
     once in WireGuard, which this kernel can't do itself.
   - At a home's upload rates it still works. One 20 Mbps stream costs
     about 6–12 % of one core of four.
   - The players at 20 Mbps matched TLS on the home network's tailnet.
2. **Tailscale alone costs the Synology about 17 % of a core per
   100 Mbps**, almost all of it `tailscaled`, as TLS over the tailnet
   shows.
   - Anything sent over the tailnet pays this, including watching away
     from home through Tailscale (phase 1d's guide). One 20 Mbps stream
     costs about 3.5 % of a core.
3. **Servers on one home network pay none of it.** iroh picks the LAN
   path over the tailnet address whichever comes first. So the cost
   applies only to pairings with nothing but the tailnet between them:
   - "Private networks only" across homes;
   - homes that Tailscale can punch through and iroh can't.
4. **The two tailnet paths differ, and this round doesn't explain why.**
   - Through the NAT, `tailscaled` spent half as much CPU per megabit
     carrying iroh, yet iroh carried fewer players: 16 rather than 24 at
     20 Mbps.
   - The paths differ in which machine sends through the NAT, and in
     the client's kernel and Tailscale install.
   - One run each, with the Synology under its usual load. A repeat
     would tell noise from a real difference.

## What changes

- **No change to the transport or its defaults.** iroh already prefers a
  path off the tailnet when it has one.
- **[pairing.md](../specs/pairing.md#connections) says what a tailnet costs**
  on a NAS whose kernel has no WireGuard. Settings → Network says so too,
  for "Private networks only".
- **The pass mark stays as it is.** It's about iroh's own cost, which this
  round doesn't change. A tailnet-only pairing on such a NAS is above it,
  and that's now documented rather than hidden.

## Still not covered

- **Real NATs between homes,** and carrier-grade NAT on both ends: in
  the phase 4 beta.
- **Tailscale between two homes**, compared with iroh's own direct path
  for the same pair of servers: which path iroh picks there, and at what
  cost. Also in the phase 4 beta.
- **A repeat of the tailnet runs** on an idle Synology, for the difference
  between the two paths (point 4).
