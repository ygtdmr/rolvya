# ADR 0054 — Creating a project in the panel

Status: **Proposed 2026-12-28; implemented on a branch; approved when the Owner merges it**
Date: 2026-12-28
Owner instruction: The Owner asked for project creation after the first installed controller had no way to create one. Who may create a project, and the details below, were chosen during implementation.

## Context

A production installation could enroll its first human but had no command or route that creates a project. Existing projects could only be bound from host records ([ADR 0024](0024-project-human-roles.md)). Workspaces, whose admins will create projects, are designed but not implemented.

## Decision

1. **Only the installation's first enrolled human may create a project.** This is the person verified by the signed host statement. The workspace design makes the same person the admin of the default workspace, so the rule can widen later without taking a right away from anyone.
2. **`POST /api/control/v1/projects`** takes a name and a random request key. It needs a current login and the CSRF token. It asks for no fresh password, because it changes nothing that exists and permits no spending.
3. **One transaction** writes the project, its authenticated human binding, the first Owner membership, the history and a `project_created` governance event. The first human becomes Owner.
4. **A repeated request creates nothing.** The project identifier is derived from the request key. The same key with another name is refused.
5. **A new project is empty.** It has no plan, budget, connection or worker. Each still needs its own approval. The recorded scheduling principal is `controller-scheduler`, which is not a human and cannot approve plans or budgets.
6. **Limits:** the name is one line of 1 to 120 characters and cannot be changed yet; an installation holds at most 100 projects.

## Consequences

- People invited to a project cannot create their own until workspaces exist.
- Projects cannot be renamed, archived or deleted yet.
- Migration `0032_project_profiles.sql` stores the name. Older projects keep their identifier as their name.

## Alternatives

- **A host command** would keep the browser out of it, but the Owner would need server access for each project.
- **Every signed-in human** may create a project: refused for now, because an invited viewer would gain a new right.
- **Implementing workspaces first** is the approved direction, but much larger than what an empty installation needs.
