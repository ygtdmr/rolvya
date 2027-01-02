import {
  BudgetFailure,
  type ActionCommand,
  type ActionReceipt,
  type BudgetCommand,
  type BudgetProposal,
} from "../api/budget";
import type {
  PlanConversation,
  PlanConversations,
  PlanDraftReceipt,
  PlanProposal,
  PlanReview,
} from "../api/plan";
import type { ModelSetup, PermitProposal } from "../api/model-access";
import type { RepositoryProposal, RepositorySetup } from "../api/repository";
import type { RestoreHold, RestoreProposal } from "../api/restore";
import type { AuthState } from "../auth/session";
import { activate, log, nextId, notify } from "./engine";
import { planCosts } from "./planner";
import { hash, hex, omit } from "./random";
import { planVersion } from "./seed";
import { myRole, visibleProjects } from "./source";
import { latency, mutate, world } from "./store";
import {
  DEMO_TOTP,
  DEMO_EMAIL_CODE,
  type SimPlanVersion,
  type SimProject,
  type SimState,
} from "./state";

const fresh: AuthState = {
  phase: "checking",
  stage: "primary",
  password: true,
  email: true,
  message: "",
  session: null,
  challenge: null,
  supportUrl: null,
};

/**
 * The demo's stand-in for `BrowserSession`: the same public methods, answered
 * by the simulated controller. Every sign-in, plan and budget path of the
 * panel runs unchanged; nothing leaves the browser.
 */
export class SimSession {
  #state: AuthState = fresh;
  #listeners = new Set<() => void>();
  #pendingEmail: string | null = null;

