# ADR 0058 — The controller creates role, secret and task definition per attempt

Status: **Approved** by the Owner on 2026-12-30; implemented and closed in production; its permissions and resources passed a [test at AWS](../operations/aws-qualification.md#results) on 2026-12-30, made by the test tool and not by the controller
Date: 2026-12-30
Owner instruction: Shown the alternatives below, the Owner approved that the controller creates and deletes one role, one secret and one task definition per attempt within a narrow, fixed limit.

## Context

A task role and a one-use secret serve exactly one attempt; the database refuses a second use. Until now both had to exist beforehand, together with a task definition that carries the address of that secret. Somebody would have had to add new ones for every attempt.

## Decision

1. **Only on approval.** An approved AWS workload may contain `attempt_resources`: the permissions boundary of every new role and the address of the worker listener. Its role and task definition then have the fixed name `rolvya-attempt-pattern`, which can never be launched. Without `attempt_resources` everything works as before.
2. **A narrow name space.** Roles live under `/rolvya/attempt/rolvya-attempt-…`, secrets under `rolvya/attempt/…`, task definitions in the family `rolvya-attempt-…`. The rest of the name is a digest of installation, project, attempt, epoch and purpose, so coding and verification have separate sets.
3. **A fixed upper limit.** Every new role carries the boundary [`attempt-boundary.json`](../../deploy/aws-worker/attempt-boundary.json), which the Owner creates. At most, a role can read secrets under `rolvya/attempt/`; its own policy names only its own secret. It may also use `kms:Decrypt`, only through Secrets Manager, because [AWS decrypts a secret with the rights of its reader](https://docs.aws.amazon.com/secretsmanager/latest/userguide/security-encryption.html); the first version forbade that and would have stopped every read. [`controller-policy.json`](../../deploy/aws-worker/controller-policy.json) lets the controller create roles only with this boundary, and neither change nor remove it. The controller cannot read a secret. It may look at roles named `rolvya-attempt-…` with and without the path, because AWS does not know the path of a missing role and checks the right for the bare name; every creation starts by asking whether the role exists.
4. **Written down first.** The plan is stored before the first AWS call. After a crash or a lost answer the controller finds everything by name and continues, without a second set.
5. **Compared, not trusted.** Everything is read back and compared before it counts: path, trust policy, boundary, policies, an empty secret, the whole task definition and its two labels. The definition and its labels are checked again immediately before launch. What lacks this attempt's tag is neither used nor deleted.
6. **Removed when nothing can use it.** Removal needs a task that is known to have stopped, or an attempt that ended without a submission. The task definition goes first, then the secret, then the role. The database enforces the order as well.
7. **Nothing is enabled.** In production, creation and removal end with the same closed gate as the launch, before anything is stored or sent.

## Consequences

- The controller gets the right to create roles. Whoever takes over the controller can create roles within the limit and give them access to the one-use secrets of running attempts, but reach nothing else in the account.
- AWS offers no narrower resource for deregistering a task definition. The controller could therefore deregister others in the same region; it cannot start or delete them.
- If the outcome of a launch stays unknown, the resources stay too, and so does a small charge for the secret. They need a manual look. The same holds for resources of attempts that a restored, older database does not know; the path and names make them easy to find.
- A new role can take some seconds to be usable. Creation therefore comes before the 90-second launch window.
- One more official AWS library, `aws-sdk-iam`.

## Alternatives

- **Roles made in advance by the Owner** need no such right, but every attempt uses one up.
- **The same roles again** need less right, but an identity leaked from an earlier attempt could read the secret of a later one.
