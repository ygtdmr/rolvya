# Contributing to Rolvya

Rolvya is in pre-release development. For a larger change, open an issue first so that the scope can be agreed.

1. Read [AGENTS.md](AGENTS.md) and the [documentation index](docs/README.md). Approved decisions are in the [decision register](docs/decisions/README.md).
2. Branch from `main` with a conventional prefix: `feat/`, `fix/`, `ci/`, `docs/` or `chore/`.
3. Add or update tests for changed behavior, and update [project status](docs/project/status.md) when code changes.
4. Open a pull request with a conventional title, such as `fix(web): keep focus after a tree selection`. The title becomes the commit title on `main`.

Merging needs a passing **Required checks** job, a clean CodeQL result, resolved conversations and a branch that is up to date with `main`. Workflows on pull requests from forks start only after the Owner approves them. See [pull request integration](docs/development/pull-request-integration.md).

Report vulnerabilities privately as described in [SECURITY.md](SECURITY.md). Contributions are licensed under the [MIT License](LICENSE).
