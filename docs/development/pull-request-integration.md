---
title: Pull Request Integration and Repository Settings
status: Implemented; live settings applied 2026-12-27
category: development
last-reviewed: 2026-12-27
tags: [github, ci, integration, security]
---

# Pull request integration and repository settings

This document records how a change reaches `main` and which GitHub settings enforce it. It replaces the routine merge controller of 2026-10-25, which the Owner decided to remove on 2026-12-27.

## Merge process

1. Work on a branch with a conventional prefix: `feat/`, `fix/`, `ci/`, `docs/` or `chore/`. Do not use an agent name as a prefix.
2. Open a pull request against `main`. Its title becomes the commit title.
3. The Owner reviews the change and merges it with **Squash and merge**, or selects **Enable auto-merge** so that GitHub merges it when every requirement passes. GitHub then deletes the branch.

Agents do not merge, enable auto-merge, change a ruleset or bypass a check without an explicit Owner instruction for that action. This applies to every pull request; no path is exempt.

## Single-account limitation

The Owner and the agents use the same GitHub account, `ygtdmr` (ID `72071644`). GitHub cannot distinguish them, so a review, label, comment or merge under that account does not prove independent human authorization. GitHub also does not let authors approve their own pull requests. The ruleset therefore requires zero approvals, and [CODEOWNERS](../../.github/CODEOWNERS) is advisory. The rule that agents do not merge is procedural, not enforced by GitHub.

## Rulesets

The files in `.github/rulesets/` are the reviewed configuration. Neither ruleset has a bypass actor, so both also apply to the Owner. `ci.py repository` rejects a weaker file. It does not read the live settings: after changing a file, apply it to GitHub and compare the result.

| Ruleset | Applies to | Rules |
| --- | --- | --- |
| [`main`](../../.github/rulesets/main.json) (ID `25836182`) | `main` | Pull request with squash only, resolved conversations, **Required checks** from GitHub Actions on an up-to-date branch, CodeQL without security alerts of medium or higher severity, linear history, no force push, no deletion |
| [`release-tags`](../../.github/rulesets/release-tags.json) (ID `30626947`) | `v*` tags | A published tag cannot be moved or deleted |

```sh
gh api -X PUT repos/ygtdmr/rolvya/rulesets/25836182 --input .github/rulesets/main.json
gh api -X PUT repos/ygtdmr/rolvya/rulesets/30626947 --input .github/rulesets/release-tags.json
```

## Other live settings

| Area | Setting |
| --- | --- |
| Merging | Squash only; the commit title is the pull request title; auto-merge and **Update branch** available; merged branches deleted |
| Actions | Only actions owned by GitHub, pinned to a full commit SHA; read-only default token; Actions cannot approve pull requests |
| Fork pull requests | Every external contributor needs approval before workflows run |
| Dependencies | Dependabot alerts and security updates on; grouped monthly version updates in [dependabot.yml](../../.github/dependabot.yml) |
| Code and secrets | CodeQL default setup, secret scanning, push protection and private vulnerability reporting on |
| Releases | Immutable releases on |
| Features | Issues on; Wiki, Projects and Discussions off |

Dependabot cannot regenerate `apps/web/THIRD_PARTY_NOTICES.md`. A frontend update that changes shipped packages can therefore fail `npm run licenses` until the notices are updated in that pull request.

## Continuous integration

[CI](../../.github/workflows/ci.yml) runs pull request code with a read-only token, no repository secrets, no persistent checkout credentials and no shared build cache. The **Required checks** job succeeds only if every applicable job succeeded. A new push cancels the older run of the same pull request; runs on `main` are never cancelled.

[ci.py](../../.github/scripts/ci.py) discovers the Rust and frontend manifests, checks documentation links, the MIT notice, CODEOWNERS and the ruleset files, and requires a [project status](../project/status.md) update with source changes. Passing checks do not prove that a change is safe.

Related: [review governance](review-process.md), [testing](testing.md), [engineering standards](standards.md), [dependency advisories](dependency-advisories.md).
