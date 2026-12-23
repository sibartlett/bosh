-- Where each profile is in each edition, with how long it lasts: the
-- duration recorded as it played or, when that's missing, the saved copy's,
-- only while the copy is still of the same work and edition
-- (catalog.md#peoples-data). The one place that rule is written. A subquery
-- rather than a join: a copy is read only when the duration is missing, and
-- only for the rows a query keeps.
CREATE VIEW resume_places AS
SELECT p.profile_id, p.work_id, p.edition_key, p.position, p.copy_id, p.updated,
       CASE WHEN p.duration > 0 THEN p.duration
            ELSE (SELECT c.duration FROM copies c WHERE c.id = p.copy_id AND c.work_id = p.work_id
                  AND c.edition_key = p.edition_key AND c.duration > 0) END AS duration
FROM progress p;
