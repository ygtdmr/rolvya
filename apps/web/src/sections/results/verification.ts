import type { Result } from "../../api/model";
import type { Tone } from "../../components/ui/tone";

export type PubState = NonNullable<Result["publicationState"]>;

/** Publication state; a result whose checks did not pass is never "published". */
export function pubState(r: Result): PubState {
  const state =
    r.publicationState ?? (r.published ? "published" : "not_prepared");
  return state === "published" && r.verification !== "passed"
    ? "unknown"
    : state;
}

export const VERIFICATION_TONE: Record<Result["verification"], Tone> = {
  passed: "ok",
  pending: "below",
  failed: "critical",
};

export const PUB_TONE: Record<PubState, Tone> = {
  published: "ok",
  prepared: "below",
  submitting: "primary",
  not_prepared: "neutral",
  unknown: "risk",
  blocked: "critical",
};
