-- Verified copies of recovery points outside the controller host. A row is written only
-- after the stored object was read back and matched the point's envelope digest. It records
-- that the copy existed then; the bucket's own rules decide how long it is kept.
CREATE TABLE controller_backup_copies (
 request_id TEXT NOT NULL REFERENCES controller_backup_points(request_id),
 destination TEXT NOT NULL CHECK(length(destination)=64),
 copied_at INTEGER NOT NULL CHECK(copied_at>=0),
 PRIMARY KEY(request_id,destination)
) STRICT;
CREATE TRIGGER controller_backup_copy_update BEFORE UPDATE ON controller_backup_copies BEGIN SELECT RAISE(ABORT,'immutable backup copy'); END;
CREATE TRIGGER controller_backup_copy_delete BEFORE DELETE ON controller_backup_copies BEGIN SELECT RAISE(ABORT,'retained backup copy'); END;
