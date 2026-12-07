import type {
  Extras,
  NewConnection,
  NewProject,
  WorkspaceView,
} from "../app/extras";
import { ExtrasError } from "../app/extras-error";
import { log, nextId, notify } from "./engine";
import {
  getVersion,
  latency,
  mutate,
  reset,
  setSpeed,
  subscribe,
  world,
} from "./store";
import {
  DEMO_EMAIL,
  DEMO_EMAIL_CODE,
  DEMO_PASSWORD,
  DEMO_TOTP,
  type SimState,
} from "./state";
import { myRole } from "./source";

const email = (v: string) => /^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(v.trim());

function me(s: SimState) {
  return s.users.find((u) => u.id === s.me)!;
}
function workspace(s: SimState, id: string) {
  const w = s.workspaces.find((x) => x.id === id);
  if (!w || !w.members.some((m) => m.user === s.me))
    throw new ExtrasError("x.err.forbidden");
  return w;
}
function admin(s: SimState, id: string) {
  const w = workspace(s, id);
  if (w.members.find((m) => m.user === s.me)?.role !== "admin")
    throw new ExtrasError("x.err.admin");
  return w;
}
function project(s: SimState, id: string) {
  const p = s.projects.find(
    (x) => x.id === id && x.workspace === s.currentWorkspace,
  );
  if (!p || !myRole(s, p)) throw new ExtrasError("x.err.forbidden");
  return p;
}
function audit(s: SimState, ws: string, title: string) {
  const w = s.workspaces.find((x) => x.id === ws);
  w?.audit.unshift({ id: nextId(s, "aud"), at: s.now, actor: s.me, title });
}
function view(s: SimState, id: string): WorkspaceView {
  const w = workspace(s, id);
  const name = (user: string) =>
    s.users.find((u) => u.id === user)?.name ?? user;
  return {
    id: w.id,
    name: w.name,
    role: w.members.find((m) => m.user === s.me)!.role,
    projects: s.projects.filter((p) => p.workspace === w.id).length,
    projectList: s.projects
      .filter((p) => p.workspace === w.id && !p.closed)
      .map((p) => ({ id: p.id, name: p.name })),
    members: w.members.map((m) => {
      const u = s.users.find((x) => x.id === m.user)!;
      return {
        id: u.id,
        name: u.name,
        email: u.email,
        role: m.role,
        since: m.since,
        me: u.id === s.me,
      };
    }),
    invitations: w.invitations.map(({ id, email, role, at }) => ({
      id,
      email,
      role,
      at,
    })),
    audit: w.audit.map((a) => ({ ...a, actor: name(a.actor) })),
  };
}

