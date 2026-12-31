# Live TV drift on two Apple TVs, December 31, 2026

- **Commit** `d717ed3d5` on `fix/live-pair-drift`, before the rebase and status fix
- **Installed as** Local debug build with timing instrumentation
- **Machine** Apple silicon Mac, macOS 27.2.1, M1 Max, 32 GB
- **Media** One silent synthetic live channel with one-second keyframes, no library or share
- **Clients** Two paired Apple TVs over AirPlay. The run did not record tvOS versions.

| [CLI-36](../specs/hand-checks.md) · Synchronized playback in several rooms | Result | Notes |
| --- | --- | --- |
| Live startup | Fail | Both runs exceeded the three-second goal. |
| Five minutes of playback | Fail | The steady median gap exceeded 5 ms. |
| Thirty minutes of playback | Pass | Steady playback met all three timing goals. |
| Pair status and 100 ms clock limit on hardware | Not run | The status fix came later. The TVs stayed inside the clock limit during steady playback. |
| Display and speaker timing | Not run | The test recorded playheads only. |

The [live pair pull request](https://github.com/sibartlett/bosh/pulls?q=is%3Apr+head%3Afix%2Flive-pair-drift)
records the remaining startup and hardware checks. Repeat the shorter
run to check whether the median stays below 5 ms across starts.

## Measured playback

A disposable server restricted playback to the two receivers and logged
positions and changes of speed. One provider connection served both TVs.
After each run the connection closed and both players returned to idle.

| Window | Usable samples | Within 20 ms | Median gap | 95th percentile | Peak | Outside 20 ms | Missing |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Five minutes | 2,983 / 3,000 | 97.29% | 7.02 ms | 9.96 ms | 152.01 ms | 8.1 s | 1.7 s |
| After the first 30 seconds | 2,692 / 2,700 | 100% | 6.98 ms | 9.05 ms | 19.92 ms | 0 s | 0.8 s |
| Thirty minutes | 17,973 / 18,000 | 99.421% | 3.09 ms | 7.41 ms | 214.11 ms | 10.4 s | 2.7 s |
| After the first 30 seconds | 17,677 / 17,700 | 99.994% | 3.04 ms | 7.15 ms | 20.74 ms | 0.1 s | 2.3 s |

Compare the playheads every 100 ms from scheduled release. Use the
midpoint of each request under 40 ms and interpolate between ready,
moving readings at most 500 ms apart with the same media origin.
Exclude jumps of 1.5 times elapsed time or more. Percentages use only
usable samples. Network asymmetry and interpolation introduce uncertainty.
The test measured neither rendered frames nor speaker output.

The first three continuous seconds within 20 ms began 9.3 s and 12.3 s
after release. Both starts missed the three-second goal. The shorter run
missed the steady median goal of 5 ms. The longer run met all three
steady timing goals. The two runs had two and three speed corrections
respectively, all during startup. Neither had a group hold.

Only the longer run exercised the new decision to skip a costly speed
change. At 12.724 s one TV was 22 ms ahead of the clock, the TVs were
9 ms apart and the estimated switch cost was 183 ms. Neither run tested
the 100 ms clock limit on hardware.

## Status replay

Both TVs still reported catching up at all 3,467 polls after the first
30 seconds of the longer run. In the final minute they were typically
about 47 and 52 ms ahead of the server.

An offline replay reconstructed offsets and rates from receiver replies
and speed commands. The new pair rule qualified at about 15.8 s, lost
sync at 7 min 31.6 s and regained it at 7 min 34.8 s. It qualified at
3,460 of those 3,467 polls and at 527 of 534 in the shorter run.
These estimates use the later status logic with reconstructed input.
The physical runs predate that change.
