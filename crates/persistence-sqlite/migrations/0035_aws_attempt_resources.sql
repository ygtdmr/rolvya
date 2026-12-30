-- One role, one secret and one task definition per attempt and purpose (ADR 0058).
-- The plan is written before the first AWS call; its name finds everything at AWS again.
CREATE TABLE aws_attempt_resources (
 project_id TEXT NOT NULL,attempt_id TEXT NOT NULL,
 purpose TEXT NOT NULL CHECK(purpose IN ('coding','verifier')),
 account_ref TEXT NOT NULL,account_version INTEGER NOT NULL,
 name TEXT NOT NULL UNIQUE CHECK(length(name)=32 AND name NOT GLOB '*[^0-9a-f]*'),
 record TEXT NOT NULL CHECK(json_valid(record) AND length(record) BETWEEN 1 AND 32768),
 record_mac BLOB NOT NULL CHECK(length(record_mac)=32),
 created_at INTEGER NOT NULL CHECK(created_at>=0),
 PRIMARY KEY(project_id,attempt_id,purpose),
 FOREIGN KEY(project_id,attempt_id) REFERENCES dispatch_operations(project_id,attempt_id),
 FOREIGN KEY(project_id,account_ref,account_version) REFERENCES aws_infrastructure_account_versions(project_id,account_ref,version)
) STRICT;
CREATE TABLE aws_attempt_resource_events (
 project_id TEXT NOT NULL,attempt_id TEXT NOT NULL,purpose TEXT NOT NULL,
 revision INTEGER NOT NULL CHECK(revision BETWEEN 1 AND 3),
 kind TEXT NOT NULL CHECK(kind IN ('ready','removal_requested','removed')),
 recorded_at INTEGER NOT NULL CHECK(recorded_at>=0),
 record TEXT NOT NULL CHECK(json_valid(record) AND length(record) BETWEEN 1 AND 32768),
 record_mac BLOB NOT NULL CHECK(length(record_mac)=32),
 PRIMARY KEY(project_id,attempt_id,purpose,revision),
 UNIQUE(project_id,attempt_id,purpose,kind),
 FOREIGN KEY(project_id,attempt_id,purpose) REFERENCES aws_attempt_resources(project_id,attempt_id,purpose)
) STRICT;
CREATE TRIGGER aws_attempt_resource_order BEFORE INSERT ON aws_attempt_resource_events
WHEN NEW.revision!=(SELECT count(*)+1 FROM aws_attempt_resource_events WHERE project_id=NEW.project_id AND attempt_id=NEW.attempt_id AND purpose=NEW.purpose)
 OR (NEW.kind='ready' AND NEW.revision!=1)
 OR (NEW.kind='removed' AND NOT EXISTS(SELECT 1 FROM aws_attempt_resource_events WHERE project_id=NEW.project_id AND attempt_id=NEW.attempt_id AND purpose=NEW.purpose AND kind='removal_requested'))
BEGIN SELECT RAISE(ABORT,'AWS attempt resource order rejected'); END;
-- Nothing is removed under a task that was submitted and is not known to have stopped.
CREATE TRIGGER aws_attempt_resource_in_use BEFORE INSERT ON aws_attempt_resource_events
WHEN NEW.kind='removal_requested'
 AND EXISTS(SELECT 1 FROM aws_execution_events WHERE project_id=NEW.project_id AND attempt_id=NEW.attempt_id AND purpose=NEW.purpose AND kind='submitting')
 AND NOT EXISTS(SELECT 1 FROM aws_execution_events WHERE project_id=NEW.project_id AND attempt_id=NEW.attempt_id AND purpose=NEW.purpose AND kind='cleanup_requested')
BEGIN SELECT RAISE(ABORT,'AWS attempt resources in use'); END;
CREATE TRIGGER aws_launch_needs_resources BEFORE INSERT ON aws_launch_requests
WHEN json_type(NEW.record,'$.workload.attempt_resources') IS NOT NULL
 AND (SELECT group_concat(kind) FROM aws_attempt_resource_events WHERE project_id=NEW.project_id AND attempt_id=NEW.attempt_id AND purpose=NEW.purpose) IS NOT 'ready'
BEGIN SELECT RAISE(ABORT,'AWS attempt resources not ready'); END;
CREATE TRIGGER aws_submission_needs_resources BEFORE INSERT ON aws_execution_events
WHEN NEW.kind='submitting'
 AND EXISTS(SELECT 1 FROM aws_attempt_resource_events WHERE project_id=NEW.project_id AND attempt_id=NEW.attempt_id AND purpose=NEW.purpose AND kind='removal_requested')
BEGIN SELECT RAISE(ABORT,'AWS attempt resources removed'); END;
CREATE TRIGGER aws_attempt_resources_update BEFORE UPDATE ON aws_attempt_resources BEGIN SELECT RAISE(ABORT,'AWS evidence immutable'); END;
CREATE TRIGGER aws_attempt_resources_delete BEFORE DELETE ON aws_attempt_resources BEGIN SELECT RAISE(ABORT,'AWS evidence immutable'); END;
CREATE TRIGGER aws_attempt_resource_events_update BEFORE UPDATE ON aws_attempt_resource_events BEGIN SELECT RAISE(ABORT,'AWS evidence immutable'); END;
CREATE TRIGGER aws_attempt_resource_events_delete BEFORE DELETE ON aws_attempt_resource_events BEGIN SELECT RAISE(ABORT,'AWS evidence immutable'); END;
-- Same evidence as aws_lifecycle_credential_uses, for the two new operations.
CREATE TABLE aws_attempt_credential_uses (
 project_id TEXT NOT NULL,account_ref TEXT NOT NULL,consent_generation INTEGER NOT NULL,
 request_id TEXT NOT NULL CHECK(length(request_id) BETWEEN 1 AND 64),
 connection_id TEXT NOT NULL,record_id TEXT NOT NULL,version INTEGER NOT NULL,
 operation TEXT NOT NULL CHECK(operation IN ('create_attempt_resources','remove_attempt_resources')),
 recorded_at INTEGER NOT NULL CHECK(recorded_at>=0),
 PRIMARY KEY(project_id,request_id,operation),
 FOREIGN KEY(project_id,account_ref,consent_generation) REFERENCES aws_account_consents(project_id,account_ref,generation),
 FOREIGN KEY(project_id,connection_id,record_id,version) REFERENCES secret_versions(project_id,connection_id,record_id,version)
) STRICT;
CREATE TRIGGER aws_attempt_use_update BEFORE UPDATE ON aws_attempt_credential_uses BEGIN SELECT RAISE(ABORT,'AWS credential evidence immutable'); END;
CREATE TRIGGER aws_attempt_use_delete BEFORE DELETE ON aws_attempt_credential_uses BEGIN SELECT RAISE(ABORT,'AWS credential evidence retained'); END;
