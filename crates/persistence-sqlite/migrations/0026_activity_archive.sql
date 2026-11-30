-- RC-06: what this database knows about the signed activity checkpoints that are
-- stored outside it. It is never the trust root, grants no authority, and no
-- activity row is moved or deleted.
CREATE TABLE activity_checkpoints (
 project_id TEXT NOT NULL REFERENCES projects(project_id),
 number INTEGER NOT NULL CHECK(number>0),
 epoch TEXT NOT NULL CHECK(length(epoch) BETWEEN 1 AND 64),
 digest TEXT NOT NULL CHECK(length(digest)=64 AND digest NOT GLOB '*[^0-9a-f]*'),
 coverage TEXT NOT NULL CHECK(json_valid(coverage) AND length(coverage)<=4096),
 recorded_at INTEGER NOT NULL CHECK(recorded_at>=0),
 PRIMARY KEY(project_id,number)
) STRICT;
CREATE TRIGGER activity_checkpoints_order BEFORE INSERT ON activity_checkpoints
WHEN NEW.number<=coalesce((SELECT max(number) FROM activity_checkpoints WHERE project_id=NEW.project_id),0)
BEGIN SELECT RAISE(ABORT,'activity checkpoint order'); END;
CREATE TRIGGER activity_checkpoints_no_update BEFORE UPDATE ON activity_checkpoints BEGIN SELECT RAISE(ABORT,'immutable activity checkpoint'); END;
CREATE TRIGGER activity_checkpoints_no_delete BEFORE DELETE ON activity_checkpoints BEGIN SELECT RAISE(ABORT,'retained activity checkpoint'); END;
