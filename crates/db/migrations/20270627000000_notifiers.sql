-- The mail audience survives disconnecting SMTP. The other audiences
-- and origins live in the corresponding connection's public settings.
CREATE TABLE notification_mail (audience TEXT NOT NULL);
INSERT INTO notification_mail VALUES ('off');
CREATE VIEW notification_services AS
 SELECT integration AS service,id, json_extract(config,'$.origin') AS origin,
 json_extract(config,'$.audience') AS audience, json_extract(config,'$.revision') AS revision
 FROM connections WHERE integration IN ('ntfy','discord')
 UNION ALL SELECT 'email',(SELECT id FROM connections WHERE integration='smtp' LIMIT 1),NULL,audience,NULL FROM notification_mail;

CREATE TABLE notification_targets (
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 service TEXT NOT NULL,
 profile BLOB REFERENCES profiles(id) ON DELETE CASCADE,
 nonce BLOB NOT NULL, sealed BLOB NOT NULL,
 failed INTEGER NOT NULL DEFAULT 0
);
CREATE UNIQUE INDEX notification_owner ON notification_targets(service,ifnull(profile,x''));
CREATE VIEW notification_routes AS
 SELECT s.service,s.id,s.origin,p.id AS profile,t.nonce,t.sealed,
 CASE WHEN s.service='email' THEN e.verified END AS address
 FROM notification_services s CROSS JOIN profiles p
 LEFT JOIN account_email e ON e.account_id=p.account_id
 LEFT JOIN notification_targets t ON t.service=s.service AND t.profile=p.id
 WHERE s.id IS NOT NULL AND (s.audience='everyone' OR (s.audience='admins' AND p.role IN (1,2)))
 AND ((s.service='email' AND p.main AND e.verified IS NOT NULL) OR t.id IS NOT NULL)
 UNION ALL SELECT s.service,s.id,s.origin,NULL,t.nonce,t.sealed,NULL
 FROM notification_services s JOIN notification_targets t ON t.service=s.service
 WHERE s.audience!='off' AND t.profile IS NULL;

ALTER TABLE notifications ADD COLUMN channel TEXT;
CREATE TABLE notification_outbox (
 story INTEGER NOT NULL REFERENCES notifications(id) ON DELETE CASCADE,
 service TEXT NOT NULL,
 shared INTEGER NOT NULL,
 due INTEGER NOT NULL, tries INTEGER NOT NULL DEFAULT 0, held INTEGER NOT NULL DEFAULT 0,
 PRIMARY KEY(story,service,shared)
);
CREATE TABLE notification_attempts (service TEXT NOT NULL, sent INTEGER NOT NULL);
CREATE INDEX notification_attempt_age ON notification_attempts(sent);
CREATE TRIGGER notification_target_removed AFTER DELETE ON notification_targets BEGIN
 DELETE FROM notification_outbox WHERE service=OLD.service AND shared=(OLD.profile IS NULL)
 AND (OLD.profile IS NULL OR story IN (SELECT id FROM notifications WHERE profile=OLD.profile));
END;
CREATE TRIGGER notification_origin AFTER UPDATE OF config ON connections WHEN NEW.integration IN ('ntfy','discord') BEGIN
 DELETE FROM notification_targets WHERE service=NEW.integration AND json_extract(OLD.config,'$.origin') IS NOT json_extract(NEW.config,'$.origin');
 DELETE FROM notification_outbox WHERE service=NEW.integration AND (json_extract(NEW.config,'$.audience')='off'
 OR (NOT shared AND json_extract(NEW.config,'$.audience')='admins' AND story IN
 (SELECT n.id FROM notifications n JOIN profiles p ON n.profile=p.id WHERE p.role NOT IN (1,2))));
END;
CREATE TRIGGER notification_role AFTER UPDATE OF role ON profiles WHEN NEW.role NOT IN (1,2) BEGIN
 DELETE FROM notification_outbox WHERE NOT shared AND story IN (SELECT id FROM notifications WHERE profile=NEW.id)
 AND service IN (SELECT service FROM notification_services WHERE audience='admins');
END;
CREATE TRIGGER notification_audience AFTER UPDATE ON notification_mail BEGIN
 DELETE FROM notification_outbox WHERE service='email' AND (NEW.audience='off' OR (NEW.audience='admins'
 AND story IN (SELECT n.id FROM notifications n JOIN profiles p ON n.profile=p.id WHERE p.role NOT IN (1,2))));
END;
CREATE TRIGGER notification_disconnect AFTER DELETE ON connections WHEN OLD.integration='smtp' BEGIN
 DELETE FROM notification_outbox WHERE service='email';
END;
CREATE TRIGGER notification_address AFTER DELETE ON account_email BEGIN
 DELETE FROM notification_outbox WHERE service='email' AND story IN
 (SELECT n.id FROM notifications n JOIN profiles p ON n.profile=p.id WHERE p.account_id=OLD.account_id);
END;

UPDATE notification_settings
SET choices=json_insert(choices,'$.kinds.backup_failed.email',json('true'))
WHERE json_type(choices,'$.kinds.backup_failed')='object';

UPDATE notification_settings
SET choices=json_insert(choices,'$.kinds.disk_low.email',json('true'))
WHERE json_type(choices,'$.kinds.disk_low')='object';

UPDATE notification_settings
SET choices=json_insert(choices,'$.kinds.connection_unhealthy.email',json('true'))
WHERE json_type(choices,'$.kinds.connection_unhealthy')='object';

UPDATE notification_settings
SET choices=json_insert(choices,'$.kinds.transcoder_down.email',json('true'))
WHERE json_type(choices,'$.kinds.transcoder_down')='object';
