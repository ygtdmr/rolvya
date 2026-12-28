-- The name a human gave a project created in the panel. It grants no authority:
-- ownership is the authenticated binding and membership of the same project.
CREATE TABLE project_profiles (
 project_id TEXT PRIMARY KEY REFERENCES human_project_bindings(project_id),
 name TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 120),
 created_at INTEGER NOT NULL CHECK(created_at>=0)
) STRICT;
CREATE TRIGGER project_profiles_no_update BEFORE UPDATE ON project_profiles BEGIN SELECT RAISE(ABORT,'immutable project profile'); END;
CREATE TRIGGER project_profiles_no_delete BEFORE DELETE ON project_profiles BEGIN SELECT RAISE(ABORT,'project profile retained'); END;
