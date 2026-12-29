---
title: AWS Fargate isolation test
status: Tool and template tested offline; no AWS account has been used
updated: 2026-12-29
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
- The isolated network has no path to the controller. A real worker needs one, directly to the controller's own TLS listener, because the worker's proof is bound to the TLS connection and a proxy in between breaks it. That path is a later decision.

## Cost

`python3 deploy/aws-qualification/qualify.py estimate` prints an upper estimate, currently **1.62 USD** without tax. It uses the [public price list](https://pricing.us-east-1.amazonaws.com/offers/v1.0/aws/AmazonECS/current/eu-central-1/index.json) for Frankfurt of 2026-12-29 and counts the secrets as a full month. A normal run should cost less.

**AWS does not enforce this amount.** [AWS Budgets](https://docs.aws.amazon.com/cost-management/latest/userguide/budgets-managing-costs.html) reports hours later and stops nothing in time. The tool therefore limits itself: at most 8 launches, 2 tasks at once, and tasks that end by themselves after 10 minutes. The real risk is a stack that stays: its endpoints cost about 35 USD per month.

## Accounts and access

The test gets its own member account below the Owner's existing account, through AWS Organizations. Other systems stay in the main account and are out of reach.

| Level | File | Effect |
| --- | --- | --- |
| Limit of the test account (service control policy) | `deploy/aws-qualification/account-limit.json` | Binds everyone in the test account, also its root user and every role that the test creates. Only the services of the test, only Frankfurt, no servers, no gateways, no permanent users or keys. |
| Rights of the person who runs the test (permission set) | `deploy/aws-qualification/operator-policy.json` | Creates and deletes the test environment. Cannot start tasks directly or read secrets; the tool starts tasks through the controller's role, as the product would. |

Such a limit [does not affect the main account or service-linked roles](https://docs.aws.amazon.com/organizations/latest/userguide/orgs_manage_policies_scps.html). It limits what can be created, not how much it costs. A person who can create roles could give a role more rights than their own; the account limit is what stops that role.

Neither policy has been used at AWS yet. A missing right can stop the test or its deletion, so keep the administrator access of step 6 ready.

## Before the test

**Creating an organization [moves a free plan account to the paid plan and ends its free credits](https://docs.aws.amazon.com/singlesignon/latest/userguide/enable-identity-center.html).** Look at the plan and the remaining credits on the Billing console's home page first.

In the main account:

1. **Organizations:** create an organization with all features. Then *Add an AWS account*, *Create an AWS account*: name `rolvya-test`, with an email address that no AWS account uses.
2. **Organizations, Policies, Service control policies:** enable them and create the policy `rolvya-test-limit` from `account-limit.json`. Attach it **only to the account `rolvya-test`**. Leave `FullAWSAccess` attached as well; without it nothing is allowed.
3. **IAM Identity Center:** choose the region Frankfurt first, because it cannot be changed later without starting over. Enable it, and require MFA at every sign-in.
4. **Permission sets:** create the custom permission set `RolvyaTest` with `operator-policy.json` as its inline policy and a session of 4 hours. The default of 1 hour could end before the deletion.
5. **Users:** create the user `rolvya-test` and assign it to the account `rolvya-test` with `RolvyaTest` only. Never give this user a second permission set: its sign-in on the computer covers everything assigned to it.
6. **Emergency access:** create a second user for the Owner and assign it to the same account with the predefined set `AdministratorAccess`. Use it only in the browser, to delete a stack that the tool could not delete.
7. **Budgets:** create an alert of 1 USD for the account `rolvya-test`.

On the computer:

8. Install Docker and the AWS CLI. Run `aws configure sso` with the session name `rolvya`, the start URL from the Identity Center dashboard, the region `eu-central-1`, and the profile name `rolvya-test`. Sign in as the user `rolvya-test`. No access key is created.
9. The Owner approves the amount.

## Run

```sh
AWS_PROFILE=rolvya-test python3 deploy/aws-qualification/qualify.py run --account 123456789012 --approved-usd 2 --report /private/path/report.json
```

The tool refuses another account, the root user, uncommitted changes, an existing stack, and an amount below the estimate or above 5 USD. It deletes everything at the end, also after an error or Ctrl+C, and then asks each service what is left. If it was killed or reports something left:

```sh
AWS_PROFILE=rolvya-test python3 deploy/aws-qualification/qualify.py delete --account 123456789012
```

If that fails too, sign in as the Owner's emergency user and delete the stack `rolvya-qualification` in the CloudFormation console in Frankfurt. AWS keeps the free service role for ECS in the account.

At the earliest one day later, `qualify.py cost --account … --start YYYY-MM-DD --end YYYY-MM-DD` reads the actual charge. AWS charges 0.01 USD for that question.

The report contains no account number and no secret.
