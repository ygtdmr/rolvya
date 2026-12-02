-- RC-07: the project Owner chooses, among administrator-allowed targets, where the
-- activity archive is written next, and separately approves copying its history to
-- another target. Copies resume, retry a bounded number of times and never delete
-- the source. A proposal is not consent; the exact-action Owner executor applies it.
CREATE TABLE activity_storage_proposals (
 proposal_id TEXT PRIMARY KEY CHECK(length(proposal_id)=32),
 project_id TEXT NOT NULL REFERENCES projects(project_id),
 actor TEXT NOT NULL CHECK(length(actor) BETWEEN 1 AND 64),
 kind TEXT NOT NULL CHECK(kind IN ('target','migration','cancel')),
 record TEXT NOT NULL CHECK(json_valid(record) AND length(record)<=4096),
 record_mac BLOB NOT NULL CHECK(length(record_mac)=32),
 expires_at INTEGER NOT NULL CHECK(expires_at>0),
 state TEXT NOT NULL DEFAULT 'pending' CHECK(state IN ('pending','applied'))
) STRICT;
CREATE TRIGGER activity_storage_proposals_apply BEFORE UPDATE ON activity_storage_proposals
WHEN NEW.proposal_id IS NOT OLD.proposal_id OR NEW.project_id IS NOT OLD.project_id OR NEW.actor IS NOT OLD.actor
 OR NEW.kind IS NOT OLD.kind OR NEW.record IS NOT OLD.record OR NEW.record_mac IS NOT OLD.record_mac
 OR NEW.expires_at IS NOT OLD.expires_at OR OLD.state<>'pending' OR NEW.state<>'applied'
BEGIN SELECT RAISE(ABORT,'immutable or applied activity storage proposal'); END;
CREATE TRIGGER activity_storage_proposals_no_delete BEFORE DELETE ON activity_storage_proposals
BEGIN SELECT RAISE(ABORT,'retained activity storage proposal'); END;

-- Where new checkpoints and segments of a project are written. No row: `primary`.
CREATE TABLE activity_storage_targets (
 project_id TEXT NOT NULL REFERENCES projects(project_id),
 version INTEGER NOT NULL CHECK(version>0),
 target TEXT NOT NULL CHECK(length(target) BETWEEN 1 AND 32),
 proposal_id TEXT NOT NULL UNIQUE REFERENCES activity_storage_proposals(proposal_id),
 actor TEXT NOT NULL,
 selected_at INTEGER NOT NULL CHECK(selected_at>=0),
 PRIMARY KEY(project_id,version)
) STRICT;
CREATE TRIGGER activity_storage_targets_order BEFORE INSERT ON activity_storage_targets
WHEN NEW.version<>coalesce((SELECT max(version) FROM activity_storage_targets WHERE project_id=NEW.project_id),0)+1
BEGIN SELECT RAISE(ABORT,'activity storage target order'); END;
CREATE TRIGGER activity_storage_targets_no_update BEFORE UPDATE ON activity_storage_targets
BEGIN SELECT RAISE(ABORT,'immutable activity storage target'); END;
CREATE TRIGGER activity_storage_targets_no_delete BEFORE DELETE ON activity_storage_targets
BEGIN SELECT RAISE(ABORT,'retained activity storage target'); END;

-- The manifest is fixed when the Owner is asked; its rows carry the copy progress.
CREATE TABLE activity_migration_objects (
 migration_id TEXT NOT NULL REFERENCES activity_storage_proposals(proposal_id),
 ordinal INTEGER NOT NULL CHECK(ordinal>=0),
 name TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 128),
 sha256 TEXT NOT NULL CHECK(length(sha256)=64 AND sha256 NOT GLOB '*[^0-9a-f]*'),
 bytes INTEGER NOT NULL CHECK(bytes BETWEEN 1 AND 1048576),
 state TEXT NOT NULL DEFAULT 'pending' CHECK(state IN ('pending','staged','verified')),
 attempts INTEGER NOT NULL DEFAULT 0 CHECK(attempts BETWEEN 0 AND 4),
 inflight INTEGER NOT NULL DEFAULT 0 CHECK(inflight IN (0,1)),
 failure TEXT CHECK(failure IS NULL OR length(failure) BETWEEN 1 AND 40),
 eligible_at INTEGER NOT NULL DEFAULT 0 CHECK(eligible_at>=0),
 PRIMARY KEY(migration_id,ordinal),
 UNIQUE(migration_id,name)
) STRICT;

CREATE TABLE activity_migrations (
 migration_id TEXT PRIMARY KEY REFERENCES activity_storage_proposals(proposal_id),
 project_id TEXT NOT NULL REFERENCES projects(project_id),
 source TEXT NOT NULL CHECK(length(source) BETWEEN 1 AND 32),
 target TEXT NOT NULL CHECK(length(target) BETWEEN 1 AND 32 AND target<>source),
 manifest TEXT NOT NULL CHECK(length(manifest)=64 AND manifest NOT GLOB '*[^0-9a-f]*'),
 objects INTEGER NOT NULL CHECK(objects BETWEEN 1 AND 65536),
 currency TEXT CHECK(currency IS NULL OR length(currency)=3),
 ceiling INTEGER NOT NULL CHECK(ceiling>=0 AND (ceiling=0 OR currency IS NOT NULL)),
 actor TEXT NOT NULL,
 approved_at INTEGER NOT NULL CHECK(approved_at>=0),
 state TEXT NOT NULL CHECK(state IN ('ready','copying','verifying','paused_retryable','paused_budget','blocked','completed_verified','cancelled')),
 reason TEXT CHECK(reason IS NULL OR length(reason) BETWEEN 1 AND 40),
 generation INTEGER NOT NULL DEFAULT 0 CHECK(generation>=0),
 reserved INTEGER NOT NULL DEFAULT 0 CHECK(reserved>=0 AND reserved<=ceiling),
 updated_at INTEGER NOT NULL CHECK(updated_at>=0)
) STRICT;
-- One unfinished migration per project; a blocked one must be cancelled first.
CREATE UNIQUE INDEX activity_migrations_open ON activity_migrations(project_id)
WHERE state NOT IN ('completed_verified','cancelled');
CREATE INDEX activity_migrations_done ON activity_migrations(project_id,state,approved_at);
CREATE TRIGGER activity_migrations_insert BEFORE INSERT ON activity_migrations
WHEN NEW.state<>'ready' OR NEW.generation<>0 OR NEW.reserved<>0
 OR NEW.objects<>(SELECT count(*) FROM activity_migration_objects WHERE migration_id=NEW.migration_id)
 OR NOT EXISTS(SELECT 1 FROM activity_storage_proposals WHERE proposal_id=NEW.migration_id AND kind='migration' AND project_id=NEW.project_id)
