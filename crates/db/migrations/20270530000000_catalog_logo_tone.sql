-- A logo's tone (catalog.md#artwork): `light` or `dark`, read once from
-- its pixels when it's kept; NULL until then.
ALTER TABLE artwork ADD COLUMN tone TEXT CHECK (tone IN ('light', 'dark'));
-- A provider's logo's language tier (0 the library's language, 1 the
-- work's original language, 2 any) and its place in the provider's own
-- order, from 0. `rank` is that order with light logos put first within a
-- tier; NULL for every other picture, and for logos kept before these
-- were, which keep their rank until the work's next refresh.
ALTER TABLE artwork ADD COLUMN tier INTEGER;
ALTER TABLE artwork ADD COLUMN listed INTEGER;

-- Logos kept without a tone: read by the artwork job.
CREATE INDEX artwork_toneless ON artwork (id) WHERE kind = 'logo' AND blob IS NOT NULL AND tone IS NULL;

-- A tone is of the picture kept: one whose blob changes, or goes, has its
-- tone read again, unless the same write gave it one.
CREATE TRIGGER artwork_tone_goes_with_the_blob
AFTER UPDATE OF blob ON artwork
WHEN NEW.blob IS NOT OLD.blob AND NEW.tone IS NOT NULL AND NEW.tone IS OLD.tone
BEGIN
    UPDATE artwork SET tone = NULL WHERE id = NEW.id;
END;
