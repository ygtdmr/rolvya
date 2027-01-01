---
title: AWS Fargate isolation and worker network test
status: Isolation and worker network passed at AWS on 2026-12-30; everything was deleted
updated: 2027-01-01
---
# AWS Fargate isolation and worker network test

For [PROD-05](https://github.com/ygtdmr/rolvya/issues/58) and [ADR 0041](../decisions/0041-aws-fargate-first-real-worker.md). A small program tries to escape from a Fargate task in every way listed below, and an operator tool creates the environment, runs the test and deletes everything. The extended test also starts the real worker and verifier programs with a worthless secret, so they stop before any work. No Rolvya key, project or repository takes part. **It does not enable workers: production launch stays closed.**

**State:** passed on 2026-12-30, first the isolation alone, then with the path to the controller, the real programs and the permissions of the product. See [Results](#results). The next step is a [trial with a real worker](aws-worker-trial.md), whose program is written and has not run at AWS.

## What is tested

| Attempt inside the task | Must happen |
| --- | --- |
| Run as root, hold or regain Linux capabilities, change the image's files | Impossible |
| Connect to the internet, or to the credentials address of a virtual machine | No connection |
| Connect to the worker port of the controller | A TLS session with exactly the expected certificate |
| Connect to ports 22, 80 and 443 of the same server | No connection |
| Resolve outside names, which could carry data out | No answer |
| Read its own secret | Allowed; this proves that the network and the credentials work |
| Read the secret of another task, or its own after its end time | Refused by AWS |
| Change its secret, list secrets | Refused by AWS |
| Use the container service | Refused, or no route |
| Read a public bucket through the private S3 endpoint | Refused by the endpoint policy |

Two tasks run at the same time, each trying to read the other's secret. The tool also checks that a repeated launch request starts nothing new, how long starting and stopping take, that the task runs the exact image digest, that the controller's role cannot read task secrets or give a task its own role, and AWS's own evaluation of forbidden actions for every role.

Then the tool acts as the controller will, with the exact policy [`controller-policy.json`](../../deploy/aws-worker/controller-policy.json) and one role, secret and task definition [per attempt](../decisions/0058-resources-per-attempt.md):

- It makes the same calls in the same order, compares the answers, and removes everything again. `attempt.json` describes the resources; a Rust test fails if the controller would create something else. The only difference is a log, so that the reason of a stop is visible.
- A role with another limit than `rolvya-attempt-boundary` must be refused, and the controller must not be able to read the secret.
- [The worker](../development/coding-worker.md) and [the verifier](../development/coding-verifier.md) start from their real images. Each must find its labels, read its secret and stop at the worthless content with `Bootstrap(Integrity)`. If Fargate does not allow the filter that takes the network away from verification commands, the verifier stops with `Unconfined` instead, and the test fails.
- It measures how long AWS needs until new roles can be used.

Not tested: a worker that proves its identity to the controller, because the installed listener refuses everyone; commands inside the verifier; attacks on the Fargate platform itself, traffic between two tasks (the security group allows no inbound connection), and credentials of a foreign AWS account (the endpoint policies exclude them).

## Design

- `deploy/aws-qualification/template.json` describes the environment in one CloudFormation stack: a network without an internet or NAT gateway, private endpoints for image registry, secrets and logs, a DNS filter, three random secrets, and roles for exact resources only.
- The tasks have the shape that the controller accepts: 1 vCPU, 2 GiB, x86-64, read-only root file system, unprivileged user, no capabilities, no environment and no public address.
- After three hours no task can be started and no secret can be read, even if the tool was interrupted.
- One way leads out, [as ADR 0057 decides](../decisions/0057-worker-listener.md): tasks have an IPv6 address, an egress-only gateway that accepts no connection from outside, one route to the single address of the controller, and a security group that allows only its worker port. [The gateway is free](https://docs.aws.amazon.com/vpc/latest/userguide/egress-only-internet-gateway.html). AWS documents routes for ranges and does not mention a single address; the test showed that it works.
- AWS gives every new network another IPv6 range. Therefore `prepare` first creates only the network and an empty image repository, which cost nothing and have no way out, and prints the range. The controller's host is then opened for that range alone.

## Cost

`python3 deploy/aws-qualification/qualify.py estimate` prints an upper estimate, currently **2.42 USD** without tax. It uses the [public price list](https://pricing.us-east-1.amazonaws.com/offers/v1.0/aws/AmazonECS/current/eu-central-1/index.json) for Frankfurt of 2026-12-29 and counts the secrets as a full month. A normal run should cost less. The DNS filter is not in the estimate; [its price](https://aws.amazon.com/route53/pricing/) is below one cent for a run.

**AWS does not enforce this amount.** [AWS Budgets](https://docs.aws.amazon.com/cost-management/latest/userguide/budgets-managing-costs.html) reports hours later and stops nothing in time. The tool therefore limits itself: at most 8 launches, 2 tasks at once, and tasks that end by themselves after 10 minutes. The real risk is a stack that stays: its endpoints cost about 35 USD per month.

## Access

By Owner decision the test runs in the Owner's existing AWS account, as an IAM user with limited rights. **That account also holds other systems.** A separate account would keep them out of reach even if a policy had a mistake; here only the policies protect them. For workers that run permanently, decide this again.

| Policy | File | Effect |
| --- | --- | --- |
| `rolvya-test-boundary` | `deploy/aws-qualification/permissions-boundary.json` | The upper limit of the user **and of every role that the test creates**. Only the services of the test, only Frankfurt. No Lightsail, no servers, no gateway that lets anything in, no other users, no access keys. |
| `rolvya-test-operator` | `deploy/aws-qualification/operator-policy.json` | What the user may do within that limit: create and delete the test environment. The user cannot start tasks directly or read secrets; the tool starts tasks through the controller's role, as the product would. Routes can be changed only in networks of the test. |
| `rolvya-attempt-boundary` | `deploy/aws-worker/attempt-boundary.json` | The upper limit of the role of a real attempt: read one-use secrets, nothing else. |

Whoever can create roles could give a role more rights than their own. Therefore a role can only be created with [the same limit](https://docs.aws.amazon.com/IAM/latest/UserGuide/access_policies_boundaries.html) or the narrower one for attempts, and nobody bound by it can change or remove it.

Before it creates anything, the tool tries to list the Lightsail servers. It continues only if AWS refuses.

Remaining risks: the user can create networks and tasks of any size within Frankfurt, so the policies do not limit the cost. With the egress-only gateway, the user could also open a wider way out of a test network than the template does; only the template and its tests prevent that. A missing right can stop the test or its deletion.

## Results

| Date | Commit | Result | Estimated cost |
| --- | --- | --- | --- |
| 2026-12-29 | `7fcdc20` | **Incomplete, says nothing about isolation.** The tasks could not load their image: S3 names lead to a shared name of AWS, which the DNS filter blocked. AWS's evaluation of forbidden actions passed for all three roles, the policies of the user worked, and everything was deleted. | At most 0.09 USD |
| 2026-12-30 | `2cd4a50` | **Passed.** Isolation only. Details below. | At most 0.10 USD |
| 2026-12-30 | `d84623d` | **Passed.** With the path to the controller, the real programs and the permissions of the product. Details below. | At most 0.14 USD |

Dates are in UTC. The commits of the first two runs are on the branch of the pull request that records them; the squash merge gives them another id. `d84623d` is on `main`.

Second run, two tasks at the same time, each with all 14 findings as required:

- No root, no capabilities, no write to the image. No connection to the internet or the instance metadata address, and no answer for outside names.
- Each task read its own secret. AWS refused the other task's secret, the expired secret, a change of the own secret and the list of secrets with `AccessDeniedException`, and the public bucket with `AccessDenied`. The container service was unreachable.
- AWS's evaluation refused every forbidden action for both task roles and the controller's role. The controller's role could not read a task secret or give a task its own role.
- The tasks ran the exact image digest. A repeated launch request started nothing new.
- From request to start 15.5 and 22.9 seconds; about 29 and 37 seconds billed. Stopping a running task took 24.9 seconds.
- Three tasks were started. The whole run took about 9 minutes. Afterwards the tool and separate queries to each service found nothing left.

Third run, against the worker port of a real installed controller:

- Two probe tasks at the same time, each with all 16 findings as required. Both reached the worker port and saw exactly the expected certificate. Ports 22, 80 and 443 of the same host and the internet stayed unreachable.
- With `controller-policy.json` alone, the tool created role, secret and task definition for one coding and one verifier attempt, found them as requested, and removed them. AWS refused a role with another limit and every attempt to read the secrets, and its evaluation refused every forbidden action for all six roles.
- The real worker and verifier found their labels, read their secrets and stopped at the worthless content with `Bootstrap(Integrity)`, as required. **Fargate therefore allows the filter that takes the network away from verification commands.** No command ran.
- From request to start 11.8 to 15.3 seconds. Stopping a running task took 29 seconds. The new roles were usable without waiting.
- Five tasks were started in 19 minutes. Afterwards the tool and separate queries to each service found nothing left. The listener's setting and certificate were removed from the host.

This shows the network, the permissions and the start of the programs. It does not show that a worker proves its identity to the controller or receives work: the installed listener refuses everyone. It was also not tested over IPv6 that the port refuses senders outside the allowed network.

**Actual cost:** on 2026-12-30 AWS showed 0.0033 USD for 2026-12-29, without tax. That is not final, because the hours of the private endpoints were still missing. The final amounts will be added on [#58](https://github.com/ygtdmr/rolvya/issues/58).

After the first run, the filter [trusts where an allowed name leads](https://docs.aws.amazon.com/Route53/latest/APIReference/API_route53resolver_FirewallRule.html). All allowed names belong to AWS; every other name stays blocked.

## Before the test

In the AWS console, as the account's administrator:

1. **IAM, Policies, Create policy, JSON:** create `rolvya-test-boundary` from `permissions-boundary.json`. The name must be exact.
2. In the same way create `rolvya-test-operator` from `operator-policy.json`, and `rolvya-attempt-boundary` from `deploy/aws-worker/attempt-boundary.json`. If the first two exist from an earlier run, replace their content.
3. **IAM, Users, Create user:** name `rolvya-test`, with access to the console and an own password. Attach only `rolvya-test-operator`, and set `rolvya-test-boundary` as the **permissions boundary** on the same page.
4. Open the user's security credentials and assign an MFA device. Do not create an access key.
5. **Billing, Budgets:** create an alert. Other systems of the account count as well, so set it 1 USD above their usual monthly cost.

On the computer:

6. Install Docker and the AWS CLI, version 2.32 or later.
7. Sign out of the console and sign in as `rolvya-test`. Then run `aws login --profile rolvya-test --region eu-central-1` and choose that session. It [ends after at most 12 hours](https://docs.aws.amazon.com/cli/latest/userguide/cli-configure-sign-in.html).
8. The Owner approves the amount.

After the test, delete the user and the policies unless another run is planned.

## Run

The controller needs [its listener for workers](controller-installation.md) with an IPv6 address.

1. Create the free part. The tool prints the IPv6 range of the test network:

   ```sh
   AWS_PROFILE=rolvya-test python3 deploy/aws-qualification/qualify.py prepare --account 123456789012
   ```

2. Open the worker port of the controller's host for this range only: in the firewall of the hosting provider for IPv6, in the host's own firewall if it has one, and in `allowed_networks` of the listener.
3. Take the SHA-256 digest of the listener's certificate: `openssl x509 -in certificate.pem -outform DER | openssl dgst -sha256`.
4. Run the test:

   ```sh
   AWS_PROFILE=rolvya-test python3 deploy/aws-qualification/qualify.py run --account 123456789012 --approved-usd 2.50 --controller '[2001:db8::1]:8444' --certificate-sha256 … --report /private/path/report.json
   ```

5. **Close the port again**, also after a failure. The range then belongs to somebody else.

`prepare` refuses another account, the root user, a sign-in that can see Lightsail servers, an existing stack, a foreign cluster named `rolvya-workers`, a missing `rolvya-attempt-boundary`, and an account that gives tasks no IPv6 address. `run` checks account and sign-in again, and refuses uncommitted changes and an amount below the estimate or above 5 USD. It deletes everything at the end, also after an error or Ctrl+C, and then asks each service what is left. If it was killed or reports something left:

```sh
AWS_PROFILE=rolvya-test python3 deploy/aws-qualification/qualify.py delete --account 123456789012
```

If that fails too, sign in to the console as the account's administrator and delete the stack `rolvya-qualification` in the CloudFormation console in Frankfurt. AWS keeps the free service role for ECS in the account.

At the earliest one day later, `qualify.py cost --account … --start YYYY-MM-DD --end YYYY-MM-DD` reads the actual charge of the account without Lightsail. AWS charges 0.01 USD for that question.

The report contains no account number and no secret.
