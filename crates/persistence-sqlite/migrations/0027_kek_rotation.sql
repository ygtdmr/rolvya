-- RC-08: rotation of the key-encryption key only. Version 1 is the installation key
-- in controller_installation; it also remains the HMAC integrity root and is never
-- changed here. No key material is stored in this database.
CREATE TABLE controller_kek_versions (
 key_version INTEGER PRIMARY KEY CHECK(key_version BETWEEN 2 AND 256),
 state TEXT NOT NULL CHECK(state IN ('pending','staged','active','retired','abandoned')),
 key_id BLOB UNIQUE CHECK(length(key_id)=16),
 verifier BLOB CHECK(length(verifier)=32),
 kit_sha256 BLOB CHECK(length(kit_sha256)=32),
 CHECK((key_id IS NULL)=(verifier IS NULL)),
 CHECK(state<>'pending' OR (key_id IS NULL AND kit_sha256 IS NULL)),
 CHECK(state NOT IN ('staged','active','retired') OR key_id IS NOT NULL),
 -- A key becomes usable only after a recovery kit holding it was read back.
 CHECK(state NOT IN ('active','retired') OR kit_sha256 IS NOT NULL)
) STRICT;
CREATE UNIQUE INDEX controller_kek_one_active ON controller_kek_versions(state) WHERE state='active';
CREATE UNIQUE INDEX controller_kek_one_open ON controller_kek_versions((1)) WHERE state IN ('pending','staged');
CREATE TRIGGER controller_kek_insert BEFORE INSERT ON controller_kek_versions WHEN
 NEW.state<>'pending' OR NOT EXISTS(SELECT 1 FROM controller_installation WHERE state='ready')
 OR NEW.key_version<>coalesce((SELECT max(key_version) FROM controller_kek_versions),1)+1
BEGIN SELECT RAISE(ABORT,'invalid key rotation start'); END;
CREATE TRIGGER controller_kek_transition BEFORE UPDATE ON controller_kek_versions WHEN
 NEW.key_version<>OLD.key_version OR NOT (
  (OLD.state='pending' AND NEW.state='staged' AND NEW.kit_sha256 IS NULL) OR
  (OLD.state='staged' AND NEW.state='staged' AND NEW.key_id=OLD.key_id AND NEW.verifier=OLD.verifier AND NEW.kit_sha256 IS NOT NULL) OR
  (OLD.state='staged' AND NEW.state='active' AND NEW.key_id=OLD.key_id AND NEW.verifier=OLD.verifier AND NEW.kit_sha256 IS OLD.kit_sha256) OR
  (OLD.state='active' AND NEW.state='retired' AND NEW.key_id=OLD.key_id AND NEW.verifier=OLD.verifier AND NEW.kit_sha256 IS OLD.kit_sha256
   AND EXISTS(SELECT 1 FROM controller_kek_versions WHERE state='staged' AND kit_sha256 IS NOT NULL)) OR
  (OLD.state IN ('pending','staged') AND NEW.state='abandoned' AND NEW.key_id IS OLD.key_id AND NEW.verifier IS OLD.verifier AND NEW.kit_sha256 IS OLD.kit_sha256)
 )
BEGIN SELECT RAISE(ABORT,'invalid key rotation transition'); END;
CREATE TRIGGER controller_kek_no_delete BEFORE DELETE ON controller_kek_versions
BEGIN SELECT RAISE(ABORT,'retained key version'); END;

