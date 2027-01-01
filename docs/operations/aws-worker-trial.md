---
title: Trial with a real worker at AWS
status: Option A chosen on 2027-01-01; written and tested against a simulated AWS only, no run approved
updated: 2027-01-01
---
# Trial with a real worker at AWS

Plan for the next step after the [worker network test](aws-qualification.md#results), for [PROD-05](https://github.com/ygtdmr/rolvya/issues/58). That test showed that a task can reach the controller and nothing else, that the permissions fit, and that both programs start. **No worker has proved its identity to a controller at AWS or received work there.** That needs gates to open that are closed in every build. **On 2027-01-01 the Owner chose option A: a separate trial program.** It is written and tested against a simulated AWS. The paid run, the worker port and the program on the host each need a further approval.

## What the trial should show

One small, made-up coding task goes from launch to acceptance:

1. The controller creates role, secret and task definition of the attempt and starts the worker.
2. It delivers the one-use secret. The worker proves possession over its own TLS connection and receives its credential.
3. The worker fetches the work, edits files and submits a result. **The model's answers are scripted in the trial program; no model provider is called.**
4. A separate verifier task starts, runs the pinned commands without network and submits a signed report. The controller accepts or rejects the result.
5. The controller stops what still runs and removes the resources of both attempts.

It also measures start times and the controller's memory. It does not show a real model ([#59](https://github.com/ygtdmr/rolvya/issues/59)), a publication to GitHub, an enforced spending limit, or that the installed controller may start workers.

## The closed gates

| Gate | Today, outside tests and the offline build | Needed for the trial |
| --- | --- | --- |
| Launch, stop, create and remove | Always refused; the ECS client has no transport | The real AWS transport, for this one project, account and cluster |
| Delivery of the secret | Always refused. **No code proves at AWS that only the task can read the secret** | A check that reads back policy, role and limit before the value is written |
| Worker listener | Refuses every worker | Admits exactly the started attempts |
| Verifier's grant | Always refused | Accepts the started verifier |
| Model proxy | Always unavailable, and [no Fargate worker gets the permission for it](../development/scoped-provider-proxy.md) | The permission, and scripted answers without a connection to a provider |
| Qualification evidence | No trusted issuer exists | None; the trial's own limits take its place |

## Options

### A. A separate trial program (chosen)

A second controller program, started by hand. It is test code: the compiler leaves it out of every normal build, so the installed program **contains none of the opened gates**, and there is no Cargo feature or setting that could add them.

- **Own data.** New database, new keys, a made-up Owner and project. It never opens the installed controller's database, keys or configuration.
- **Narrow.** Account, region, cluster, image digests and expiry are fixed at the start. At most four launches, two tasks at once, one hour. Anything else is refused.
- **Short credentials.** It receives a session of the test's controller role, which AWS ends after at most one hour, over standard input. It never receives the operator's own sign-in.
- **Separate on the host.** It runs beside the installed controller as another system user without access to that controller's directories, because only this host has the path that the first test checked. The port is opened as before and closed afterwards.
- **Deleted afterwards:** program, database, keys and certificate.

Remaining risk: for about an hour, a program that can start tasks at AWS runs on the host of the installed controller. A mistake in its separation could reach that controller. The trial shows the shared code, not the installed program itself.

### B. A one-time permission in the installed controller

The Owner would sign a permission for one project and a few launches, and the installed controller would open its gates for it. This tests the real program. But it adds a switch to production that can start paid work, which the project has excluded so far, and it does so with the real database before the chain has worked once. Such a switch is needed for the release; it should follow the evidence, not produce it.

### C. No trial until the model connection exists

No extra program. But the first run would then test delivery, proof, model, verification and removal together, with a real model bill, and a failure would be harder to explain.

## The program

- `worker_auth/aws_fargate/execution/trial.rs` holds the approval and one guard, which every AWS request passes. It allows only the operations that the product uses, for this account, region, cluster, network, permission limit and the two exact images with their own start roles. It counts a launch before sending it, so a lost answer never gives a launch back.
- After an unclear launch, a task that the trial did not start, a failed check or the end of the time, it only reads, stops and removes. It may start nothing during the last 15 minutes of the session, so that time remains for the cleanup.
- **Before a secret gets its value, the program reads role, permission limit, policies and secret at AWS again** and compares them with the approval. This does not prove that nobody else can read the secret: administrators of the account can.
- `github_app/tests/coding/trial.rs` is the scenario: two tasks from admission to decision. The scripted model solves the first and gives a wrong answer to the second. The same scenario runs against the simulated AWS, where the containers run the real worker and verifier code, and by hand as `live_trial_at_aws`. That test is ignored and reads its place and session from standard input only.
- The controller stores no failing report. The trial counts a result as refused only if the verifier had fetched its whole work, left no signed success and the controller refused the result.
- Cleanup always runs, also after a crash of the scenario, and names what it could not remove.
- `qualify.py trial` in `deploy/aws-qualification` does everything around it: it builds and pushes both images, completes the environment without the probe, starts the program with a session of 55 minutes, and deletes everything. The program prints the name of each attempt before it creates something. So the tool also removes what a broken-off program left.

What the simulation cannot show: real start times, the connection from a task to this program, the delay until a new role works, the filter on verification commands, and AWS's own evaluation of the policies. The [network test](aws-qualification.md#results) showed these parts separately.

### What writing it already showed

1. **A fast task could lose its attempt.** The controller stores a delivery only after the secret has its value. A task that read the secret in between was refused for good. Both programs now wait 2 seconds before their first request; the rules of the controller are unchanged.
2. **The decision needs a running verifier.** Every request of the verifier, and the acceptance, need an inspection of at most 15 seconds ago that saw its task running. If the controller notices first that the verifier has stopped, it can no longer accept a good report. The trial therefore asks for the report every 200 milliseconds and renews the inspection every 5 seconds. The later permanent controller loop must do the same, or this rule needs a decision.
3. **No Fargate worker may use the model proxy today.** That is intended and belongs to #59. The trial grants it to its own workers only.

**A limit of the product to watch:** an attempt's lease lasts 90 seconds and only the coding worker extends it. After the worker has submitted its result, the verifier must be launched, started and finished before the lease ends. With the measured start of 12 to 23 seconds that should fit; the trial measures it.

## Cost

The same prices and method as the first test:

| | USD, without tax |
| --- | --- |
| Upper estimate; approval is asked for at most 2.50 | 1.93 |
| One hour with four tasks | about 0.20 |
| First worker network test, for comparison | at most 0.14 |

The estimate is lower than for the first test because the probe and its secrets are left out. AWS enforces none of these amounts. The tool and the program limit launches and time, the tasks end by themselves, and the tool deletes everything at the end. Implementing and testing against the simulated AWS costs nothing.

## Order

1. The Owner chooses an option. **Done: A.**
2. Implement it and test it against the simulated AWS, including refusals: another account, project, image or cluster, a fifth launch, an expired time. One pull request; no run.
   **Written; not merged.**
3. Separate approval: free network, port, paid run of at most 2.50 USD, and the temporary program on the host.
   The program is the test binary of `rolvya-persistence-sqlite`, built for x86-64 Linux. `qualify.py prepare` runs first and prints the range for the port. Then:

   ```sh
   AWS_PROFILE=rolvya-test python3 deploy/aws-qualification/qualify.py trial --account 123456789012 --approved-usd 2.50 --controller '[2001:db8::1]:8444' --report /private/path/report.json -- ssh controller-host sudo -u trial-user /private/path/trial live_trial_at_aws --ignored --nocapture
   ```

4. Run, close the port, delete everything, compare with AWS, record the result here.

The trial **stops** and deletes its resources at the first launch with an unknown outcome, an unexpected task, a failed check of the secret, or when its time ends. It **passes** only if the result is accepted after the signed report, a changed result is rejected, and nothing is left at AWS.

After a pass, production stays closed. #59 and the decision about a [separate AWS account](aws-qualification.md#access) come before any permanent worker.
