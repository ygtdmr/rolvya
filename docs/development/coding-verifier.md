---
title: Coding verifier program and image
status: Implemented; started at AWS only with a worthless secret, and production launch is closed
updated: 2027-01-01
---
# Coding verifier program and image

The program that checks a worker's result in a separate task: `apps/worker` builds `rolvya-coding-verifier`, and `deploy/verifier/Dockerfile` builds its image. The controller's side is described in [independent Fargate verification](fargate-independent-verifier.md), the worker's program in [coding worker](coding-worker.md). **It enables nothing:** a production controller launches no verifier, delivers no key and accepts no report.

## From start to end

1. The only accepted command is `/opt/rolvya/verifier --policy <sha256> --executables <sha256>`, the one in the launch record. The two digests name the verification rules and the exact programs that may run.
2. It closes its own memory and environment to other processes and tries once whether it can [confine a command](#code-under-verification). If not, it stops before it has read any secret.
3. It finds its controller and its secret as [the worker does](coding-worker.md#how-a-task-finds-its-controller-and-secret), and waits up to 90 seconds for the secret and then 2 more seconds, for the same reason.
4. The secret holds the key that signs its report and the digest of the controller's certificate. The value must name this secret, the version that AWS returned and this very task (format 3).
5. It fetches the sealed work, the pinned source and the worker's changes, builds the resulting files itself and compares every digest.
6. It runs the pinned commands in a new directory below `/workspace`, checks that the files are unchanged, and submits one signed report. The report says whether the commands passed. Only the controller accepts a result.

The program ends by itself when its grant expires.

| Exit code | Log state | Meaning |
| --- | --- | --- |
| 0 | `submitted` | The controller recorded a passing report |
| 2 | none | Wrong command |
| 3–5, 40–94 | `stopped` | No recorded report, with the same [codes as the worker](coding-worker.md#from-start-to-end): for example no delivered secret, or 81 after failed commands. The controller refuses a failing report and does not store it |

The log has one line with fixed words. It contains no identifier, address or secret.

## Code under verification

The commands run project code that a model has changed, in the verifier's own task and as the same user. The task's role can read the secret with the signing key. The address of the role's credentials stands in the environment of the container's init process, which every process of the same user can read. **Without a barrier, a changed project could fetch the key and sign its own passing report.** This was reproduced in the image with a made-up credential.

Therefore the program starts every command through itself. Before the command runs, a system call filter takes these away, for the command and everything it starts:

- every socket except local Unix sockets, so there is no network, not even to the same container
- every way into other processes, such as `ptrace`, and interfaces that could go around the filter, such as `io_uring`

A refused call returns "not permitted". A command that cannot be started counts as failed.

What this does not do:

- It is no sandbox for files, processor, memory or the number of processes. The task's own limits and its read-only root apply.
- A project can still print the line that marks a test as completed. The rules and programs are pinned, the project's own code is what they test.
- **Tests that need a network, even a local web server, fail.** Allowing them needs another barrier, for example a separate container without a role, and a decision of its own.

## Image

- The base images are those of the worker image, pinned by digest. It runs as user 10001 with a read-only root; `/workspace` is the only writable place.
- The only tool meant for commands is `/usr/bin/dash`. Real projects need images with their own tools, such as Node.js or Rust, pinned by the digest of each program. Commands get no environment variables and no directory for temporary files, and files left in the project directory make the verification fail. All of this is open.

```sh
git archive HEAD | docker build -f deploy/verifier/Dockerfile -t rolvya-coding-verifier -
```

## Tested and not tested

Tested offline: reading the secret with a wrong secret, version, task and time; the command line; a process outside a task; commands without network, also in their children; and the image with the made-up credential. The complete offline journey runs its verifier through the same function and confines its commands in the same way.

Not tested:

- At AWS, everything after reading the secret. On 2026-12-30 the program [started there](../operations/aws-qualification.md#results), and Fargate allowed the filter; no command ran.
- The complete program in one piece. It asks only AWS's real addresses for its secret, and there is no switch for a test.