-- Host request and event kinds. Every existing row keeps its bytes and sequence.
CREATE TABLE controller_operator_requests_rc08 (
 request_id TEXT PRIMARY KEY CHECK(length(request_id)=64),
 kind TEXT NOT NULL CHECK(kind IN ('setup','enrollment','binding','key_export','key_rotation')),
 payload TEXT NOT NULL CHECK(length(payload)<=16384 AND json_valid(payload)),
 commitment BLOB NOT NULL CHECK(length(commitment)=32),
 service_uid INTEGER NOT NULL CHECK(service_uid>0),
 created_at INTEGER NOT NULL CHECK(created_at>=0),
 expires_at INTEGER NOT NULL CHECK(expires_at>created_at AND expires_at<=created_at+600)
) STRICT;
CREATE TABLE controller_operator_evidence_rc08 (
 request_id TEXT PRIMARY KEY REFERENCES controller_operator_requests_rc08(request_id),
 proof TEXT NOT NULL CHECK(length(proof)<=8192 AND json_valid(proof)),
 verifier BLOB NOT NULL CHECK(length(verifier)=32),
 evidence_sha256 TEXT NOT NULL CHECK(length(evidence_sha256)=64),
 recorded_at INTEGER NOT NULL CHECK(recorded_at>=0)
) STRICT;
CREATE TABLE controller_operation_events_rc08 (
 sequence INTEGER PRIMARY KEY AUTOINCREMENT,
 request_id TEXT NOT NULL CHECK(length(request_id) BETWEEN 1 AND 64),
 kind TEXT NOT NULL CHECK(kind IN ('setup_started','setup_verified','enrollment_prepared','enrollment_verified','binding_prepared','backup_prepared','backup_verified','backup_cleanup_started','backup_retired','key_export_prepared','key_export_verified','restore_paused','key_recovered','key_rotation_started','key_rotation_staged','key_rotation_activated','key_rotation_abandoned')),
 commitment BLOB NOT NULL CHECK(length(commitment)=32),
 recorded_at INTEGER NOT NULL CHECK(recorded_at>=0),
 UNIQUE(request_id,kind)
) STRICT;
INSERT INTO controller_operator_requests_rc08 SELECT * FROM controller_operator_requests;
INSERT INTO controller_operator_evidence_rc08 SELECT * FROM controller_operator_evidence;
INSERT INTO controller_operation_events_rc08 SELECT * FROM controller_operation_events ORDER BY sequence;
DROP TABLE controller_operator_evidence;
DROP TABLE controller_operator_requests;
DROP TABLE controller_operation_events;
ALTER TABLE controller_operator_requests_rc08 RENAME TO controller_operator_requests;
ALTER TABLE controller_operator_evidence_rc08 RENAME TO controller_operator_evidence;
ALTER TABLE controller_operation_events_rc08 RENAME TO controller_operation_events;
CREATE INDEX controller_operation_kind ON controller_operation_events(kind,sequence);
CREATE TRIGGER controller_operator_update BEFORE UPDATE ON controller_operator_requests BEGIN SELECT RAISE(ABORT,'immutable host request'); END;
CREATE TRIGGER controller_operator_delete BEFORE DELETE ON controller_operator_requests BEGIN SELECT RAISE(ABORT,'retained host request'); END;
CREATE TRIGGER controller_operation_update BEFORE UPDATE ON controller_operation_events BEGIN SELECT RAISE(ABORT,'immutable host evidence'); END;
CREATE TRIGGER controller_operation_delete BEFORE DELETE ON controller_operation_events BEGIN SELECT RAISE(ABORT,'retained host evidence'); END;
CREATE TRIGGER controller_evidence_update BEFORE UPDATE ON controller_operator_evidence BEGIN SELECT RAISE(ABORT,'immutable operator proof'); END;
CREATE TRIGGER controller_evidence_delete BEFORE DELETE ON controller_operator_evidence BEGIN SELECT RAISE(ABORT,'retained operator proof'); END;

-- The verifier copy was the only wrapped record without a wrapping version.
ALTER TABLE aws_verifier_bootstrap ADD COLUMN wrap_key_version INTEGER NOT NULL DEFAULT 1 CHECK(wrap_key_version>0);

-- A process that still holds an older key must not add a record under it.
CREATE TRIGGER secret_version_kek BEFORE INSERT ON secret_versions WHEN
 NEW.wrap_key_version<>coalesce((SELECT key_version FROM controller_kek_versions WHERE state='active'),1)
BEGIN SELECT RAISE(ABORT,'stale wrapping key'); END;
CREATE TRIGGER human_factor_kek BEFORE INSERT ON human_factors WHEN
 NEW.key_version<>coalesce((SELECT key_version FROM controller_kek_versions WHERE state='active'),1)
