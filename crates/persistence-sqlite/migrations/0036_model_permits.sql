-- ADR 0059: a project Owner's permit for paid model calls. It names one account, its key
-- version, the models with their prices, a total and an end. It replaces no budget.
CREATE TABLE model_permits (
 permit_id TEXT PRIMARY KEY REFERENCES human_owner_proofs(action_id),
 project_id TEXT NOT NULL REFERENCES human_project_bindings(project_id),
 actor TEXT NOT NULL REFERENCES human_users(user_id),
 connection_id TEXT NOT NULL REFERENCES provider_connections(connection_id),
 amount INTEGER NOT NULL CHECK(amount BETWEEN 1 AND 100000),
 granted_at INTEGER NOT NULL CHECK(granted_at>=0),
 expires_at INTEGER NOT NULL CHECK(expires_at>granted_at AND expires_at-granted_at<=604800),
 record TEXT NOT NULL CHECK(json_valid(record) AND length(record)<=16384),
 mac BLOB NOT NULL CHECK(length(mac)=32),
 UNIQUE(permit_id,project_id)
) STRICT;
CREATE INDEX model_permits_by_project ON model_permits(project_id,granted_at);
CREATE TABLE model_permit_endings (
 permit_id TEXT PRIMARY KEY REFERENCES model_permits(permit_id),
 actor TEXT NOT NULL REFERENCES human_users(user_id),
 reason TEXT NOT NULL CHECK(reason IN ('cancelled','replaced')),
 ended_at INTEGER NOT NULL CHECK(ended_at>=0)
) STRICT;
-- The most that each call can cost. It is never given back: what a call really cost is
-- known only from the provider's bill.
CREATE TABLE model_permit_calls (
 project_id TEXT NOT NULL,
 attempt_id TEXT NOT NULL,
 step INTEGER NOT NULL,
 permit_id TEXT NOT NULL,
 maximum INTEGER NOT NULL CHECK(maximum>0),
 recorded_at INTEGER NOT NULL CHECK(recorded_at>=0),
 PRIMARY KEY(project_id,attempt_id,step),
 FOREIGN KEY(project_id,attempt_id,step) REFERENCES coding_agent_calls(project_id,attempt_id,step),
 FOREIGN KEY(permit_id,project_id) REFERENCES model_permits(permit_id,project_id)
) STRICT;
CREATE INDEX model_permit_calls_by_permit ON model_permit_calls(permit_id);
CREATE TRIGGER model_permit_consent BEFORE INSERT ON model_permits
WHEN NOT EXISTS(SELECT 1 FROM human_owner_actions a WHERE a.action_id=NEW.permit_id AND a.state='pending'
  AND a.project_id=NEW.project_id AND a.actor=NEW.actor AND json_extract(a.payload,'$.type')='ModelPermit'
  AND json_extract(a.payload,'$.terms.amount')=NEW.amount
  AND json_extract(a.payload,'$.terms.connection')=NEW.connection_id
  AND json_extract(a.payload,'$.terms.days')*86400=NEW.expires_at-NEW.granted_at)
 OR EXISTS(SELECT 1 FROM model_permits p WHERE p.project_id=NEW.project_id
  AND NOT EXISTS(SELECT 1 FROM model_permit_endings e WHERE e.permit_id=p.permit_id))
BEGIN SELECT RAISE(ABORT,'model permit requires Owner consent and no other open permit'); END;
CREATE TRIGGER model_permit_limit BEFORE INSERT ON model_permit_calls
WHEN NOT EXISTS(SELECT 1 FROM model_permits p WHERE p.permit_id=NEW.permit_id AND p.project_id=NEW.project_id
  AND NEW.recorded_at>=p.granted_at AND NEW.recorded_at<p.expires_at
  AND NEW.maximum<=p.amount-(SELECT coalesce(sum(c.maximum),0) FROM model_permit_calls c WHERE c.permit_id=p.permit_id))
 OR EXISTS(SELECT 1 FROM model_permit_endings e WHERE e.permit_id=NEW.permit_id)
BEGIN SELECT RAISE(ABORT,'model call exceeds its permit'); END;
CREATE TRIGGER model_permit_update BEFORE UPDATE ON model_permits BEGIN SELECT RAISE(ABORT,'immutable model permit'); END;
CREATE TRIGGER model_permit_delete BEFORE DELETE ON model_permits BEGIN SELECT RAISE(ABORT,'retained model permit'); END;
CREATE TRIGGER model_permit_ending_update BEFORE UPDATE ON model_permit_endings BEGIN SELECT RAISE(ABORT,'immutable model permit ending'); END;
CREATE TRIGGER model_permit_ending_delete BEFORE DELETE ON model_permit_endings BEGIN SELECT RAISE(ABORT,'retained model permit ending'); END;
CREATE TRIGGER model_permit_call_update BEFORE UPDATE ON model_permit_calls BEGIN SELECT RAISE(ABORT,'immutable model permit call'); END;
CREATE TRIGGER model_permit_call_delete BEFORE DELETE ON model_permit_calls BEGIN SELECT RAISE(ABORT,'retained model permit call'); END;
