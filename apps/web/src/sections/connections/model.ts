import {
  Container,
  GitBranch,
  KeyRound,
  Plug,
  SquareTerminal,
  type LucideIcon,
} from "lucide-react";
import type { Connection, PageResource, Snapshot, Task } from "../../api/model";
import type { Tone } from "../../components/ui/tone";

export type Lane = "repository" | "model" | "worker";
export const LANES: Lane[] = ["repository", "model", "worker"];
export const LANE_PAGE: Record<Lane, PageResource> = {
  repository: "connections/github",
  model: "connections/model",
  worker: "connections/aws",
};

/** Recorded status to tone; the chip label always names the real status. */
export const STATUS_TONE: Record<Connection["status"], Tone> = {
  recorded_verified: "ok",
  fixture_verified: "ok",
  registered: "risk",
  unverified: "risk",
  expired: "critical",
  blocked: "critical",
  revoked: "critical",
  unsupported: "neutral",
  unavailable: "neutral",
};

export interface Conn {
  source: Connection;
  lane: Lane;
  icon: LucideIcon;
  tasks: Task[];
}

export function laneOf(c: Connection): Lane {
  return c.mode === "repository"
    ? "repository"
    : c.mode === "infrastructure"
      ? "worker"
      : "model";
}

function iconOf(c: Connection): LucideIcon {
  if (c.provider === "github") return GitBranch;
  if (c.provider === "aws") return Container;
  if (c.mode === "cli") return SquareTerminal;
  return c.provider === "other" ? Plug : KeyRound;
}

/** Connections with their lane, icon and the tasks whose attempts used them. */
export function connections(snapshot: Snapshot): Conn[] {
  const tasks = new Map(snapshot.tasks.map((x) => [x.id, x]));
  return snapshot.connections.map((c) => ({
    source: c,
    lane: laneOf(c),
    icon: iconOf(c),
    tasks: [
      ...new Set(
        snapshot.attempts
          .filter((a) => a.connection === c.id)
          .map((a) => a.task),
      ),
    ]
      .map((id) => tasks.get(id))
      .filter((x): x is Task => !!x),
  }));
}
