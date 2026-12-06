/** Shared RC-03 review projection fixture, shaped like the controller response. */
export const costs = {
  currency: "USD",
  aiApi: "1",
  compute: "2",
  storage: "3",
  transfer: "1",
  total: "7",
};
export function review(): Record<string, unknown> {
  return {
    schema: 1,
    planning: "synthetic",
    planId: "main",
    version: 1,
    fingerprint: "a".repeat(64),
    state: "draft",
    head: true,
    goal: "Deliver the reviewed goal",
    tasks: [
      {
        id: "group-g",
        parent: null,
        kind: "group",
        required: true,
        dependencies: [],
        goal: "Deliver the goal",
        acceptanceCriteria: ["synthetic/required-artifacts-v1"],
        model: null,
        effort: null,
        accessMode: null,
        expectedTotal: null,
      },
      {
        id: "task-a",
        parent: "group-g",
        kind: "executable_leaf",
        required: true,
        dependencies: [],
        goal: "Synthetic bounded task",
        acceptanceCriteria: ["synthetic/artifact-v1"],
        model: "synthetic/model",
        effort: "medium",
        accessMode: "api_key",
        expectedTotal: "7",
      },
      {
        id: "task-c",
        parent: null,
        kind: "executable_leaf",
        required: true,
        dependencies: ["group-g"],
        goal: "Synthetic bounded task",
        acceptanceCriteria: ["synthetic/artifact-v1"],
        model: "synthetic/model",
        effort: "medium",
        accessMode: "cli_session",
        expectedTotal: "7",
      },
    ],
    optimistic: costs,
    expected: costs,
    pessimistic: costs,
    budget: { version: 1, currency: "USD", ceiling: "100", headroom: "100" },
  };
}

/** RC-10 conversation list fixture, shaped like the controller response. */
export function conversations(): Record<string, unknown> {
  return {
    schema: 1,
    canDraft: true,
    blocked: null,
    truncated: false,
    conversations: [
      {
        planId: "main",
        version: 2,
        fingerprint: "a".repeat(64),
        state: "draft",
        head: true,
        goal: "Deliver the reviewed goal",
        createdAt: "2026-12-07T10:00:00Z",
        archived: false,
      },
      {
        planId: "main",
        version: 1,
        fingerprint: "b".repeat(64),
        state: "draft",
        head: false,
        goal: null,
        createdAt: null,
        archived: true,
      },
    ],
  };
}
