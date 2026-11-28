import { expect, it } from "vitest";
import { costs, review } from "../testing/plan-review";
import { parsePlanDraft, parsePlanReview } from "./plan";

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