BEGIN SELECT RAISE(ABORT,'invalid activity migration approval'); END;
CREATE TRIGGER activity_migrations_transition BEFORE UPDATE ON activity_migrations
WHEN NEW.migration_id IS NOT OLD.migration_id OR NEW.project_id IS NOT OLD.project_id OR NEW.source IS NOT OLD.source
 OR NEW.target IS NOT OLD.target OR NEW.manifest IS NOT OLD.manifest OR NEW.objects IS NOT OLD.objects
 OR NEW.currency IS NOT OLD.currency OR NEW.ceiling IS NOT OLD.ceiling OR NEW.actor IS NOT OLD.actor
 OR NEW.approved_at IS NOT OLD.approved_at OR NEW.generation<OLD.generation OR NEW.reserved<OLD.reserved
 OR OLD.state IN ('completed_verified','cancelled') OR (NEW.state='ready' AND OLD.state<>'ready')
 OR (NEW.state='completed_verified' AND (OLD.state<>'verifying' OR EXISTS(SELECT 1 FROM activity_migration_objects
     WHERE migration_id=OLD.migration_id AND (state<>'verified' OR inflight<>0))))
BEGIN SELECT RAISE(ABORT,'invalid activity migration transition'); END;
CREATE TRIGGER activity_migrations_no_delete BEFORE DELETE ON activity_migrations
BEGIN SELECT RAISE(ABORT,'retained activity migration'); END;

CREATE TRIGGER activity_migration_objects_insert BEFORE INSERT ON activity_migration_objects
WHEN NEW.state<>'pending' OR NEW.attempts<>0 OR NEW.inflight<>0 OR NEW.failure IS NOT NULL OR NEW.eligible_at<>0
 OR EXISTS(SELECT 1 FROM activity_migrations WHERE migration_id=NEW.migration_id)
 OR NOT EXISTS(SELECT 1 FROM activity_storage_proposals WHERE proposal_id=NEW.migration_id AND kind='migration' AND state='pending')
BEGIN SELECT RAISE(ABORT,'manifest fixed at proposal'); END;
-- Attempts only grow, by one, and never past the fourth; a retry cannot be renamed.
CREATE TRIGGER activity_migration_objects_progress BEFORE UPDATE ON activity_migration_objects
WHEN NEW.migration_id IS NOT OLD.migration_id OR NEW.ordinal IS NOT OLD.ordinal OR NEW.name IS NOT OLD.name
 OR NEW.sha256 IS NOT OLD.sha256 OR NEW.bytes IS NOT OLD.bytes
 OR NEW.attempts<OLD.attempts OR NEW.attempts>OLD.attempts+1
 OR (NEW.attempts>OLD.attempts AND (NEW.inflight<>1 OR OLD.inflight<>0))
 OR NOT EXISTS(SELECT 1 FROM activity_migrations WHERE migration_id=OLD.migration_id
     AND (state NOT IN ('completed_verified','cancelled') OR (state='cancelled' AND NEW.inflight=0 AND NEW.state=OLD.state AND NEW.attempts=OLD.attempts)))
BEGIN SELECT RAISE(ABORT,'invalid activity migration progress'); END;
CREATE TRIGGER activity_migration_objects_no_delete BEFORE DELETE ON activity_migration_objects
BEGIN SELECT RAISE(ABORT,'retained activity migration manifest'); END;

CREATE TABLE activity_storage_events (
 sequence INTEGER PRIMARY KEY AUTOINCREMENT,
 project_id TEXT NOT NULL REFERENCES projects(project_id),
 reference TEXT NOT NULL CHECK(length(reference)=32),
 kind TEXT NOT NULL CHECK(kind IN ('target_selected','migration_approved','migration_cancelled','attempt_started',
  'attempt_failed','object_verified','paused_retryable','paused_budget','blocked','resumed','verifying','completed_verified')),
 ordinal INTEGER CHECK(ordinal IS NULL OR ordinal>=0),
 detail TEXT CHECK(detail IS NULL OR length(detail) BETWEEN 1 AND 40),
 recorded_at INTEGER NOT NULL CHECK(recorded_at>=0)
) STRICT;
CREATE INDEX activity_storage_events_reference ON activity_storage_events(reference,sequence);
CREATE TRIGGER activity_storage_events_no_update BEFORE UPDATE ON activity_storage_events
BEGIN SELECT RAISE(ABORT,'immutable activity storage event'); END;
CREATE TRIGGER activity_storage_events_no_delete BEFORE DELETE ON activity_storage_events
BEGIN SELECT RAISE(ABORT,'retained activity storage event'); END;
