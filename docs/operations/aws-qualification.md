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

## Before the test

1. Use an AWS account that contains nothing else. An error then cannot reach other systems, and the bill shows the test alone.
2. Create a budget alert of 1 USD in that account.
3. Install Docker and the AWS CLI. Sign in with a temporary administrator session, not as the root user and not with a stored access key.
4. The Owner approves the amount.

## Run

```sh
python3 deploy/aws-qualification/qualify.py run --account 123456789012 --approved-usd 2 --report /private/path/report.json
```

The tool refuses another account, the root user, uncommitted changes, an existing stack, and an amount below the estimate or above 5 USD. It deletes everything at the end, also after an error or Ctrl+C, and then asks each service what is left. If it was killed or reports something left:

```sh
python3 deploy/aws-qualification/qualify.py delete --account 123456789012
```

If that fails too, delete the stack `rolvya-qualification` in the CloudFormation console in Frankfurt. AWS keeps the free service role for ECS in the account.

At the earliest one day later, `qualify.py cost --account … --start YYYY-MM-DD --end YYYY-MM-DD` reads the actual charge. AWS charges 0.01 USD for that question.

The report contains no account number and no secret.
