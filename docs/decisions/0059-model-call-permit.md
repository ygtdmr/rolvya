# ADR 0059 — An Owner's permit pays for model calls

Status: **Approved** by the Owner on 2027-01-02, merged with PR #140; implemented and tested against a simulated provider only. No real model has been called, and starting workers stays closed in production.
Date: 2027-01-02
Owner instruction: Shown the rules, the alternatives and the remaining risk below, the Owner accepted that a project Owner permits paid model calls in the panel with the password entered again.

## Context

Until now every model call needed its own evidence record signed by a key outside the controller. Nobody can sign while a worker waits for its next call, so production had no issuer and refused every call. What an Owner can decide beforehand is a limit: which account, which models, how much and until when.

## Decision

1. **Scope.** A permit covers one project, one provider account with one version of its key, and the chosen models.
2. **Limits.** It has a total in US dollars, at most 1,000, and an end after at most seven days. A call that could outlast the permit is refused.
3. **Prices are part of it.** The panel shows the price lines and the day on which they were compared with the provider's page. The approval covers a digest of that list. A controller with another list refuses the approval, and a permit keeps the prices that its Owner saw.
4. **Every call is paid beforehand.** In the transaction that records a call, the controller takes the [most that the call can cost](../development/scoped-provider-proxy.md#price-limit-and-usage-of-a-call-2027-01-02) from the permit. Nothing is given back, so a call with an unclear result counts in full. The database enforces total, time and end as well.
5. **Nothing else is loosened.** The project budget, the amount reserved for the attempt, the restore hold, the check of the account and the worker's identity still apply. A permit raises no budget.
6. **Cancelling takes effect at once** and needs no password, because it only removes authority. The permit is asked again before the key is opened and before the request leaves. An answer that arrives after a cancellation is still delivered: it is already billed. Disabling the Owner who gave the permit, or taking the role away, ends it too. A new permit ends the earlier one, so two totals never add up.
7. **Model calls only.** Starting a worker at AWS still needs its own evidence in all nine domains and stays closed.

The permit uses the existing exact-action approval, as for a [budget increase](0010-inflight-budget.md) or a [restore release](0056-restore-hold-release.md): password, a second factor if the account has one, one use, and only for the reviewed terms.

### The account

The host configuration names one account and its models; without that section there is none. Three steps come before a permit:

- **Key:** the host operator stores the API key with [`model-key-intake`](../operations/controller-installation.md#model-account). It is encrypted in the database and never reaches the panel, a worker or a log. Admin keys are refused.
- **Approval:** an Owner approves this account with this key version and these models, with the password. The controller builds the approval itself.
- **Check:** the controller asks the provider for each model with the stored key. That is free and valid for 30 days. It proves that the key works and the models exist. It proves neither who is billed nor the balance or the spending limit of the account.

Replacing the key needs a new approval, check and permit. Anthropic is the first provider; subscriptions are not used.

## Consequences

- The gate for each call is the permit instead of a signed evidence record. The launch of a worker is unaffected.
- Reserved amounts are higher than the bill. A permit can be used up although the provider charged less.
- New price lines need a new version of the controller, because the prices are part of the program.
- Whoever takes over the controller host completely can read the API key and use it without any permit. Only a low spending limit at the provider protects against that, and the panel says so.
- The password protects against somebody with an open session and against an agent that acts in the name of the Owner. It does not protect against a compromised host.

## Alternatives

- **A signature on the Owner's computer** adds a key file that an agent working there could use. Only the Owner knows the password.
- **Signed evidence for each call** would need a signing key on the controller that signs for itself, which proves nothing.
- **Only the project budget** limits the sum, but neither the time nor the models, and nobody would have seen the prices.
