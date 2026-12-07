/**
 * Demo-only simulated controller state. Nothing here ships in the production
 * bundle: every entry point is behind `__DEMO__`. Amounts are integer minor
 * units (cents); times are simulated epoch milliseconds.
 */
import type { Activity, Attempt, Connection, Result, Task } from "../api/model";

export type WorkspaceRole = "admin" | "member";
export type ProjectRole = "owner" | "editor" | "viewer";

export interface SimUser {
  id: string;
  name: string;
  email: string;
  password: string;
  totp: boolean;
}
export interface SimWorkspace {
  id: string;
  name: string;
  createdAt: number;
  members: { user: string; role: WorkspaceRole; since: number }[];
  invitations: {
    id: string;
    email: string;
    role: WorkspaceRole;
    at: number;
    by: string;
  }[];
  audit: { id: string; at: number; actor: string; title: string }[];
}
export interface PlanTaskDef extends Task {
  /** Expected cost of one attempt, in minor units. */
  cost: number;
  /** Simulated work duration, in milliseconds. */
  duration: number;
}
export interface SimPlanVersion {
  planId: string;
  version: number;
  fingerprint: string;
  goal: string | null;
  createdAt: number;
  archived: boolean;
  deleted: boolean;
  activated: boolean;
  tasks: PlanTaskDef[];
}
export interface SimFinance {
  currency: string;
  version: number;
  ceiling: number;
  settled: number;
  reserved: number;
  provisional: number;
  unknownLiabilities: number;
  paused: boolean;
  categories: Record<
    "ai" | "compute" | "storage" | "transfer",
    { settled: number; reserved: number; provisional: number }
  >;
  approvals: {
    id: string;
    actor: string;
    previous: number;
    total: number;
    version: number;
    at: number;
  }[];
}
/** A runtime attempt with its simulated schedule. */
export interface SimAttempt extends Attempt {
  startedAt: number;
  finishAt: number;
  verifyAt: number | null;
  outcome: "pass" | "fail" | "lost";
  cost: number;
  reason: string | null;
}
export interface SimProject {
  id: string;
  workspace: string;
  name: string;
  goal: string;
  repository: string;
  createdAt: number;
  members: { user: string; role: ProjectRole }[];
  mode: "api" | "cli";
  capacity: number;
  plans: SimPlanVersion[];
  active: { planId: string; version: number } | null;
  tasks: Task[];
  attempts: SimAttempt[];
  results: Result[];
  activity: Activity[];
  finance: SimFinance;
  /** Follow-up work keyed by simulated time (settlements, retries, publication). */
  timers: { at: number; kind: string; ref: string }[];
  complete: boolean;
  closed: boolean;
  revision: number;
}
export interface SimNotification {
  id: string;
  at: number;
  project: string | null;
  title: string;
  detail: string;
  read: boolean;
  tone: "info" | "risk" | "critical" | "ok";
}
export interface SimSessionRecord {
  id: string;
  device: string;
  location: string;
  at: number;
  current: boolean;
}
export interface SimConnection extends Connection {
  workspace: string;
}
export interface SimAction {
  action: string;
  project: string;
  kind: "budget" | "plan";
  fingerprint: string;
  proofUntil: number | null;
  challenge: string | null;
  committed: boolean;
}
export interface SimState {
  v: 1;
  seed: number;
  now: number;
  seq: number;
  speed: 0 | 1 | 4 | 16;
  me: string;
  signedIn: boolean;
  assurance: "primary" | "totp" | "recovery";
  signedInAt: number;
  users: SimUser[];
  workspaces: SimWorkspace[];
  currentWorkspace: string;
  projects: SimProject[];
  connections: SimConnection[];
  notifications: SimNotification[];
  sessions: SimSessionRecord[];
  actions: SimAction[];
}

export const DEMO_EMAIL = "owner@rolvya.demo";
export const DEMO_PASSWORD = "demo-password";
export const DEMO_TOTP = "246810";
/** Email codes are 8 digits, as the controller issues them. */
export const DEMO_EMAIL_CODE = "24681357";
