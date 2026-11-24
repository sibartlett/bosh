# Measuring iroh: over Tailscale

This round was run on 2026-11-24 to cover what the
[second round](2026-11-23-iroh-round-2.md) left for later: iroh and TLS
between servers over a tailnet. It used the same program, method and
machines as the earlier rounds, except where this file says otherwise.
The raw results are in `bench-results/raw/2026-11-24.jsonl`, which isn't
committed:

- **The results below:** labels ending in `over tailscale, bound`.
- **The first, unbound runs:** labels ending in `over tailscale`, plus
  three smoke tests labeled `synology-ts<-bench-lan-ts`. They show iroh
  leaving the tailnet (below), and aren't tailnet results.
- **The path-choice runs:** labeled `both addrs, …`.
- **The check that `--bind` holds:** labeled `bind check`.

## Setup

- **Tailscale 1.104.7** on all three machines.
  - **The Synology:** the DSM package, with `tailscale configure-host` run
    as root at boot. That gives a real `tailscale0` interface rather than
    userspace networking. Linux 4.4 has no WireGuard in the kernel, so
    `tailscaled` still encrypts in userspace.
  - **`bench-lan` and `bench-nat`** (Linux 6.12): Tailscale's packages.
- **Paths:** both are direct by `tailscale ping`, without Tailscale's
  relays.
  - **The Synology ← `bench-lan`:** both on the home network, 1 ms
    apart.
  - **The Synology ← `bench-nat`:** `bench-nat` is behind the Proxmox
    host's NAT, which Tailscale punched through.
- **Held to the tailnet:** both ends bind to their tailnet address only
  (`--bind`, new in this round). TLS dials the server's tailnet address.
  - Over a 60-second iroh run, `tailscale0`'s byte counter on the client
    matched the throughput: 3,470 MB at 444 Mbps.
  - Without `--bind`, iroh doesn't stay on the tailnet (below).
- **`tailscaled`'s CPU:** WireGuard's encryption costs CPU outside the bench
  program, so the runner also records `tailscaled`'s CPU on the server,
  read from `/proc`.
  - It's averaged over the whole fetch, SSH and connection setup included,
    so a little low.
  - The raw lines name it `sidecar_cpu_pct` for the `bench-lan` runs and
    `sidecar_cpu_pct_whole_fetch` for the `bench-nat` runs, after the runner
    was fixed between the two.
- **The Synology's own load:** it ran its usual services throughout. They
  used about half its CPU, with a 15-minute load average around 3.4.
  - CPU is counted per process, so the cost per 100 Mbps holds.
  - Throughput and the player counts may be lower than on an idle
    machine, for TLS and iroh alike.

## Results

### Cost on the Synology

Bulk transfer, 10 seconds per run. CPU is a share of one core: the bench
program plus `tailscaled`.

