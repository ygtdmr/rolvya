-- The last scheduled check that found the database unchanged since a verified backup.
-- Like the runtime heartbeat it is liveness evidence, not a recovery point: the point it
-- names stays the only copy, and it is verified again at every check.
CREATE TABLE controller_backup_check (
 singleton INTEGER PRIMARY KEY CHECK(singleton=1),
 request_id TEXT NOT NULL REFERENCES controller_backup_points(request_id),
 checked_at INTEGER NOT NULL CHECK(checked_at>=0)
) STRICT;
