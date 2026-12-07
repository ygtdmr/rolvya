import type { TaskStatus } from "../api/model";
import type { Tone } from "../components/ui/tone";

/** One mapping from task status to tone, used by every section. */
export function statusTone(status: TaskStatus | "goal"): Tone {
  switch (status) {
    case "verified":
      return "ok";
    case "running":
      return "primary";
    case "awaiting_verification":
      return "below";
    case "blocked":
    case "failed":
      return "critical";
    case "paused":
      return "risk";
    default:
      return "neutral";
  }
}
