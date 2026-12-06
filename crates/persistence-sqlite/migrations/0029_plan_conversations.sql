-- Plan conversations: the human goal behind each Owner-requested plan version, its
-- reversible archive state, and the tombstone left by a deleted draft. A row
-- grants no authority; activation still goes through the exact-action ceremony.
-- A tombstone keeps the deleted version number so it is never reused, and drops
-- the goal text. Activated plans are frozen: only drafts can be deleted.
CREATE TABLE plan_conversations (
 project_id TEXT NOT NULL REFERENCES projects(project_id),
 plan_id TEXT NOT NULL CHECK(length(plan_id) BETWEEN 1 AND 128),
 version INTEGER NOT NULL CHECK(version>0),
 goal TEXT CHECK(goal IS NULL OR length(CAST(goal AS BLOB)) BETWEEN 1 AND 1024),
 created_at INTEGER NOT NULL CHECK(created_at>=0),
 archived_at INTEGER CHECK(archived_at IS NULL OR archived_at>=0),
 deleted_at INTEGER CHECK(deleted_at IS NULL OR deleted_at>=0),
 CHECK(deleted_at IS NULL OR (goal IS NULL AND archived_at IS NULL)),
 PRIMARY KEY(project_id,plan_id,version)
) STRICT;
-- A tombstone is final, and a goal is never rewritten.
CREATE TRIGGER plan_conversations_tombstone BEFORE UPDATE ON plan_conversations
WHEN OLD.deleted_at IS NOT NULL OR NEW.project_id IS NOT OLD.project_id
 OR NEW.plan_id IS NOT OLD.plan_id OR NEW.version IS NOT OLD.version
 OR NEW.created_at IS NOT OLD.created_at
 OR (NEW.goal IS NOT OLD.goal AND NEW.deleted_at IS NULL)
BEGIN SELECT RAISE(ABORT,'immutable plan conversation'); END;
CREATE TRIGGER plan_conversations_no_delete BEFORE DELETE ON plan_conversations
BEGIN SELECT RAISE(ABORT,'plan conversation tombstones are retained'); END;
-- An active plan's conversation can be archived but never deleted.
CREATE TRIGGER plan_conversations_active_kept BEFORE UPDATE OF deleted_at ON plan_conversations
WHEN NEW.deleted_at IS NOT NULL AND EXISTS (SELECT 1 FROM plan_versions WHERE project_id=NEW.project_id
 AND plan_id=NEW.plan_id AND version=NEW.version AND state='active')
BEGIN SELECT RAISE(ABORT,'an activated plan cannot be deleted'); END;
