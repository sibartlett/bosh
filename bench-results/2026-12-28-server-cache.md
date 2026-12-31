# Should pull requests skip the server build cache?

TEST3, [#484](https://github.com/sibartlett/bosh/issues/484), December 28, 2026.

Keep the [Server workflow](../.github/workflows/server.yml) as it is. Restoring
the cache often takes longer than compiling and linking the remaining crates.
But skipping the restore means building **all** the crates. A single hosted
run without the cache beat its warm counterpart on both platforms. The runners
also ran the same tests much faster. Locally at `6a88e1b3e`, the job took
11m06s with a fresh snapshot and 20m45s without it. Neither comparison
establishes a repeatable win for skipping the cache on hosted runners.

## What a warm job costs

Five changes, each measured on its pull request and the push to `main`.
Each job restored both the exact dependency archive and incremental compiler
state. Values are independent medians in seconds. Job time includes setup,
the steps below and cleanup. It excludes queue time and other jobs.

| Runner | Event | Job (range) | Open mbx | Restore within open | Build and link | Run tests | Doc tests | Post mbx |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| macOS ARM64 | PR | 1,105 (1,070–1,291) | 341 | 335 | 229 | 432 | 55 | 1 |
| macOS ARM64 | Main | 1,154 (909–1,298) | 290 | 285 | 238 | 415 | 48 | 81 |
| Linux x86-64 | PR | 924 (810–1,007) | 467 | 464 | 129 | 313 | 14 | 0 |
| Linux x86-64 | Main | 966 (850–1,072) | 460 | 456 | 128 | 306 | 13 | 45 |

Only main saved incremental state. The PR post step took 0–1 seconds and
wrote no build cache. The difference between the job medians doesn't measure
the cost of saving. Even with the same archive, the runners varied.

| Runner | Event | Download target | Unpack target | Finish incremental restore |
| --- | --- | ---: | ---: | ---: |
| macOS ARM64 | PR | 144 | 147 | 44 |
| macOS ARM64 | Main | 97 | 144 | 45 |
| Linux x86-64 | PR | 45 | 239 | 34 |
| Linux x86-64 | Main | 44 | 344 | 45 |

The target archive was 7,416 MiB on macOS and 11,324 MiB on Linux.
On Linux, unpacking the same archive took 201–427 seconds. All five Linux PR
logs say the cache had no plan for a selective restore, so they unpacked it
all. The action starts downloading incremental state while it unpacks the
target. The last column counts only the time left after that unpack, including
any retry. In #1136's Linux PR and #1087's Linux push, the incremental key
changed during the restore. Each job logged one write failure in memory,
retried on disk and restored the newer state. These are warm jobs with retries.
The other 18 jobs had no Actions warnings. Separately, every macOS
build warned that the linker couldn't fit the unwind offsets for `bosh` and
the API and Jellyfin integration tests in the compact unwind table.

### Runs behind the medians

Each pair uses the same nextest profile and the same number of tests on each
side. The range is 5,003–5,009 on macOS and 5,013–5,019 on Linux across 74
binaries. Both sides used the same incremental snapshot except #1136 on
macOS and #1087 on Linux. #1136's Linux PR ran on AWS, the other Linux jobs
on Azure. The runner images were `macos-26-arm64` (20261215.0569.1) and
`ubuntu-26.04` (20261214.36.1). Summed passing test durations divided by
nextest's elapsed seconds give about three concurrent tests on macOS and four
on Linux, including the older comparison below.

| Change | PR run | Main run | macOS job, PR / main (s) | Linux job, PR / main (s) |
| --- | ---: | ---: | ---: | ---: |
| #1135 | 52401369015 | 52404806306 | 1,270 / 1,298 | 924 / 936 |
| #1136 | 52406235192 | 52409733094 | 1,291 / 1,154 | 886 / 1,072 |
| #1137 | 52412987578 | 52418590985 | 1,070 / 1,284 | 1,007 / 850 |
| #1138 | 52426911083 | 52429433852 | 1,080 / 909 | 810 / 966 |
| #1087 | 52428167718 | 52430867917 | 1,105 / 975 | 949 / 1,061 |

### Check against the next two changes

All four later runs restored the same dependency archives as above. Each
restored incremental state from `71f88d9f`. Times below are in seconds.

| Runner | Change and run | Job | Restore | Build and link | Run tests | Doc tests | Post mbx |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| macOS | #1141 PR 52444569973 | 1,214 | 291 | 401 | 413 | 54 | 0 |
| macOS | #1141 main 52447288297 | 1,485 | 340 | 482 | 460 | 57 | 93 |
| macOS | #1142 PR 52444643002 | 957 | 301 | 146 | 411 | 45 | 1 |
| macOS | #1142 main 52447702694 | 1,293 | 345 | 391 | 360 | 52 | 91 |
| Linux | #1141 PR 52444569973 | 923 | 430 | 178 | 268 | 10 | 1 |
| Linux | #1141 main 52447288297 | 1,001 | 434 | 200 | 272 | 11 | 50 |
| Linux | #1142 PR 52444643002 | 703 | 343 | 67 | 251 | 10 | 0 |
| Linux | #1142 main 52447702694 | 1,045 | 437 | 208 | 302 | 13 | 50 |

Keep #1142 out of the paired medians. Its PR ran before #1141 landed.
The push at `6a88e1b3e` includes both changes and runs ten more tests per
platform. Its Linux job also ran on Azure after the PR ran on AWS.

## What a miss costs

The audit used the main runs for #1135, #1136 and #1137 plus
`52387243947` and `52391024363`. They reproduce the audit's macOS medians
of 21m38s for the job, 5m51s to build and 7m50s to run. Opening mbx took
5m08s on macOS and 6m59s on Linux. Two pushes show why a cache hit alone
tells us little.

- In `52387243947`, both runners restored an older dependency archive and
  incremental state. Saving the new target and incremental state took a
  354-second post step on macOS and 256 seconds on Linux. The jobs took
  1,617 and 1,085 seconds respectively.
- In `52391024363`, Linux restored both parts and finished in 952 seconds.
  macOS restored the older target but missed incremental state. All 109
  incremental compilations started empty. Opening mbx took 251 seconds,
  building took 831 and the whole job took 1,925. Its 256-second post step
  warned that another job might be creating the target entry (ID `-1`).
  It saved incremental state.

### Skipping the restore on a pull request

The closest hosted comparison is [#1024](https://github.com/sibartlett/bosh/pull/1024)
and a [recovery test](https://github.com/sibartlett/bosh/actions/runs/51923821854)
that deliberately made the cache unavailable. The PR, main and manual run
used the same server sources (`crates` tree `3d8dde6cb`), lockfile, toolchain,
runner images and test commands. All six test jobs passed, with 4,813 tests
on macOS and 4,823 on Linux. The manual workflow's separate test of the old
setup failed. Warm jobs used mbx 2.5.1 from the cache. The manual jobs
used the same version from the verified download. Each retried it twice
and reported failed cache lookups, then built from scratch. Neither saved.

| Runner | Event and run | Job | Open mbx | Build and link | Run tests | Doc tests | Post mbx |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| macOS | PR 51916983331 | 1,364 | 299 | 514 | 450 | 49 | 1 |
| macOS | Main 51919506552 | 1,229 | 262 | 379 | 396 | 43 | 112 |
| macOS | Cold 51923821854 | 846 | 2 | 432 | 326 | 29 | 0 |
| Linux | PR 51916983331 | 882 | 257 | 218 | 359 | 14 | 1 |
| Linux | Main 51919506552 | 918 | 326 | 233 | 284 | 11 | 38 |
| Linux | Cold 51923821854 | 639 | 1 | 336 | 247 | 11 | 0 |

The cold jobs finished 518 and 243 seconds ahead of the respective PR jobs.
Test execution alone differed by 124 and 112 seconds. These differences
include runner variation. Neither difference predicts a saving on today's
code. In particular, #1138's warm macOS push opened mbx and built in 341
seconds combined, less than the older cold build alone.

The Disk left step gives a clue about what to measure next. On the same
server sources the warm jobs ended with 32 GiB in `target` on macOS and
47 GiB on Linux, against 7.1 and 8.7 GiB cold. Across the five more recent
pairs the warm trees reached 40 and 56 GiB. These are disk sizes after
testing, before mbx prunes the tree. The [pinned action's pruning
code](https://github.com/jdx/mr-boxington-action/blob/fa2438baea736deb5fc7c78eb80d1d1625f34bed/src/target-cache.ts#L46-L94)
can keep multiple hashes of a crate by name. The logs don't tell us how much
of each archive is unused. Compare a snapshot built from an empty target
with one carried across dependency changes before deciding what to omit.

### Local trial at `6a88e1b3e`

I simulated a PR skipping the restore locally. Both runs used verified
tools and a populated Cargo registry. One started with an empty target
and mbx store. The other restored a fresh snapshot and rebuilt a shared
crate and its dependents. Neither run transfers data to or from Actions.
Local elapsed time runs from the start of restore or the cold build through
the end of doc tests.

| Local job (s) | Restore | Build and link | Run tests | Doc tests | Elapsed |
| --- | ---: | ---: | ---: | ---: | ---: |
| Restore | 128 | 66 | 447 | 25 | 666 |
| Skip restore | 0 | 657 | 567 | 21 | 1,245 |

Both passed 5,019 tests with the same 19 skips and one passing doc test.
Two transcoder tests crossed nextest's 60-second slow threshold during the
cold run. Both builds had the same linker warning as CI. Test execution
varied by 120 seconds, so don't attribute the whole difference to caching.

The 3.54 GiB local archive came from the cold run. Creating it took 90
seconds outside the timed jobs. The warm build reused earlier state for
all 102 incremental compilations. Skipping the archive added 463 seconds
through linking, even counting the time to unpack it. This fresh snapshot
omits the registry and doesn't reproduce the accumulated hosted archive.

To repeat from the repository root on macOS ARM64, use Rust 1.99.1,
cargo-nextest 0.9.152, mbx 2.5.1 verified as in the workflow, BSD tar and
zstd. Use a new temporary directory for the trial. Run cold first to make
the snapshot, then warm, at the same paths. Use a fresh `BOSH_TEST_DB_DIR`
in each run. The trial used macOS 27.2.1, ten cores, four build jobs and
four test threads. Other builds were running, so use the times only to
check the scale of the tradeoff.

- Point `CARGO_TARGET_DIR` and `MBX_CACHE_DIR` at `target` and `mbx-cache`
  in the temporary directory. Use the test job's debug and backtrace
  settings. Set `CI=true`, `SQLX_OFFLINE=true`, `CARGO_BUILD_JOBS=4`,
  `CARGO_INCREMENTAL=0`, `MBX_EAGER_INCREMENTAL=1`, `MBX_SHARED_INCREMENTAL=0`,
  `MBX_SHARE_OUT_DIR=0`, `MBX_GC_AUTO=0` and `MBX_TARGET_VIEWS=0`. Leave
  `MBX_REMOTE_URL` empty.
- Run the workflow's build, run and doc commands with mbx. Put the
  binaries JSON in the temporary directory. Add `--test-threads 4` to
  `nextest run`. Time each command.
- Outside the timed jobs, archive only the trial's `target` and
  `mbx-cache/incremental` together with `tar` and `zstd -T2 -3`, then
  move the two trial directories aside. For the warm job time extraction
  with `zstd -dc` piped to `tar -xf -` and move the restored
  `target/debug/.fingerprint/db-*` directories aside to force the rebuild.
  Repeat the same commands. Check nextest's totals and mbx's count of
  compilations starting from earlier state.

### What to verify before changing CI

For the five warm PRs the median of opening mbx plus building **per job**
was 581 seconds on macOS and 596 on Linux. That's the time a fresh build
and its setup would have to beat if all other steps stayed equal.

Run both variants repeatedly on the same head, alternating their order on
each runner image, with the same concurrency and tests. Compare whole jobs
and warnings for hits, misses and the fallback when fetching mbx fails.
Keep the verified tool and its fallback, all five platforms and the
[main-only writes](../specs/practices.md#ci). This report changes no workflow,
so its own PR won't exercise the proposed bypass.

## Reproduce the hosted measurements

From the repository root with GitHub CLI signed in and `unzip` installed,
substitute any run number above. Later runs test macOS in two
jobs, `macos-arm64-api` and `macos-arm64-rest`: put those names in the commands. Use attempt 1 throughout. In particular,
the second attempt of `52412987578` reran only Windows. Run this while the
logs are available.

```sh
run=52418590985
api="repos/sibartlett/bosh/actions/runs/$run/attempts/1"
gh api "$api/jobs" --jq '
  .jobs[] | select(.name == "Tests (macos-arm64)" or .name == "Tests (linux-x86_64)")
  | ., .steps[] | [.name, .conclusion, .started_at, .completed_at] | @tsv'
logs=$(mktemp)
gh api "$api/logs" > "$logs"
for runner in macos-arm64 linux-x86_64; do
  echo "$runner"
  unzip -p "$logs" "*_Tests ($runner).txt" |
    grep -E -e 'Cache hit for|Cache Size:|Cache restored successfully|incremental state' \
      -e 'No mbx cache|Selective restore:|Restore only|Save step:|Saved mbx target cache' \
      -e '__eh_frame|[GM][[:space:]]+target|##\[warning\]'
done
rm "$logs"
```

Subtract start from completion for the job and each step. Use the mbx action
and its post step, Build test binaries (Cargo reports compilation and linking
together), Run test binaries and `mbx test --doc`. For a warm restore, use
these log timestamps in order, rounding each difference to the nearest second.

1. The target's `Cache hit for:` ending in the dependency digest. Ignore the
   compiler pages and source times. A hit for a restore key uses a fallback target.
2. The next `Cache Size:` ends the target download.
3. The next `Cache restored successfully` ends target extraction.
4. `Restored the incremental state from` ends the restore. Check the commit
   here, which can differ from the one the action began downloading.

Measure restore from 1 to 4. The rest of the opening step includes lookup,
source timestamps and setting up mbx. The compiler's object hit counts
exclude the archive transfers. Compare the post step with the save messages
to distinguish a write, a failed reservation and a restore-only job.
