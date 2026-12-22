-- A mail server the server's environment sets has no row in `connections`:
-- a start that finds it set writes its id here, and one that doesn't
-- clears it. Notifications then go through it rather than the one saved.
ALTER TABLE notification_mail ADD COLUMN configured BLOB;
DROP VIEW notification_services;
CREATE VIEW notification_services AS
 SELECT integration AS service,id, json_extract(config,'$.origin') AS origin,
 json_extract(config,'$.audience') AS audience, json_extract(config,'$.revision') AS revision
 FROM connections WHERE integration IN ('ntfy','discord')
 UNION ALL SELECT 'email',coalesce(configured,(SELECT id FROM connections WHERE integration='smtp' LIMIT 1)),NULL,audience,NULL
 FROM notification_mail;
-- The mail server used until now isn't any more, so nor is its outage one
-- to say has ended.
CREATE TRIGGER notification_mail_server AFTER UPDATE OF configured ON notification_mail BEGIN
 DELETE FROM notification_failures WHERE kind='connection_unhealthy'
 AND (subject=OLD.configured OR subject IN (SELECT id FROM connections WHERE integration='smtp'));
END;
-- As disconnecting one saved does.
CREATE TRIGGER notification_unset AFTER UPDATE OF configured ON notification_mail
 WHEN NEW.configured IS NULL AND NOT EXISTS (SELECT 1 FROM connections WHERE integration='smtp') BEGIN
 DELETE FROM notification_outbox WHERE service='email';
END;
