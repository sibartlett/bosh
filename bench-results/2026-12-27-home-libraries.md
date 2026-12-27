# Home across many libraries, 2026-12-27

PERF25, part of #1071. [Run instructions](README.md#home-across-many-libraries).
The [baseline](2026-12-27-home-libraries-before.jsonl) uses `c64b05d38` with
the benchmark in `ecb55d772`. The [second run](2026-12-27-home-libraries-after.jsonl)
uses `ecf3e7a7b`. Both builds use Rust 1.99.1 in release mode,
16 code generation units and no link-time optimization, on a ten-processor
Apple silicon Mac with macOS 27.2.1.

## Workload

Each run makes three temporary databases. Each has one TV library with
12 shows of four episodes each. Every other library has 48 movies. After
the first two movie libraries, each new one has 12 films in common with
the first and 36 of its own. The files share fingerprints so the catalog
groups copies as it would on a scan.

Both profiles have watched and partly watched titles and a list. The
administrator sees everything. The other profile has an age limit of
12, which hides the fourth episode of every show and some movies. It
cannot access the last library. It puts TV first and hides the second
movie library from Home.
The test keeps show watch states and gathers database statistics.

- **Default** keeps Recently Added and Top Unwatched on Home as each
  library starts out. The 50 pins fill up at 25 libraries. Top Unwatched
  merges into one row.
- **Recent** keeps up to 49 Recently Added rows and a manual collection
  of 20 films that overlap My List. Both layouts keep all visible
  libraries eligible for the carousel, even those without pins.

The times below are median milliseconds for nine batches after one warm-up
request per profile and layout. The API router uses test authentication,
real profile limits and local SQLite. Eight clients ask for the same Home
together on the same pool of ten readers. The test polls them in one
task on a four-thread runtime. SQLite readers run on their own threads. Each
sample ends when all response bodies arrive. These timings exclude the
network and rendering. No NAS or physical player was tested.

## Results

With 100 libraries and the default pins, a single Home request took
23 ms for the administrator and 58 ms for the limited profile, down
from 182 and 636 ms. Both profiles also saw shorter waits with the
Recent pins at 25 and 100 libraries. At five libraries, eight requests
for the default layout finished sooner. The Recent layout was up to
1.06 ms slower, for a single administrator request. These runs measure
the changes together. The test has no timing threshold.

| Libraries | Pins | Profile | Recent rows | One before | One after | Eight before | Eight after |
|---:|---|---|---:|---:|---:|---:|---:|
| 5 | Default | Admin | 5 | 11.33 | 11.53 | 41.25 | 32.62 |
| 5 | Default | Limited | 3 | 10.79 | 10.32 | 32.70 | 29.97 |
| 5 | Recent | Admin | 5 | 9.20 | 10.26 | 29.36 | 30.11 |
| 5 | Recent | Limited | 3 | 10.38 | 10.42 | 27.86 | 28.02 |
| 25 | Default | Admin | 25 | 52.62 | 14.72 | 301.77 | 69.54 |
| 25 | Default | Limited | 23 | 90.01 | 17.87 | 350.81 | 76.79 |
| 25 | Recent | Admin | 25 | 20.79 | 12.85 | 84.49 | 57.92 |
| 25 | Recent | Limited | 23 | 22.20 | 17.59 | 79.80 | 63.29 |
| 100 | Default | Admin | 25 | 181.87 | 22.71 | 1075.90 | 82.91 |
| 100 | Default | Limited | 24 | 635.86 | 57.89 | 1765.74 | 154.36 |
| 100 | Recent | Admin | 49 | 51.80 | 24.64 | 165.65 | 108.90 |
| 100 | Recent | Limited | 48 | 78.36 | 58.23 | 268.47 | 165.68 |

All 24 comparisons matched on the SHA-256 digest of the complete
response, total rows, Recently Added rows and cards in rows. Each of
the 81 timed responses per layout, profile and library count matched
its warm-up byte for byte, including row order, card fields and artwork.

I repeated the comparison in reverse order with the same binaries,
running the [changed build](2026-12-27-home-libraries-repeat-after.jsonl)
before the [baseline](2026-12-27-home-libraries-repeat-before.jsonl).
All digests and counts matched again. Every case at 25 and 100 libraries
was faster in both comparisons. At five libraries with Recent pins,
the single administrator request went from 9.66 to 9.46 ms on repeat.
Eight requests for the limited profile went from 27.71 to 29.10 ms.
There is no consistent speedup for that small layout.

## Where Home spends its time

- The general smart collection evaluator reads votes and watch states
  across the catalog for each movie library. Home now reads just the
  library's movies for the exact Top Unwatched rule in its own order.
  One query checks votes, progress, watch state and profile limits before
  taking the first 30. It returns the rating, sort title and ID used to
  merge collections. On a freshly migrated database, SQLite's query
  plan starts with the library in `library_works_by_added` and looks
  up each movie by ID. It still needs a temporary sort by rating.
  Shows, edited conditions and sort overrides still use the general
  evaluator. The specialized query adds a second place to maintain
  the movie rule. A test compares membership and merge keys against
  the general evaluator. Home encodes the profile limits once for
  these movie queries, and once for the carousel's arrival queries.
- Recently Added still takes a separate page per library. Home reads
  three at a time in profile order. This overlaps work at the cost of
  using up to two more readers than the old loop. A page of movies
  skips the check for shows' visible episode dates. For the limited
  profile with 100 libraries and Recent pins, that's one fewer query
  for each of 47 movie rows. With limits, a show can still need more
  pages to find the newest visible arrivals.
- The carousel used to start movie and show reads for every library
  together. It now starts at most three libraries at a time and stops
  once six first turns succeed. For example, if the first six of
  100 libraries each supply a different eligible movie, this takes 12
  initial queries instead of 200, plus any follow-up reads for shows.
  Empty libraries and duplicate titles can still make it read every
  library. That case can take longer as the batches wait for one
  another. At most six libraries need a place in the queue for
  another turn.
- My List and Because you watched reuse summaries when the libraries
  on Home and the profile's full access agree. A hidden library can
  still supply a playable copy. Pinned rows already shared cards, and
  the carousel and rows already shared Continue Watching and arrivals.
  Continue Watching has its own next-episode and resume rules. Featured
  cards use different artwork and their failure can leave Home intact.
  Both keep their own card reads.

The changes need no migration, new index or cache across requests.