  getSnapshot = () => this.#state;
  /** The demo has no restored project. */
  restoreHold = async (project: string): Promise<RestoreHold | null> => {
    if (!project) throw new BudgetFailure(401);
    return null;
  };
  restoreRelease = async (
    project: string,
    input: ActionCommand<RestoreProposal> | { status: string },
  ): Promise<ActionReceipt> => {
    throw new BudgetFailure(project && input ? 409 : 401);
  };
  /** The demo connects repositories through its own simulated features. */
  repositorySetup = async (
    project: string,
  ): Promise<RepositorySetup | null> => {
    if (!project) throw new BudgetFailure(401);
    return null;
  };
  repositoryPrepare = async (
    project: string,
    binding: Record<string, unknown>,
  ): Promise<RepositoryProposal> => {
    throw new BudgetFailure(project && binding ? 409 : 401);
  };
  repositoryConsent = async (
    project: string,
    input: ActionCommand<RepositoryProposal> | { status: string },
  ): Promise<ActionReceipt> => {
    throw new BudgetFailure(project && input ? 409 : 401);
  };
  /** The demo calls no model and spends nothing. */
  modelSetup = async (project: string): Promise<ModelSetup | null> => {
    if (!project) throw new BudgetFailure(401);
    return null;
  };
  modelPrepare = async (project: string): Promise<RepositoryProposal> => {
    throw new BudgetFailure(project ? 409 : 401);
  };
  modelConnect = async (
    project: string,
    input: ActionCommand<RepositoryProposal> | { status: string },
  ): Promise<ActionReceipt> => {
    throw new BudgetFailure(project && input ? 409 : 401);
  };
  modelCheck = async (project: string): Promise<void> => {
    throw new BudgetFailure(project ? 409 : 401);
  };
  modelPermit = async (
    project: string,
    input: ActionCommand<PermitProposal> | { status: string },
  ): Promise<ActionReceipt> => {
    throw new BudgetFailure(project && input ? 409 : 401);
  };
  modelCancel = async (project: string, permit: string): Promise<void> => {
    throw new BudgetFailure(project && permit ? 409 : 401);
  };
  subscribe = (listener: () => void) => {
    this.#listeners.add(listener);
    return () => {
      this.#listeners.delete(listener);
    };
  };
  #set(next: Partial<AuthState>) {
    this.#state = { ...this.#state, ...next };
    this.#listeners.forEach((l) => l());
  }
  #me() {
    const s = world();
    return s.users.find((u) => u.id === s.me)!;
  }
  #authenticated(assurance: "primary" | "totp" | "recovery") {
    const s = world();
    mutate((w) => {
      w.signedIn = true;
      w.assurance = assurance;
      w.signedInAt = w.now;
    });
    this.#set({
      phase: "authenticated",
      stage: "primary",
      message: "",
      challenge: null,
      session: {
        user: this.#me().email,
        session: hex(s.seq, 32),
        generation: 1,
        assurance,
        absoluteExpires: Math.floor(s.now / 1000) + 12 * 3600,
        lastHumanAt: Math.floor(s.now / 1000),
        // The demo creates projects through its own simulated features.
        createsProjects: false,
      },
    });
  }

  /** The demo has its own form (`Extras.createProject`), so this is never offered. */
  createProject = (): Promise<string> => Promise.reject(new BudgetFailure(403));
  start = async () => {
    this.#set({ phase: "checking", session: null });
    await latency(250);
    if (world().signedIn) this.#authenticated(world().assurance);
    else this.#set({ ...fresh, phase: "unauthenticated" });
  };
  async #login(work: () => "ok" | "factor" | "email" | "denied") {
    const previous = this.#state.phase;
    this.#set({ phase: "authenticating", message: "" });
    await latency(500);
    const outcome = work();
    if (outcome === "ok")
      this.#authenticated(this.#state.stage === "factor" ? "totp" : "primary");
    else if (outcome === "factor")
      this.#set({
        phase: "factor_required",
        stage: "factor",
        message: "Complete your enrolled second factor.",
      });
    else if (outcome === "email")
      this.#set({
        phase: "email_pending",
        stage: "email",
        challenge: hex(Date.now(), 32),
        message:
          "Demo: no email is sent. The email would hold a sign-in link and the code 24681357.",
      });
    else
      this.#set({
        phase: previous === "authenticating" ? "unauthenticated" : previous,
        message:
          "Unable to verify these credentials. Try again or begin sign-in again.",
      });
  }
  password = (email: string, password: string) =>
    this.#login(() => {
      const u = this.#me();
      if (email.trim().toLowerCase() !== u.email || password !== u.password)
        return "denied";
      return u.totp ? "factor" : "ok";
    });
  factor = (kind: "totp" | "recovery", code: string) =>
    this.#login(() =>
      (kind === "totp" && code === DEMO_TOTP) ||
      (kind === "recovery" && code.replace(/\W/g, "").length >= 8)
        ? "ok"
        : "denied",
    );
  email = (email: string) =>
    this.#login(() => {
      this.#pendingEmail = email;
      return "email";
    });
  confirmEmail = (kind: "magic_link" | "otp", secret: string) =>
    this.#login(() =>
      this.#pendingEmail?.trim().toLowerCase() === this.#me().email &&
      (kind === "magic_link" || secret === DEMO_EMAIL_CODE)
        ? "ok"
        : "denied",
    );
  confirmLink = () => this.#login(() => "ok");
  beginAgain = async () => {
    this.#pendingEmail = null;
    this.#set({ ...fresh, phase: "unauthenticated" });
  };
  invalidate = async (
    phase: "expired" | "revoked" = "expired",
    message = "Your session is no longer available. Sign in again.",
  ) => {
    mutate((w) => {
      w.signedIn = false;
    });
    this.#set({ ...fresh, phase, message });
  };
  renew = async () => {
    this.#set({ phase: "renewing", session: null });
    await latency(300);
    this.#authenticated(world().assurance);
  };
  logout = async () => {
    this.#set({ phase: "signing_out", session: null });
    await latency(300);
    mutate((w) => {
      w.signedIn = false;
    });
    this.#set({ ...fresh, phase: "unauthenticated", message: "Signed out." });
  };
  dispose = () => {
    this.#listeners.clear();
  };

  // ---- Project commands --------------------------------------------------

  #project(id: string, owner = true): SimProject {
    const s = world();
    if (!s.signedIn) throw new BudgetFailure(401);
    const p = visibleProjects(s).find((x) => x.id === id);
    if (!p) throw new BudgetFailure(403);
    if (owner && myRole(s, p) !== "owner") throw new BudgetFailure(403);
    return p;
  }

  /** The shared exact-action ceremony: prepare, fresh proof, commit. */
  async #ceremony<P>(
    project: string,
    kind: "budget" | "plan",
    input: ActionCommand<P> | { status: string },
    fingerprint: (p: P) => string,
    commit: (s: SimState, p: SimProject, proposal: P) => Partial<ActionReceipt>,
  ): Promise<ActionReceipt> {
    await latency(400);
    const p = this.#project(project);
    const s = world();
    const serverNow = Math.floor(s.now / 1000);
    const me = this.#me();
    if ("status" in input) {
      const a = s.actions.find((x) => x.action === input.status);
      if (!a) throw new BudgetFailure(404);
      return a.committed
        ? {
            state: "committed",
            action: a.action,
            financialSequence: kind === "budget" ? s.seq : null,
            ...(kind === "plan" ? { activationSequence: s.seq } : {}),
          }
        : {
            state: "pending",
            action: a.action,
            password: true,
            email: false,
            totp: me.totp,
            proofExpiresAt: a.proofUntil,
            serverNow,
          };
    }
    const fp = fingerprint(input.proposal);
    if (input.stage === "prepare") {
      const action = hex(hash(fp) + s.seq, 32);
      mutate((w) => {
        w.actions.push({
          action,
          project,
          kind,
          fingerprint: fp,
          proofUntil: null,
          challenge: null,
          committed: false,
        });
      });
      return {
        state: "pending",
        action,
        password: true,
        email: false,
        totp: me.totp,
        proofExpiresAt: null,
        serverNow,
      };
    }
    const a = s.actions.find((x) => x.action === input.action);
    if (!a || a.fingerprint !== fp || a.project !== project)
      throw new BudgetFailure(409);
    if (input.stage === "password") {
      if (
        input.password !== me.password ||
        (me.totp && input.totp !== DEMO_TOTP)
      )
        throw new BudgetFailure(422);
      mutate(() => {
        a.proofUntil = serverNow + 300;
      });
      return {
        state: "pending",
        action: a.action,
        password: true,
        email: false,
        totp: me.totp,
        proofExpiresAt: a.proofUntil,
        serverNow,
      };
    }
    if (input.stage === "email") {
      a.challenge = hex(s.seq + 3, 32);
      return {
        state: "email_pending",
        action: a.action,
        challenge: a.challenge,
      };
    }
    if (input.stage === "email_confirm") {
      if (input.secret !== DEMO_TOTP) throw new BudgetFailure(422);
      mutate(() => {
        a.proofUntil = serverNow + 300;
      });
      return {
        state: "pending",
        action: a.action,
        password: false,
        email: true,
        totp: me.totp,
        proofExpiresAt: a.proofUntil,
        serverNow,
      };
    }
    // execute
    if (!a.proofUntil || a.proofUntil < serverNow) throw new BudgetFailure(422);
    const extra = mutate((w) => {
      a.committed = true;
      return commit(w, p, input.proposal);
    });
    return {
      state: "committed",
      action: a.action,
      financialSequence: null,
      ...extra,
    } as ActionReceipt;
  }

  budget = (project: string, input: BudgetCommand | { status: string }) =>
    this.#ceremony<BudgetProposal>(
      project,
      "budget",
      input,
      (b) => `${b.expectedVersion}:${b.currency}:${b.previous}:${b.total}`,
      (s, p, b) => {
        const f = p.finance;
        if (b.expectedVersion !== f.version || String(f.ceiling) !== b.previous)
          throw new BudgetFailure(409);
        const total = Number(b.total);
        f.approvals.push({
          id: nextId(s, "apr"),
          actor: s.me,
          previous: f.ceiling,
          total,
          version: f.version + 1,
          at: s.now,
        });
        f.ceiling = total;
        f.version += 1;
        const resumed = f.paused;
        f.paused = false;
        log(
          s,
          p,
          "financial",
          `Ceiling raised to ${(total / 100).toFixed(2)} ${f.currency}`,
          `Owner approval with fresh re-authentication, budget version ${f.version}. ${resumed ? "Admission blockers are re-evaluated; new work resumes." : "No new work was paused."}`,
        );
        notify(s, {
          project: p.id,
          title: `${p.name}: ceiling raised`,
          detail: `New ceiling ${(total / 100).toFixed(2)} ${f.currency}.`,
          tone: "ok",
        });
        return { financialSequence: s.seq };
      },
    );

  planActivation = (
    project: string,
    input: ActionCommand<PlanProposal> | { status: string },
  ) =>
    this.#ceremony<PlanProposal>(
      project,
      "plan",
      input,
      (x) => `${x.planId}:${x.version}:${x.fingerprint}`,
      (s, p, x) => {
        const v = p.plans.find(
          (pv) =>
            pv.planId === x.planId && pv.version === x.version && !pv.deleted,
        );
        if (!v || v.fingerprint !== x.fingerprint || p.active)
          throw new BudgetFailure(409);
        activate(s, p, v);
        notify(s, {
          project: p.id,
          title: `${p.name}: plan v${v.version} activated`,
          detail: "Ready tasks are admitted within the approved budget.",
          tone: "info",
        });
        return { financialSequence: null, activationSequence: s.seq };
      },
    );

  planDraft = async (
    project: string,
    goal: string,
  ): Promise<PlanDraftReceipt> => {
    await latency(1400);
    const p = this.#project(project);
    if (p.active) throw new BudgetFailure(409);
    return mutate((s) => {
      const version = Math.max(0, ...p.plans.map((v) => v.version)) + 1;
      const v = planVersion(goal, version, s.now, p.mode);
      p.plans.push(v);
      if (!p.goal) p.goal = goal;
      log(
        s,
        p,
        "security",
        `Plan v${version} drafted`,
        `The planning agent produced ${v.tasks.length} tasks with dependencies, acceptance criteria and three cost scenarios. Nothing runs before activation.`,
      );
      return {
        planId: v.planId,
        version,
        fingerprint: v.fingerprint,
        tasks: v.tasks.length,
      };
    });
  };

  #review(p: SimProject, v: SimPlanVersion): PlanReview {
    const head = this.#head(p);
    const c = planCosts(v.tasks, p.finance.currency);
    return {
      planning: "synthetic",
      planId: v.planId,
      version: v.version,
      fingerprint: v.fingerprint,
      state: v.activated ? "active" : "draft",
      head: head === v,
      goal: v.goal,
      tasks: v.tasks.map((t) => structuredClone(omit(t, ["cost", "duration"]))),
      ...c,
      budget: {
        version: p.finance.version,
        currency: p.finance.currency,
        ceiling: String(p.finance.ceiling),
      },
    };
  }
  #head(p: SimProject) {
    const live = p.plans.filter((v) => !v.deleted);
    return live.reduce<SimPlanVersion | undefined>(
      (a, b) => (!a || b.version > a.version ? b : a),
      undefined,
    );
  }
  planReview = async (project: string): Promise<PlanReview | null> => {
    await latency(300);
    const p = this.#project(project);
    const v = p.active ? p.plans.find((x) => x.activated) : this.#head(p);
    return v ? this.#review(p, v) : null;
  };
  planReviewAt = async (
    project: string,
    planId: string,
    version: number,
  ): Promise<PlanReview | null> => {
    await latency(250);
    const p = this.#project(project);
    const v = p.plans.find(
      (x) => x.planId === planId && x.version === version && !x.deleted,
    );
    return v ? this.#review(p, v) : null;
  };
  planConversations = async (project: string): Promise<PlanConversations> => {
    await latency(250);
    const p = this.#project(project);
    const head = this.#head(p);
    const conversations: PlanConversation[] = p.plans
      .filter((v) => !v.deleted)
      .sort((a, b) => b.version - a.version)
      .map((v) => ({
        planId: v.planId,
        version: v.version,
        fingerprint: v.fingerprint,
        state: v.activated ? "active" : "draft",
        head: v === head,
        goal: v.goal,
        createdAt: new Date(Math.floor(v.createdAt / 1000) * 1000)
          .toISOString()
          .replace(".000Z", "Z"),
        archived: v.archived,
      }));
    return {
      canDraft: !p.active,
      blocked: p.active ? "active_plan" : null,
      conversations,
      truncated: false,
    };
  };
  planConversationArchive = async (
    project: string,
    c: Pick<PlanConversation, "planId" | "version">,
    archived: boolean,
  ) => {
    await latency(250);
    const p = this.#project(project);
    mutate((s) => {
      const v = p.plans.find(
        (x) => x.planId === c.planId && x.version === c.version,
      );
      if (!v) throw new BudgetFailure(404);
      v.archived = archived;
      log(
        s,
        p,
        "security",
        `Plan v${v.version} ${archived ? "archived" : "restored"}`,
        "Archiving changes nothing about the plan or its execution.",
      );
    });
  };
  planConversationDelete = async (
    project: string,
    c: Pick<PlanConversation, "planId" | "version" | "fingerprint">,
  ) => {
    await latency(300);
    const p = this.#project(project);
    mutate((s) => {
      const v = p.plans.find(
        (x) => x.planId === c.planId && x.version === c.version,
      );
      if (!v || v.fingerprint !== c.fingerprint) throw new BudgetFailure(404);
      if (v.activated) throw new BudgetFailure(409);
      v.deleted = true;
      log(
        s,
        p,
        "security",
        `Draft v${v.version} deleted`,
        "A tombstone keeps the version number from being reused.",
      );
    });
  };
}
