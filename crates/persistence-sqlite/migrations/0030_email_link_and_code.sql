-- One sign-in email carries a link and a code. A magic-link challenge may hold a
-- second commitment: the keyed MAC of an 8-digit code bound to the same challenge
-- (with the kind "otp" in its binding, so the two secrets never verify for each
-- other). Either secret redeems the challenge once; failures stay shared. Plain
-- one-time-code challenges and challenges issued before this migration hold none.
ALTER TABLE human_challenges ADD COLUMN code_commitment BLOB
 CHECK(code_commitment IS NULL OR (kind='magic_link' AND length(code_commitment)=32));
-- Like every other binding column, the code commitment is fixed at issue.
CREATE TRIGGER human_challenge_code_update BEFORE UPDATE OF code_commitment ON human_challenges
WHEN NEW.code_commitment IS NOT OLD.code_commitment
BEGIN SELECT RAISE(ABORT,'invalid challenge transition'); END;