| Path | Transport | Streams | Mbps | Bench | `tailscaled` | Per 100 Mbps |
|---|---|---|---|---|---|---|
| Home network, no Tailscale (round 2) | iroh | 4 | 683 | 120 % | — | **18 %** (19 % over round 2's runs) |
| Home network, no Tailscale (round 2) | TLS | 4 | 935 | 18 % | — | 2 % |
| Tailnet, the Synology ← `bench-lan` | iroh | 1 | 455 | 117 % | 166 % | **62 %** |
| | iroh | 4 | 432 | 109 % | 155 % | **61 %** |
| | TLS | 1 | 875 | 15 % | 131 % | 17 % |
| | TLS | 4 | 888 | 16 % | 137 % | 17 % |
| Tailnet, the Synology ← `bench-nat` | iroh | 1 | 308 | 82 % | 118 % | **65 %** |
| | iroh | 4 | 321 | 85 % | 124 % | **65 %** |
| | TLS | 1 | 855 | 16 % | 118 % | 16 % |
| | TLS | 4 | 879 | 17 % | 133 % | 17 % |

### Players

Players at a steady rate, in steps of 30 seconds. Each number is the most
players that played with no stall.

| Path | 80 Mbps: TLS | 80 Mbps: iroh | 20 Mbps: TLS | 20 Mbps: iroh |
|---|---|---|---|---|
| Home network, no Tailscale (round 2, steps of 60 s) | 11 | 8 | 24 | 24 |
| Tailnet, ← `bench-lan` | 6 | 4 | 32 | 12 |
| Tailnet, ← `bench-nat` | 6 | 4 | 24 | 16 |

### iroh leaves the tailnet when it can

**Unbound runs.** In these, the server listened on every address, and the
client was given only the server's tailnet address. iroh still learned
the server's other addresses from it and moved to a faster path.

- **On the home network:** in the player runs, `tailscaled` on the Synology
  used 1–3 % of a core while about 700 Mbps moved. In the bound runs it
  used 70–115 %. The 10-second bulk runs had mostly not moved yet:
  `tailscaled` was at 152–161 %.
- **Through the NAT:** `bench-nat` can reach the Synology's LAN address
  from behind its NAT. The unbound bulk runs there were faster, at 510–601
  Mbps, and used half as much `tailscaled`. They had partly moved off the
  tailnet.

**Path-choice runs.** Here `bench-lan` was given both the Synology's LAN
address and its tailnet address, in each order. In both runs about
440 MB arrived without passing `tailscale0`, at 660 and 692 Mbps: the LAN
path, whatever the order.

## What it shows

1. **Over a tailnet alone, iroh costs the Synology 61–65 % of a core per
   100 Mbps, and carries fewer players than TLS.**
   - Each byte is encrypted twice: once in iroh's QUIC, and once in
     WireGuard, which this kernel can't do itself.
   - It's more than the two costs added together:
     - iroh's own share rises from 18–19 % to 26–28 %, in the tailnet's
       smaller packets (1,280 bytes);
     - `tailscaled` spends 34–38 % per 100 Mbps on iroh's traffic, against
       15–17 % on TLS's (point 2).
   - At 20 Mbps, iroh carries 12–16 players where TLS carries 24–32,
     that is 38–67 %.
   - Both are short of the pass marks for iroh's own path: under 25 % per
     100 Mbps, and 80 % of TLS's players.
   - At a home's upload rates it still works. One 20 Mbps stream costs
     about an eighth of one core of four, and 12 players is 240 Mbps,
     more than most homes send.
2. **`tailscaled` costs about twice as much per byte for UDP as for TCP.**
   - **For TCP**, Tailscale costs the Synology about 17 % of a core per
     100 Mbps, almost all of it `tailscaled`, as TLS over the tailnet
     shows. Watching away from home through Tailscale, which phase 1d's
     guide covers, pays this: one 20 Mbps stream is about 3.5 % of a core.
   - **For iroh's UDP**, it's 34–38 %.
   - The likely reason is that the kernel hands `tailscaled` TCP's
     segments joined into large ones, and UDP's one packet at a time. This
     round doesn't show that directly.
3. **iroh avoids the tailnet when it has another way to the same server.**
   - Given more than one address, it takes the faster path.
   - Given only the tailnet address, it learns the others from the server
     and moves to them mid-connection.
   - So between servers on one home network, the cost above isn't paid.
   - It falls on pairings with nothing but the tailnet between them:
     "Private networks only" across homes, or homes that Tailscale can
     punch through and iroh can't.
   - Between two homes, which path iroh picks isn't measured here.

## What changes

- **No change to the transport or its defaults.** iroh already moves off
  the tailnet when it has another path, and a tailnet-only pairing works
  at a home's rates.
- **[pairing.md](../specs/pairing.md#connections) says what a tailnet costs**
  on a NAS whose kernel has no WireGuard. "Private networks only" says so
  too.
- **The pass marks stay as they are.** They measure iroh's own path. A
  tailnet-only pairing on such a NAS is short of them, and is now
  documented rather than hidden.
- **`iroh-bench`:**
  - gains `--bind`, on both ends, for runs over one path;
  - the runner records a process's CPU beside the measurement
    (`tailscaled`).

## Still not covered

- **Real NATs between homes,** and carrier-grade NAT on both ends: in
  the phase 4 beta.
- **Tailscale between two homes,** and which path iroh takes there: also
  in the phase 4 beta.
- **A repeat on an idle Synology.** The tailnet's two paths differ for
  iroh, though not for TLS:
  - through the NAT, iroh's bulk runs were about a third slower (308–321
    Mbps against 432–455);
  - its players differ by a step either way.

  The paths differ in which machine sends through the NAT, and in the
  client's kernel and Tailscale install. One run each, on a Synology under
  its usual load, can't say which, or whether it's noise.
