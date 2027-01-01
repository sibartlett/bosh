-- Names keep the marks that make another letter now ("ガ" and "カ"), so the
-- keys kept of a guide's other names may not find the channels they did. They
-- can't be made again from here, and one that was the channel's own name's was
-- left out: guides with names in other scripts are due to be read again at once,
-- not up to 12 hours on.
UPDATE live_guides SET refreshed = refreshed - 12 * 3600000
WHERE connection_id IN (SELECT guide FROM live_guide_channels
                        WHERE other_keys GLOB '*[^ -~]*' OR name GLOB '*[^ -~]*');
