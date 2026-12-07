import { expect, it } from "vitest";
import { conversations, costs, review } from "../testing/plan-review";
import {
  parsePlanConversations,
  parsePlanDraft,
  parsePlanReview,
} from "./plan";

it("maps a valid review onto the shared task model without inventing status", () => {
  const r = parsePlanReview(review());
  expect(r.tasks.map((t) => [t.id, t.kind, t.status, t.mode])).toEqual([
    ["group-g", "group", "planned", null],
    ["task-a", "leaf", "planned", "api"],
    ["task-c", "leaf", "planned", "cli"],
  ]);
  expect(r.tasks[2]!.dependencies).toEqual(["group-g"]);
  expect(r.budget?.ceiling).toBe("100");
});

it("rejects malformed, dangling or unbounded review projections", () => {
  const cases: ((v: Record<string, unknown>) => void)[] = [
    (v) => (v.schema = 2),
    (v) => (v.fingerprint = "A".repeat(64)),
    (v) => (v.state = "superseded"),
    (v) => (v.tasks = []),
    (v) => ((v.tasks as Record<string, unknown>[])[1]!.parent = "missing"),
    (v) => ((v.tasks as Record<string, unknown>[])[2]!.dependencies = ["x"]),
    (v) => ((v.tasks as Record<string, unknown>[])[1]!.model = null),
    (v) => ((v.tasks as Record<string, unknown>[])[1]!.expectedTotal = "7.5"),
    (v) => (v.expected = { ...costs, total: "-1" }),
    (v) => (v.budget = { version: 0, currency: "USD", ceiling: "1" }),
    (v) => (v.tasks = [...(v.tasks as unknown[]), (v.tasks as unknown[])[0]]),
    (v) => delete v.head,
    (v) => (v.goal = ""),
    (v) => (v.goal = "g".repeat(1025)),
  ];
  for (const patch of cases) {
    const value = review();
    patch(value);
    expect(() => parsePlanReview(value)).toThrow();
  }
  expect(parsePlanReview({ ...review(), budget: null }).budget).toBeNull();
});

it("accepts only a complete draft receipt", () => {
  const ok = {
    schema: 1,
    state: "draft",
    planId: "main",
    version: 2,
    fingerprint: "b".repeat(64),
    tasks: 4,
  };
  expect(parsePlanDraft(ok).version).toBe(2);
  for (const patch of [{ state: "active" }, { version: 0 }, { tasks: 0 }])
    expect(() => parsePlanDraft({ ...ok, ...patch })).toThrow();
});

it("reads the conversation list without inventing goals or states", () => {
  const list = parsePlanConversations(conversations());
  expect(list.canDraft).toBe(true);
  expect(
    list.conversations.map((c) => [c.version, c.head, c.archived, c.goal]),
  ).toEqual([
    [2, true, false, "Deliver the reviewed goal"],
    [1, false, true, null],
  ]);
});

it("rejects inconsistent or malformed conversation lists", () => {
  const item = (v: Record<string, unknown>, i: number) =>
    (v.conversations as Record<string, unknown>[])[i]!;
  const cases: ((v: Record<string, unknown>) => void)[] = [
    (v) => (v.schema = 2),
    (v) => (v.canDraft = false),
    (v) => (v.blocked = "superseded"),
    (v) => (item(v, 0).state = "archived"),
    (v) => (item(v, 1).head = true),
    (v) => (item(v, 1).version = 2),
    (v) => (item(v, 0).createdAt = "yesterday"),
    (v) => (item(v, 0).fingerprint = "z".repeat(64)),
    (v) => (item(v, 0).goal = ""),
    (v) => (v.conversations = Array(201).fill(item(v, 0))),
  ];
  for (const patch of cases) {
    const value = conversations();
    patch(value);
    expect(() => parsePlanConversations(value)).toThrow();
  }
  const blocked = {
    ...conversations(),
    canDraft: false,
    blocked: "active_plan",
  };
  expect(parsePlanConversations(blocked).blocked).toBe("active_plan");
});
