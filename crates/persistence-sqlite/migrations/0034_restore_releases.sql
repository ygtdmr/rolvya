-- The release of a restore hold for one project (ADR 0056). The hold row stays: a project
-- is released only while every hold has a release for it, so a later restore holds again.
-- The evidence is the reconciliation the project Owner confirmed with a fresh proof.
CREATE TABLE controller_restore_releases (
 restore_id TEXT NOT NULL REFERENCES controller_restore_holds(restore_id),
 project_id TEXT NOT NULL REFERENCES human_project_bindings(project_id),
 action_id TEXT NOT NULL REFERENCES human_owner_proofs(action_id),
 actor TEXT NOT NULL REFERENCES human_users(user_id),
 evidence TEXT NOT NULL CHECK(json_valid(evidence) AND length(evidence)<=65536),
 evidence_sha256 TEXT NOT NULL CHECK(length(evidence_sha256)=64 AND evidence_sha256 NOT GLOB '*[^0-9a-f]*'),
 released_at INTEGER NOT NULL CHECK(released_at>=0),
 PRIMARY KEY(restore_id,project_id)
) STRICT;
CREATE TRIGGER controller_restore_release_consent BEFORE INSERT ON controller_restore_releases
WHEN NOT EXISTS(SELECT 1 FROM human_owner_actions a WHERE a.action_id=NEW.action_id AND a.state='pending'
  AND a.project_id=NEW.project_id AND a.actor=NEW.actor AND json_extract(a.payload,'$.type')='RestoreRelease'
  AND json_extract(a.payload,'$.evidence')=NEW.evidence_sha256)
 OR EXISTS(SELECT 1 FROM attempt_states s WHERE s.project_id=NEW.project_id AND s.state='admitted')
BEGIN SELECT RAISE(ABORT,'restore release requires Owner consent and finished work'); END;
CREATE TRIGGER controller_restore_release_update BEFORE UPDATE ON controller_restore_releases BEGIN SELECT RAISE(ABORT,'immutable restore release'); END;
CREATE TRIGGER controller_restore_release_delete BEFORE DELETE ON controller_restore_releases BEGIN SELECT RAISE(ABORT,'retained restore release'); END;
