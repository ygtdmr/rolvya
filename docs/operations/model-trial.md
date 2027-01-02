---
title: Trial with a real model
status: Written and tested against a local provider; not run, no real model called yet
updated: 2027-01-02
---
# Trial with a real model

Third part of [PROD-06](https://github.com/ygtdmr/rolvya/issues/59): the first calls to a real model, without AWS. **Every run needs its own approval of the Owner.** Nothing here opens a gate of the installed controller.

## What it shows

Two small coding tasks go from an accepted lease to the decision, with `claude-haiku-5-5`:

1. A free request checks key and model.
2. An Owner gives a [permit](../decisions/0059-model-call-permit.md) with the password for each task.
3. The worker's own loop asks the model through the controller. The model reads, writes and deletes files with the three source tools.
4. A separate process compiles the result with fixed tests and signs a report. Only then is the result accepted.

The report compares what the permit lost with the price of the tokens that the provider states. It contains names, token counts and error messages of the provider, and no text of the model.

Real are provider, key, prices, permit, reservation, TLS between worker and controller, and the verifier process. Made up are Owner, project, Git remote, and the place of the worker, which runs in the same program. So the trial does not show AWS, a publication, or the provider's bill.

## The program

`github_app/tests/coding/model_trial.rs` is test code, so no normal build contains it. In every other test, a call without a local provider is refused; only the two tests below reach the real one. Both are ignored unless they are named, and read the key from standard input only.

| Test | Contacts the provider | Cost |
| --- | --- | --- |
| `live_model_check` | One request for the model's name | None |
| `live_model_trial` | The same, then at most 16 model calls | At most 0.16 USD |

Each task can make eight calls and has its own permit of 0.08 USD. A call takes at least one cent from it, and when it is used up, no call leaves. The second task starts only if the result of the first was accepted. The expected price of the tokens is below 0.03 USD.

## Before a run

1. In the [Claude Console](https://platform.claude.com), which is separate from claude.ai, create a workspace for this purpose under **Settings > Workspaces**.
2. Set a low monthly limit for it under **Spending > Spend limits**. An API key has no limit of its own.
3. Have credits. The smallest purchase is 5 USD, is not refunded and expires after a year; turn off **auto-reload**. Max, Ultra and Team plans [include monthly API credits](https://platform.claude.com/docs/en/about-claude/api-credits-for-subscribers), which must be linked first.
4. Under **API keys** create a key with this workspace as its **scope**. A key for the whole organization does not work here, because it needs an additional header.
5. Save the key as one line in a file with mode 0600 in a folder with mode 0700 outside the repository. Never put it into a command, a variable or a chat.

These steps were read in the provider's documentation on 2027-01-02; the Console itself was not looked at.

## A run

With the test binary of `rolvya-persistence-sqlite` in a Linux container that has the Rust toolchain:

```sh
docker exec -i CONTAINER /path/to/test-binary live_model_check --ignored --nocapture < /private/path/api-key
docker exec -i CONTAINER /path/to/test-binary live_model_trial --ignored --nocapture < /private/path/api-key
```

Afterwards compare the usage page of the workspace with the report, delete the key in the Console and delete the file. Cost reports can arrive up to a day later.

## Found while writing it

- A model that read a file that does not exist, or one outside its paths, ended the whole attempt although its earlier calls were already billed. It now gets an error as the answer and can go on. Reading returns nothing, and writing or deleting outside the allowed paths still ends the attempt.
- Known and unchanged: an [empty final answer](https://platform.claude.com/docs/en/build-with-claude/handling-stop-reasons), which the provider describes as rare, and an answer cut off at 8,192 tokens end the attempt. The trial shows whether this happens.

## Results

None yet.
