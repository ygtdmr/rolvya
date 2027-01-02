---
title: Trial with a real worker at AWS
status: Passed at AWS on 2027-01-01 in the fourth run, with scripted model answers; production launch stays closed
updated: 2027-01-02
---
# Trial with a real worker at AWS

Plan for the next step after the [worker network test](aws-qualification.md#results), for [PROD-05](https://github.com/ygtdmr/rolvya/issues/58). That test showed that a task can reach the controller and nothing else, that the permissions fit, and that both programs start. At that time no worker had proved its identity to a controller at AWS or received work there. That needs gates to open that are closed in every build. **On 2027-01-01 the Owner chose option A: a separate trial program.** It is written and tested against a simulated AWS. Three paid runs failed, and **the [fourth passed](#results)**. Another paid run, the worker port and the program on the host each need a new approval.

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
   **Done:** merged in PR #135 at `12f4a25`.
3. Separate approval: free network, port, paid run of at most 2.50 USD, and the temporary program on the host.
   The program is the test binary of `rolvya-persistence-sqlite`, built for x86-64 Linux. `qualify.py prepare` runs first and prints the range for the port. Then:

   ```sh
   AWS_PROFILE=rolvya-test python3 deploy/aws-qualification/qualify.py trial --account 123456789012 --approved-usd 2.50 --controller '[2001:db8::1]:8444' --report /private/path/report.json -- ssh controller-host sudo -u trial-user /private/path/trial live_trial_at_aws --ignored --nocapture
   ```

4. Run, close the port, delete everything, compare with AWS, record the result here. **Done: three runs failed, the fourth passed, see below.**

The trial **stops** and deletes its resources at the first launch with an unknown outcome, an unexpected task, a failed check of the secret, or when its time ends. It **passes** only if the result is accepted after the signed report, a changed result is rejected, and nothing is left at AWS.

## Results

| Date | Commit | Result | Estimated cost |
| --- | --- | --- | --- |
| 2027-01-01 | `12f4a25` | **Failed before any task started.** The controller refused its own task definition with `IsolationMismatch`. Role and secret of the first attempt had been created and accepted. Everything was deleted; the tool and a separate query found nothing left. | At most 0.06 USD |
| 2027-01-01 | `9cd5820` | **Failed before any task started.** The task definition was accepted. AWS refused the first launch, because the role created a few seconds before was not usable yet, and the trial stopped. Everything was deleted; the tool and a separate query found nothing left. | At most 0.07 USD |
| 2027-01-01 | `066cf5a` | **Failed without a result.** Both workers started after 12 and 15 seconds and read their one-use secrets. At least the first stopped without a result, and no verifier was launched. Everything was deleted; the tool and a separate query found nothing left. | At most 0.09 USD |
| 2027-01-01 | `40e08c7` | **Passed.** Details below. | At most 0.12 USD |

**The fourth run** started four tasks, after 16, 33, 12 and 12 seconds, and took 17 minutes in all. Two workers proved their identity, took their work and delivered a result. One result was accepted after the signed report of its verifier, the changed one was rejected. The exit codes were the expected ones. Everything was deleted; the tool and separate queries, repeated later, found nothing left. The program on the host used at most 57,664 kB of memory. The model answers were scripted, so the run says nothing about a real model.

**Actual cost:** the bill for December shows about 0.03 USD outside Lightsail, which includes one cost query. The bill for January is not final yet; the four runs are estimated at 0.34 USD at most, without tax.

The isolation on the host worked: a temporary user without access to the directories of the installed controller ran the program, and the simulated scenario passed there too. The program used at most 52 MiB of memory.

**Cause of the first failure: two checks expected answers that AWS never gives.** Both would have stopped every real coding worker and verifier, not only the trial:

1. AWS describes a temporary disk without a path as `"host": {}`. The check required that `host` is absent. Confirmed on 2027-01-01 with two task definitions that were registered, read and deleted at no cost.
2. AWS lists each container by name in the overrides of a task even if nothing is overridden, as its [example](https://docs.aws.amazon.com/AmazonECS/latest/APIReference/API_DescribeTasks.html) shows. The check required an empty list. The run did not get that far; comparing the other checks with AWS's documentation found it.

The checks now accept exactly these two forms. A path on the host, another container name or any overridden value is still refused. The simulated AWS gives the same answers as the real one, and with the old checks the scenario then fails with the same error as the run.

**Cause of the second failure: the controller launched faster than AWS makes a role usable.** The account's event history shows the answer: `ClientException`, "ECS was unable to assume the role". The first network test did not show this, because its tool is slower. The controller now [repeats the identical launch](../development/aws-fargate-launch-recovery.md) after exactly this refusal, for about half a minute at most. Every other unclear answer still ends the trial. The simulated AWS now refuses the first launch of every new role. The run did not show whether AWS accepts the repetition with the same client token.

**Found before a third run,** by making the simulation more like AWS:

- **The worker could not connect to an IPv6 address.** It took the brackets of `https://[2001:db8::1]:8444/` for a part of the address and stopped with `Endpoint`. The simulation used a name until now; it now uses an IPv6 address, its certificate and one allowed range. Corrected in the product.
- **A new task can be missing at AWS for a moment.** The controller keeps a task that it once could not find as unclear for good, and the attempt is lost. The trial now waits 3 seconds after a launch before it looks. The later permanent controller loop must do the same. One failed inspection later has the same effect; that stays a known limit.
- With simulated start times of 15 to 40 seconds and stop times of 25 to 35 seconds the whole scenario still fits into the lease. AWS needed 12 to 23 and 25 to 29 seconds.

If the trial ends while another launch waits for its role, the program reports that launch as unclear and leaves its resources; `qualify.py trial` then deletes them, as it did in this run.

**Cause of the third failure: the released worker did not know the trial's made-up model provider.** The scenario used accounts of a provider named `synthetic-openai`. Only test builds of this project accepted that name, and in the simulation the worker was a part of the test build. The released worker refuses such work with `Scope` before its first step. A simulated worker without this exception fails in the same way and with the same message as the run. AWS keeps no reason of its own, so this shows that the released worker could not succeed, not that nothing else went wrong before.

The run did show that AWS accepts the repeated launch or needs none, that the secret is delivered and read, and that the first read of a still empty secret is repeated.

Corrected:

- The exception for made-up provider names is removed from the product. Tests use the real names with made-up accounts and a local, scripted model.
- **The simulation runs the worker as it is released,** from the library without its test additions. The verifier still runs in the test build, because the filter for its commands would also hold the test. Its code has no such exception.
- **Both programs now name the reason of their end in the [exit code](../development/coding-worker.md#from-start-to-end).** AWS shows it without a container log. The trial reports the codes of all stopped tasks and its own last error.

The fourth run then proved the rest at AWS: the connection with larger messages, the proof, the work and the verification.

Production stays closed. #59 and the decision about a [separate AWS account](aws-qualification.md#access) come before any permanent worker.