BEGIN SELECT RAISE(ABORT,'stale wrapping key'); END;
CREATE TRIGGER aws_protected_kek BEFORE INSERT ON aws_protected_challenges WHEN
 NEW.key_version<>coalesce((SELECT key_version FROM controller_kek_versions WHERE state='active'),1)
BEGIN SELECT RAISE(ABORT,'stale wrapping key'); END;
CREATE TRIGGER aws_verifier_bootstrap_kek BEFORE INSERT ON aws_verifier_bootstrap WHEN
 NEW.wrap_key_version<>coalesce((SELECT key_version FROM controller_kek_versions WHERE state='active'),1)
BEGIN SELECT RAISE(ABORT,'stale wrapping key'); END;

-- Immutability is unchanged except for one forward step of the wrapping columns to
-- the active version. Once a row is at the active version, it cannot change again.
DROP TRIGGER secret_version_no_update;
CREATE TRIGGER secret_version_no_update BEFORE UPDATE ON secret_versions WHEN NOT (
 NEW.wrap_key_version>OLD.wrap_key_version AND NEW.wrap_nonce<>OLD.wrap_nonce AND NEW.wrapped_dek<>OLD.wrapped_dek
 AND EXISTS(SELECT 1 FROM controller_kek_versions WHERE state='active' AND key_version=NEW.wrap_key_version AND key_id=NEW.wrap_key_id)
 AND NEW.project_id=OLD.project_id AND NEW.connection_id=OLD.connection_id AND NEW.record_id=OLD.record_id AND NEW.purpose=OLD.purpose
 AND NEW.account_id=OLD.account_id AND NEW.provider=OLD.provider AND NEW.mode=OLD.mode AND NEW.version=OLD.version
 AND NEW.envelope_version=OLD.envelope_version AND NEW.cipher=OLD.cipher AND NEW.installation_id=OLD.installation_id
 AND NEW.origin_key_id=OLD.origin_key_id AND NEW.origin_key_version=OLD.origin_key_version
 AND NEW.data_nonce=OLD.data_nonce AND NEW.ciphertext=OLD.ciphertext)
BEGIN SELECT RAISE(ABORT,'immutable encrypted version'); END;

DROP TRIGGER human_factor_update;
CREATE TRIGGER human_factor_update BEFORE UPDATE ON human_factors
WHEN NOT (
 NEW.key_version>OLD.key_version AND NEW.wrap_nonce<>OLD.wrap_nonce AND NEW.wrapped_dek<>OLD.wrapped_dek
 AND EXISTS(SELECT 1 FROM controller_kek_versions WHERE state='active' AND key_version=NEW.key_version AND key_id=NEW.key_id)
 AND NEW.factor_id=OLD.factor_id AND NEW.user_id=OLD.user_id AND NEW.version=OLD.version AND NEW.state=OLD.state
 AND NEW.session_id=OLD.session_id AND NEW.session_generation=OLD.session_generation AND NEW.source_evidence=OLD.source_evidence
 AND NEW.security_epoch=OLD.security_epoch AND NEW.created_at=OLD.created_at AND NEW.expires_at=OLD.expires_at
 AND NEW.last_step=OLD.last_step AND NEW.failures=OLD.failures AND NEW.envelope_version=OLD.envelope_version
 AND NEW.data_nonce=OLD.data_nonce AND NEW.ciphertext=OLD.ciphertext)
 AND (NEW.factor_id IS NOT OLD.factor_id OR NEW.user_id IS NOT OLD.user_id OR NEW.version IS NOT OLD.version
 OR NEW.session_id IS NOT OLD.session_id OR NEW.session_generation IS NOT OLD.session_generation OR NEW.source_evidence IS NOT OLD.source_evidence
 OR NEW.security_epoch IS NOT OLD.security_epoch OR NEW.created_at IS NOT OLD.created_at OR NEW.expires_at IS NOT OLD.expires_at
 OR NEW.envelope_version IS NOT OLD.envelope_version OR NEW.key_id IS NOT OLD.key_id OR NEW.key_version IS NOT OLD.key_version
 OR NEW.data_nonce IS NOT OLD.data_nonce OR NEW.wrap_nonce IS NOT OLD.wrap_nonce OR NEW.wrapped_dek IS NOT OLD.wrapped_dek OR NEW.ciphertext IS NOT OLD.ciphertext
 OR NEW.last_step<OLD.last_step OR NEW.failures<OLD.failures
 OR NOT ((OLD.state='pending' AND NEW.state IN ('pending','active','aborted')) OR (OLD.state='active' AND NEW.state IN ('active','revoked'))))
