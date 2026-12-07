import { useMemo, useSyncExternalStore } from "react";
import { simExtras } from "../sim/extras";

/**
 * Features the controller does not provide yet (workspaces, members, project
 * creation, connection management, task controls, account security,
 * notifications). Production has no implementation: `extras` is null and the
 * panel says "not provided by this controller yet". The demo build simulates
 * them. These names are a UI proposal, not a controller API.
 */
export type WorkspaceRole = "admin" | "member";
export interface MemberView {
  id: string;
  name: string;
  email: string;
  role: WorkspaceRole;
  since: number;
  me: boolean;
}
export interface WorkspaceView {
  id: string;
  name: string;
  role: WorkspaceRole;
  projects: number;
  projectList: { id: string; name: string }[];
  members: MemberView[];
  invitations: { id: string; email: string; role: WorkspaceRole; at: number }[];
  audit: { id: string; at: number; actor: string; title: string }[];
}
export interface ProjectMemberView {
  id: string;
  name: string;
  role: "owner" | "editor" | "viewer";
  me: boolean;
}
export interface NotificationView {
  id: string;
  at: number;
  project: string | null;
  title: string;
  detail: string;
  read: boolean;
  tone: "info" | "risk" | "critical" | "ok";
}
export interface SessionView {
  id: string;
  device: string;
  location: string;
  at: number;
  current: boolean;
}
export interface NewProject {
  name: string;
  goal: string;
  repository: string;
  /** Ceiling in major units, e.g. "120.00". */
  ceiling: string;
  mode: "api" | "cli";
  capacity: number;
}
export interface NewConnection {
  provider: "github" | "openai" | "anthropic" | "aws" | "other";
  label: string;
  account: string;
}
export interface Extras {
  subscribe(listener: () => void): () => void;
  version(): number;
  /** Simulated time, for relative labels. */
  now(): number;
  me(): { id: string; name: string; email: string; totp: boolean };
  credentials: {
    email: string;
    password: string;
    totp: string;
    emailCode: string;
  };
  workspaces(): WorkspaceView[];
  current(): WorkspaceView;
  switchWorkspace(id: string): void;
  createWorkspace(name: string): Promise<string>;
  renameWorkspace(id: string, name: string): Promise<void>;
  invite(workspace: string, email: string, role: WorkspaceRole): Promise<void>;
  revokeInvitation(workspace: string, id: string): Promise<void>;
  setMemberRole(
    workspace: string,
    user: string,
    role: WorkspaceRole,
  ): Promise<void>;
  removeMember(workspace: string, user: string): Promise<void>;
  projectMembers(project: string): ProjectMemberView[];
  /** Workspace admin becomes project Owner: step-up, audit, Owner notice. */
  elevateToOwner(
    project: string,
    password: string,
    totp: string,
  ): Promise<void>;
  createProject(input: NewProject): Promise<string>;
  closeProject(project: string): Promise<void>;
  addConnection(input: NewConnection): Promise<void>;
  verifyConnection(id: string): Promise<void>;
  revokeConnection(id: string): Promise<void>;
  retryTask(project: string, task: string): Promise<void>;
  pauseTask(project: string, task: string): Promise<void>;
  resumeTask(project: string, task: string): Promise<void>;
  changePassword(current: string, next: string): Promise<void>;
  setTotp(enabled: boolean, code: string): Promise<void>;
  sessions(): SessionView[];
  revokeSession(id: string): Promise<void>;
  notifications(): NotificationView[];
  markRead(id?: string): void;
  speed(): 0 | 1 | 4 | 16;
  setSpeed(speed: 0 | 1 | 4 | 16): void;
  reset(): void;
}

export const extras: Extras | null = __DEMO__ ? simExtras : null;

const never = () => () => {};
const zero = () => 0;
/** Re-renders when the simulated world changes; null in production. */
export function useExtras(): Extras | null {
  const version = useSyncExternalStore(
    extras?.subscribe ?? never,
    extras?.version ?? zero,
  );
  // A fresh reference per simulated change: the React Compiler memoizes
  // reads such as x.speed() on their object, so a stable one would go stale.
  return useMemo(
    () => (extras ? { ...extras, version: () => version } : null),
    [version],
  );
}
export { ExtrasError } from "./extras-error";