export const simExtras: Extras = {
  subscribe,
  version: getVersion,
  now: () => world().now,
  credentials: {
    email: DEMO_EMAIL,
    password: DEMO_PASSWORD,
    totp: DEMO_TOTP,
    emailCode: DEMO_EMAIL_CODE,
  },
  me() {
    const u = me(world());
    return { id: u.id, name: u.name, email: u.email, totp: u.totp };
  },
  workspaces() {
    const s = world();
    return s.workspaces
      .filter((w) => w.members.some((m) => m.user === s.me))
      .map((w) => view(s, w.id));
  },
  current() {
    const s = world();
    return view(s, s.currentWorkspace);
  },
  switchWorkspace(id) {
    mutate((s) => {
      workspace(s, id);
      s.currentWorkspace = id;
    });
  },
  async createWorkspace(name) {
    await latency();
    if (!name.trim()) throw new ExtrasError("x.err.name");
    return mutate((s) => {
      const id = nextId(s, "ws");
      s.workspaces.push({
        id,
        name: name.trim(),
        createdAt: s.now,
        members: [{ user: s.me, role: "admin", since: s.now }],
        invitations: [],
        audit: [
          {
            id: nextId(s, "aud"),
            at: s.now,
            actor: s.me,
            title: "Workspace created",
          },
        ],
      });
      s.currentWorkspace = id;
      return id;
    });
  },
  async renameWorkspace(id, name) {
    await latency();
    if (!name.trim()) throw new ExtrasError("x.err.name");
    mutate((s) => {
      const w = admin(s, id);
      audit(s, id, `Renamed from “${w.name}” to “${name.trim()}”`);
      w.name = name.trim();
    });
  },
  async invite(ws, address, role) {
    await latency();
    if (!email(address)) throw new ExtrasError("x.err.email");
    mutate((s) => {
      const w = admin(s, ws);
      const lower = address.trim().toLowerCase();
      if (
        w.invitations.some((i) => i.email === lower) ||
        w.members.some(
          (m) => s.users.find((u) => u.id === m.user)?.email === lower,
        )
      )
        throw new ExtrasError("x.err.duplicate");
      w.invitations.unshift({
        id: nextId(s, "inv"),
        email: lower,
        role,
        at: s.now,
        by: s.me,
      });
      audit(s, ws, `Invited ${lower} as ${role}`);
    });
  },
  async revokeInvitation(ws, id) {
    await latency(200);
    mutate((s) => {
      const w = admin(s, ws);
      const inv = w.invitations.find((i) => i.id === id);
      w.invitations = w.invitations.filter((i) => i.id !== id);
      if (inv) audit(s, ws, `Invitation for ${inv.email} revoked`);
    });
  },
  async setMemberRole(ws, user, role) {
    await latency(250);
    mutate((s) => {
      const w = admin(s, ws);
      const m = w.members.find((x) => x.user === user);
      if (!m) throw new ExtrasError("x.err.forbidden");
      // One admin per workspace (Owner decision O5): handing over moves it.
      if (role === "admin") {
        w.members.forEach((x) => {
          if (x.role === "admin") x.role = "member";
        });
      } else if (m.role === "admin") throw new ExtrasError("x.err.lastAdmin");
      m.role = role;
      const name = s.users.find((u) => u.id === user)?.name ?? user;
      audit(
        s,
        ws,
        role === "admin"
          ? `Admin role handed to ${name}`
          : `${name} is now a member`,
      );
    });
  },
  async removeMember(ws, user) {
    await latency(250);
    mutate((s) => {
      const w = admin(s, ws);
      if (user === s.me) throw new ExtrasError("x.err.lastAdmin");
      const name = s.users.find((u) => u.id === user)?.name ?? user;
      w.members = w.members.filter((m) => m.user !== user);
      s.projects
        .filter((p) => p.workspace === ws)
        .forEach((p) => (p.members = p.members.filter((m) => m.user !== user)));
      audit(s, ws, `${name} removed from the workspace`);
    });
  },
  projectMembers(id) {
    const s = world();
    const p = s.projects.find((x) => x.id === id);
    if (!p) return [];
    return p.members.map((m) => ({
      id: m.user,
      name: s.users.find((u) => u.id === m.user)?.name ?? m.user,
      role: m.role,
      me: m.user === s.me,
    }));
  },
  async elevateToOwner(id, password, totp) {
    await latency(500);
    mutate((s) => {
      const p = s.projects.find((x) => x.id === id);
      if (!p) throw new ExtrasError("x.err.forbidden");
      admin(s, p.workspace);
      const u = me(s);
      if (password !== u.password || (u.totp && totp !== DEMO_TOTP))
        throw new ExtrasError("x.err.stepUp");
      const owners = p.members.filter(
        (m) => m.role === "owner" && m.user !== s.me,
      );
      const mine = p.members.find((m) => m.user === s.me);
      if (mine) mine.role = "owner";
      else p.members.push({ user: s.me, role: "owner" });
      audit(
        s,
        p.workspace,
        `${u.name} became Owner of ${p.name} after re-authentication`,
      );
      log(
        s,
        p,
        "security",
        `${u.name} granted themselves the Owner role`,
        `Workspace admin elevation with fresh re-authentication. Existing Owners notified: ${owners.length ? owners.map((o) => s.users.find((x) => x.id === o.user)?.name).join(", ") : "none"}.`,
      );
    });
  },
  async createProject(input: NewProject) {
    await latency(700);
    const cents = Math.round(Number(input.ceiling) * 100);
    if (!input.name.trim()) throw new ExtrasError("x.err.name");
    if (!/^[\w.-]+\/[\w.-]+$/.test(input.repository.trim()))
      throw new ExtrasError("x.err.repo");
    if (!Number.isFinite(cents) || cents <= 0)
      throw new ExtrasError("x.err.ceiling");
    return mutate((s) => {
      const ws = s.currentWorkspace;
      if (
        !s.connections.some(
          (c) =>
            c.workspace === ws &&
            c.provider === "github" &&
            c.status !== "revoked",
        )
      )
        throw new ExtrasError("x.err.github");
      const id = nextId(s, "prj");
      const cat = () => ({ settled: 0, reserved: 0, provisional: 0 });
      const p = {
        id,
        workspace: ws,
        name: input.name.trim(),
        goal: input.goal.trim(),
        repository: input.repository.trim(),
        createdAt: s.now,
        members: [{ user: s.me, role: "owner" as const }],
        mode: input.mode,
        capacity: Math.max(1, Math.min(20, input.capacity)),
        plans: [],
        active: null,
        tasks: [],
        attempts: [],
        results: [],
        activity: [],
        finance: {
          currency: "USD",
          version: 1,
          ceiling: cents,
          settled: 0,
          reserved: 0,
          provisional: 0,
          unknownLiabilities: 0,
          paused: false,
          categories: {
            ai: cat(),
            compute: cat(),
            storage: cat(),
            transfer: cat(),
          },
          approvals: [
            {
              id: nextId(s, "apr"),
              actor: s.me,
              previous: 0,
              total: cents,
              version: 1,
              at: s.now,
            },
          ],
        },
        timers: [],
        complete: false,
        closed: false,
        revision: 1,
      };
      s.projects.push(p);
      log(
        s,
        p,
        "security",
        "Project created",
        `Remote repository ${p.repository} attached through the GitHub App installation. Request a plan to begin; nothing runs before activation.`,
      );
      audit(s, ws, `Project ${p.name} created`);
      return id;
    });
  },
  async closeProject(id) {
    await latency(400);
    mutate((s) => {
      const p = project(s, id);
      if (myRole(s, p) !== "owner") throw new ExtrasError("x.err.owner");
      p.closed = true;
      log(
        s,
        p,
        "security",
        "Project closed",
        "The final report and provenance are preserved. No new attempt can start.",
      );
    });
  },
  async addConnection(input: NewConnection) {
    await latency(900);
    if (!input.label.trim() || !input.account.trim())
      throw new ExtrasError("x.err.name");
    mutate((s) => {
      admin(s, s.currentWorkspace);
      const mode =
        input.provider === "github"
          ? "repository"
          : input.provider === "aws"
            ? "infrastructure"
            : "api";
      s.connections.push({
        id: nextId(s, "conn"),
        workspace: s.currentWorkspace,
        provider: input.provider,
        label: input.label.trim(),
        account: input.account.trim(),
        mode,
        status: "unverified",
        scope:
          mode === "repository"
            ? "Selected repositories"
            : mode === "infrastructure"
              ? "Worker cluster"
              : "Model API",
        reason: "Consent recorded. Verify it before tasks can use it.",
        version: 1,
        operational: false,
        verifiedUntil: null,
      });
      audit(s, s.currentWorkspace, `Connection ${input.label.trim()} added`);
    });
  },
  async verifyConnection(id) {
    await latency(1100);
    mutate((s) => {
      const c = s.connections.find(
        (x) => x.id === id && x.workspace === s.currentWorkspace,
      );
      if (!c || c.status === "revoked")
        throw new ExtrasError("x.err.forbidden");
      c.status = "recorded_verified";
      c.operational = true;
      c.version += 1;
      c.verifiedUntil = s.now + 30 * 86400000;
      c.reason = "Verified by the simulated controller just now.";
    });
  },
  async revokeConnection(id) {
    await latency(500);
    mutate((s) => {
      admin(s, s.currentWorkspace);
      const c = s.connections.find(
        (x) => x.id === id && x.workspace === s.currentWorkspace,
      );
      if (!c) throw new ExtrasError("x.err.forbidden");
      c.status = "revoked";
      c.operational = false;
      c.reason =
        "Revoked. Tasks that needed it stay blocked until another connection is verified.";
      audit(s, s.currentWorkspace, `Connection ${c.label} revoked`);
    });
  },
  async retryTask(pid, tid) {
    await latency(300);
    mutate((s) => {
      const p = project(s, pid);
      if (myRole(s, p) === "viewer") throw new ExtrasError("x.err.role");
      const t = p.tasks.find((x) => x.id === tid);
      if (!t || t.status !== "failed") throw new ExtrasError("x.err.state");
      t.status = "ready";
      t.blockers = [];
      log(
        s,
        p,
        "execution",
        `${t.id} retried by a person`,
        "A new attempt of the same task; the failed attempt and its cost stay in the history.",
        t.id,
      );
    });
  },
  async pauseTask(pid, tid) {
    await latency(300);
    mutate((s) => {
      const p = project(s, pid);
      if (myRole(s, p) === "viewer") throw new ExtrasError("x.err.role");
      const t = p.tasks.find((x) => x.id === tid);
      if (!t || !["ready", "blocked", "planned", "failed"].includes(t.status))
        throw new ExtrasError("x.err.state");
      t.status = "paused";
      t.blockers = [
        "Paused by a person. It will not be admitted until resumed.",
      ];
      log(
        s,
        p,
        "execution",
        `${t.id} paused`,
        "No new attempt is admitted for this task.",
        t.id,
      );
    });
  },
  async resumeTask(pid, tid) {
    await latency(300);
    mutate((s) => {
      const p = project(s, pid);
      if (myRole(s, p) === "viewer") throw new ExtrasError("x.err.role");
      const t = p.tasks.find((x) => x.id === tid);
      if (!t || t.status !== "paused") throw new ExtrasError("x.err.state");
      t.status = "planned";
      t.blockers = [];
      log(
        s,
        p,
        "execution",
        `${t.id} resumed`,
        "The task is eligible again when its dependencies are accepted.",
        t.id,
      );
    });
  },
  async changePassword(current, next) {
    await latency(600);
    mutate((s) => {
      const u = me(s);
      if (current !== u.password) throw new ExtrasError("x.err.stepUp");
      if (next.length < 12) throw new ExtrasError("x.err.short");
      u.password = next;
      s.sessions = s.sessions.filter((x) => x.current);
      notify(s, {
        project: null,
        title: "Password changed",
        detail: "Every other session was signed out.",
        tone: "info",
      });
    });
  },
  async setTotp(enabled, code) {
    await latency(500);
    mutate((s) => {
      if (code !== DEMO_TOTP) throw new ExtrasError("x.err.code");
      me(s).totp = enabled;
      notify(s, {
        project: null,
        title: enabled ? "Authenticator enrolled" : "Authenticator removed",
        detail: enabled
          ? "Sign-in now asks for a code."
          : "Sign-in no longer asks for a code.",
        tone: "info",
      });
    });
  },
  sessions: () => world().sessions.map((x) => ({ ...x })),
  async revokeSession(id) {
    await latency(300);
    mutate((s) => {
      s.sessions = s.sessions.filter((x) => x.id !== id || x.current);
    });
  },
  notifications() {
    const s = world();
    const mine = new Set(
      s.projects.filter((p) => myRole(s, p)).map((p) => p.id),
    );
    return s.notifications
      .filter((n) => !n.project || mine.has(n.project))
      .map((n) => ({ ...n }));
  },
  markRead(id) {
    mutate((s) => {
      s.notifications.forEach((n) => {
        if (!id || n.id === id) n.read = true;
      });
    });
  },
  speed: () => world().speed,
  setSpeed,
  reset,
};