BEGIN SELECT RAISE(ABORT,'invalid factor transition'); END;

DROP TRIGGER aws_protected_transition;
CREATE TRIGGER aws_protected_transition BEFORE UPDATE ON aws_protected_challenges
WHEN NOT (
 NEW.key_version>OLD.key_version AND NEW.wrap_nonce<>OLD.wrap_nonce AND NEW.wrapped_dek<>OLD.wrapped_dek
 AND EXISTS(SELECT 1 FROM controller_kek_versions WHERE state='active' AND key_version=NEW.key_version AND key_id=NEW.key_id)
 AND NEW.challenge_id=OLD.challenge_id AND NEW.project_id=OLD.project_id AND NEW.attempt_id=OLD.attempt_id AND NEW.enrollment_id=OLD.enrollment_id
 AND NEW.operation=OLD.operation AND NEW.previous_credential IS OLD.previous_credential AND NEW.generation=OLD.generation
 AND NEW.request_id=OLD.request_id AND NEW.secret_version=OLD.secret_version AND NEW.record=OLD.record AND NEW.record_mac=OLD.record_mac
 AND NEW.data_nonce=OLD.data_nonce AND NEW.ciphertext=OLD.ciphertext AND NEW.created_at=OLD.created_at AND NEW.expires_at=OLD.expires_at
 AND NEW.state=OLD.state AND NEW.revision=OLD.revision AND NEW.consumed_credential IS OLD.consumed_credential)
 AND (NEW.challenge_id!=OLD.challenge_id OR NEW.project_id!=OLD.project_id OR NEW.attempt_id!=OLD.attempt_id OR NEW.enrollment_id!=OLD.enrollment_id OR NEW.operation!=OLD.operation OR NEW.previous_credential IS NOT OLD.previous_credential OR NEW.generation!=OLD.generation OR NEW.request_id!=OLD.request_id OR NEW.secret_version!=OLD.secret_version OR NEW.record!=OLD.record OR NEW.record_mac!=OLD.record_mac OR NEW.key_id!=OLD.key_id OR NEW.key_version!=OLD.key_version OR NEW.data_nonce!=OLD.data_nonce OR NEW.wrap_nonce!=OLD.wrap_nonce OR NEW.wrapped_dek!=OLD.wrapped_dek OR NEW.ciphertext!=OLD.ciphertext OR NEW.created_at!=OLD.created_at OR NEW.expires_at!=OLD.expires_at OR NEW.revision!=OLD.revision+1 OR NOT ((OLD.state IN ('pending','uncertain') AND NEW.state IN ('delivered','revoked','uncertain')) OR (OLD.state='delivered' AND NEW.state IN ('consumed','revoked','uncertain'))))
BEGIN SELECT RAISE(ABORT,'AWS proof lifecycle rejected'); END;

DROP TRIGGER aws_verifier_bootstrap_update;
CREATE TRIGGER aws_verifier_bootstrap_update BEFORE UPDATE ON aws_verifier_bootstrap WHEN NOT (
 NEW.wrap_key_version>OLD.wrap_key_version AND NEW.wrap_nonce<>OLD.wrap_nonce AND NEW.wrapped<>OLD.wrapped
 AND EXISTS(SELECT 1 FROM controller_kek_versions WHERE state='active' AND key_version=NEW.wrap_key_version)
 AND NEW.project_id=OLD.project_id AND NEW.attempt_id=OLD.attempt_id AND NEW.purpose=OLD.purpose
 AND NEW.data_nonce=OLD.data_nonce AND NEW.ciphertext=OLD.ciphertext)
BEGIN SELECT RAISE(ABORT,'immutable verifier custody'); END;
