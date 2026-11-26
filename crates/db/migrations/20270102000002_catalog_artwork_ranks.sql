-- The `catalog` part: a provider's pictures ranked within their kind, so
-- the best of each is 0, and finding the pictures to fetch reads only the
-- few shown that may be taken over from (catalog.md#artwork).

-- Ranks were the place in the provider's whole listing, every kind
-- together: each listed picture takes its place among its own kind. One
-- shown that the provider no longer lists stays last (the largest rank).
UPDATE artwork SET rank = ranked.place
FROM (SELECT id AS this, row_number() OVER (PARTITION BY work_id, kind ORDER BY rank, id) - 1 AS place
      FROM artwork WHERE source = 'provider' AND rank != 9223372036854775807) AS ranked
WHERE artwork.id = ranked.this;

-- A provider's picture shown that isn't its best: the best may be
-- fetched to take over from it.
CREATE INDEX artwork_to_take_over ON artwork (id) WHERE chosen = 1 AND source = 'provider' AND rank != 0;

-- The provider's best of a work's kind.
CREATE INDEX artwork_by_provider_rank ON artwork (work_id, kind, rank, id) WHERE source = 'provider';
