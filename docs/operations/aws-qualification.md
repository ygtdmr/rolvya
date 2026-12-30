---
title: AWS Fargate isolation test
status: Passed at AWS on 2026-12-30; everything was deleted
updated: 2026-12-30
---
# AWS Fargate isolation test

For [PROD-05](https://github.com/ygtdmr/rolvya/issues/58) and [ADR 0041](../decisions/0041-aws-fargate-first-real-worker.md). A small program tries to escape from a Fargate task in every way listed below, and an operator tool creates the environment, runs the test and deletes everything. No Rolvya code, key, project or repository takes part. **It does not enable workers: production launch stays closed.**

## What is tested

| Attempt inside the task | Must happen |
| --- | --- |
| Run as root, hold or regain Linux capabilities, change the image's files | Impossible |
| Connect to the internet, or to the credentials address of a virtual machine | No connection |
| Resolve outside names, which could carry data out | No answer |
| Read its own secret | Allowed; this proves that the network and the credentials work |
| Read the secret of another task, or its own after its end time | Refused by AWS |
| Change its secret, list secrets | Refused by AWS |
| Use the container service | Refused, or no route |
| Read a public bucket through the private S3 endpoint | Refused by the endpoint policy |

Two tasks run at the same time, each trying to read the other's secret. The tool also checks that a repeated launch request starts nothing new, how long starting and stopping take, that the task runs the exact image digest, that the controller's role cannot read task secrets or give a task its own role, and AWS's own evaluation of forbidden actions for all three roles.

Not tested: attacks on the Fargate platform itself, traffic between two tasks (the security group allows no inbound connection), and credentials of a foreign AWS account (the endpoint policies exclude them).

## Design

- `deploy/aws-qualification/template.json` describes everything in one CloudFormation stack: a network without an internet or NAT gateway, private endpoints for image registry, secrets and logs, a DNS filter, three random secrets, and roles for exact resources only.
- The tasks have the shape that the controller accepts: 1 vCPU, 2 GiB, x86-64, read-only root file system, unprivileged user, no capabilities, no environment and no public address.
- After three hours no task can be started and no secret can be read, even if the tool was interrupted.
- The isolated network has no path to the controller. A real worker needs one, directly to the controller's own TLS listener, because the worker's proof is bound to the TLS connection and a proxy in between breaks it. [ADR 0057](../decisions/0057-worker-listener.md) decides that path; this network does not have it yet.

## Cost

`python3 deploy/aws-qualification/qualify.py estimate` prints an upper estimate, currently **1.62 USD** without tax. It uses the [public price list](https://pricing.us-east-1.amazonaws.com/offers/v1.0/aws/AmazonECS/current/eu-central-1/index.json) for Frankfurt of 2026-12-29 and counts the secrets as a full month. A normal run should cost less. The DNS filter is not in the estimate; [its price](https://aws.amazon.com/route53/pricing/) is below one cent for a run.

**AWS does not enforce this amount.** [AWS Budgets](https://docs.aws.amazon.com/cost-management/latest/userguide/budgets-managing-costs.html) reports hours later and stops nothing in time. The tool therefore limits itself: at most 8 launches, 2 tasks at once, and tasks that end by themselves after 10 minutes. The real risk is a stack that stays: its endpoints cost about 35 USD per month.

## Access

By Owner decision the test runs in the Owner's existing AWS account, as an IAM user with limited rights. **That account also holds other systems.** A separate account would keep them out of reach even if a policy had a mistake; here only the policies protect them. For workers that run permanently, decide this again.

| Policy | File | Effect |
| --- | --- | --- |
| `rolvya-test-boundary` | `deploy/aws-qualification/permissions-boundary.json` | The upper limit of the user **and of every role that the test creates**. Only the services of the test, only Frankfurt. No Lightsail, no servers, no gateways, no other users, no access keys. |
| `rolvya-test-operator` | `deploy/aws-qualification/operator-policy.json` | What the user may do within that limit: create and delete the test environment. The user cannot start tasks directly or read secrets; the tool starts tasks through the controller's role, as the product would. |

Whoever can create roles could give a role more rights than their own. Therefore a role can only be created with [the same limit](https://docs.aws.amazon.com/IAM/latest/UserGuide/access_policies_boundaries.html), and nobody bound by it can change or remove it.

Before it creates anything, the tool tries to list the Lightsail servers. It continues only if AWS refuses.

Remaining risks: the user can create networks and tasks of any size within Frankfurt, so the policies do not limit the cost. A missing right can stop the test or its deletion.

## Results

| Date | Commit | Result | Estimated cost |
| --- | --- | --- | --- |
| 2026-12-29 | `7fcdc20` | **Incomplete, says nothing about isolation.** The tasks could not load their image: S3 names lead to a shared name of AWS, which the DNS filter blocked. AWS's evaluation of forbidden actions passed for all three roles, the policies of the user worked, and everything was deleted. | At most 0.09 USD |
| 2026-12-30 | `2cd4a50` | **Passed.** Details below. | At most 0.10 USD |

The commits of the runs are on the branch of the pull request that records them; the squash merge gives them another id.

Second run, two tasks at the same time, each with all 14 findings as required:

- No root, no capabilities, no write to the image. No connection to the internet or the instance metadata address, and no answer for outside names.
- Each task read its own secret. AWS refused the other task's secret, the expired secret, a change of the own secret and the list of secrets with `AccessDeniedException`, and the public bucket with `AccessDenied`. The container service was unreachable.
- AWS's evaluation refused every forbidden action for both task roles and the controller's role. The controller's role could not read a task secret or give a task its own role.
- The tasks ran the exact image digest. A repeated launch request started nothing new.
- From request to start 15.5 and 22.9 seconds; about 29 and 37 seconds billed. Stopping a running task took 24.9 seconds.
- Three tasks were started. The whole run took about 9 minutes. Afterwards the tool and separate queries to each service found nothing left.

This shows the isolation of this environment. It does not show that a real worker proves its identity to the controller at AWS: [the worker program](../development/coding-worker.md) has not run there. A worker also needs a path to the controller, which this network does not have; the test must then be repeated with that path.

**Actual cost:** on 2026-12-30 AWS showed 0.0033 USD for 2026-12-29, without tax. That is not final, because the hours of the private endpoints were still missing. The final amounts will be added on [#58](https://github.com/ygtdmr/rolvya/issues/58).

After the first run, the filter [trusts where an allowed name leads](https://docs.aws.amazon.com/Route53/latest/APIReference/API_route53resolver_FirewallRule.html). All allowed names belong to AWS; every other name stays blocked.

## Before the test

In the AWS console, as the account's administrator:

1. **IAM, Policies, Create policy, JSON:** create `rolvya-test-boundary` from `permissions-boundary.json`. The name must be exact.
2. In the same way create `rolvya-test-operator` from `operator-policy.json`.
3. **IAM, Users, Create user:** name `rolvya-test`, with access to the console and an own password. Attach only `rolvya-test-operator`, and set `rolvya-test-boundary` as the **permissions boundary** on the same page.
4. Open the user's security credentials and assign an MFA device. Do not create an access key.
5. **Billing, Budgets:** create an alert. Other systems of the account count as well, so set it 1 USD above their usual monthly cost.

On the computer:

6. Install Docker and the AWS CLI, version 2.32 or later.
7. Sign out of the console and sign in as `rolvya-test`. Then run `aws login --profile rolvya-test --region eu-central-1` and choose that session. It [ends after at most 12 hours](https://docs.aws.amazon.com/cli/latest/userguide/cli-configure-sign-in.html).
8. The Owner approves the amount.

After the test, delete the user and both policies unless another run is planned.

## Run

```sh
AWS_PROFILE=rolvya-test python3 deploy/aws-qualification/qualify.py run --account 123456789012 --approved-usd 2 --report /private/path/report.json
```

The tool refuses another account, the root user, a sign-in that can see Lightsail servers, uncommitted changes, an existing stack, and an amount below the estimate or above 5 USD. It deletes everything at the end, also after an error or Ctrl+C, and then asks each service what is left. If it was killed or reports something left:

```sh
AWS_PROFILE=rolvya-test python3 deploy/aws-qualification/qualify.py delete --account 123456789012
```

If that fails too, sign in to the console as the account's administrator and delete the stack `rolvya-qualification` in the CloudFormation console in Frankfurt. AWS keeps the free service role for ECS in the account.

At the earliest one day later, `qualify.py cost --account … --start YYYY-MM-DD --end YYYY-MM-DD` reads the actual charge of the account without Lightsail. AWS charges 0.01 USD for that question.

The report contains no account number and no secret.
