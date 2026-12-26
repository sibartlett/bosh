# Saving browsing screens, 2026-12-26

PERF3 compares `2464bd4f7` with `optimization/browsing` in headless Chromium
159.0.8154.6 on macOS, with Node 22.23.1 and Bun 1.4.4. Times in milliseconds
cover the main thread from dispatching `pagehide` through the synchronous
local storage write. This isolates the save from requests and rendering.
Each invocation measures 21 runs after three warmups. The table gives
the middle of three invocations for each statistic, alternating revisions. At this precision, 0.0 means under 0.05 ms.

| Step | Before (median / p90) | After (median / p90) | Answers | Characters | Snapshot hash |
|---|---:|---:|---:|---:|---|
| Home | 0.3 / 0.4 | 0.2 / 0.3 | 1 | 108,614 | 73b3b897aa0884f1 |
| Browse | 2.9 / 3.9 | 2.8 / 3.1 | 22 | 1,496,158 | 6b2a0ae91fd576f0 |
| Next filter | 2.3 / 2.5 | 1.5 / 1.7 | 22 | 1,496,158 | 1a0716700b71a187 |
| Search | 2.3 / 2.4 | 1.5 / 1.5 | 29 | 1,458,419 | 3f8e591fa8ac6187 |
| Hover | 2.2 / 2.3 | 0.0 / 0.0 | 29 | 1,458,419 | 3f8e591fa8ac6187 |
| Open | 2.2 / 2.3 | 1.5 / 1.9 | 30 | 1,459,313 | b8f00badc47beced |
| Back | 2.1 / 2.3 | 1.4 / 1.6 | 30 | 1,459,313 | b8f00badc47beced |

Each run starts with an empty browser store. The client's query cache gets
eight Home rows, then 32 filtered library grids with two pages of 120 titles
each. This deliberately exceeds the [kept screens](../specs/web.md#kept-screens)
limit. One more filter measures the cost with the cache full. A search includes collections from eight libraries. The last three
steps fetch a title ahead, open it and return to Home. All answers are
synthetic. Hover now leaves no pending save. The first large save varied by a few
tenths of a millisecond in earlier runs, sometimes favoring the baseline.
The consistent savings were on subsequent saves.

The hashes matched at every step. They cover the stored JSON, including
order and the first page of each grid, with only `dehydratedAt` omitted.
Reused answers keep the time they were first serialized. A fixed clock
makes the other timestamps repeatable.

## Repeat

From the repository root, run the following in each revision. For the
baseline, first copy [web/bench](../web/bench/) from this change into
the same place in a clean checkout of `2464bd4f7`.

```sh
(cd web && bun install --frozen-lockfile)
(cd site && bun install --frozen-lockfile)
node site/node_modules/playwright-core/cli.js install chromium
(cd web && node bench/run.mjs)
```

Run the last command three times per revision. Compare the counts, lengths and hashes before comparing times. A hash that
changes between runs of one revision fails the script.
