---
title: Coding worker program and image
status: Implemented; started at AWS only with a worthless secret, and production launch is closed
updated: 2027-01-01
---
# Coding worker program and image

The program that runs inside a launched worker task: `apps/worker` builds `rolvya-coding-worker`, and `deploy/worker/Dockerfile` builds its image. It uses the worker protocol ([HTTPS transport](worker-https-transport.md), [possession proof](aws-fargate-bootstrap-possession.md), [model proxy](scoped-provider-proxy.md)). **It enables nothing:** every gate that keeps the controller from starting workers or answering their model requests stays closed.

## From start to end

1. The only accepted command is `rolvya-coding-worker --provider-proxy`, the one that the launch record allows. No option or variable selects a controller, secret or task.
2. The task asks AWS's metadata address inside the container who it is, and takes the credentials of its role from there. Any other AWS credential setting in the environment stops it.
3. It waits up to 90 seconds for its one-use secret, asking every 2 seconds. The controller can deliver only after it knows the task. With the secret in hand it waits another 2 seconds, because the controller records the delivery only after the secret has its value. An earlier request is refused, and a worker never repeats its first request.
4. It proves possession of the secret over its own TLS connection and receives its credential. The secret names the digest of the controller's certificate, and the task accepts no other ([ADR 0057](../decisions/0057-worker-listener.md)).
5. It fetches the sealed work and the pinned source, takes the lease, and makes the changes through the controller's model proxy with three file tools. It holds no model key and runs no command or project code.
6. It submits the changes, or reports a failure. A submitted result is untrusted until the [independent verifier](coding-verifier.md) has checked it and the controller accepts it.

The program ends by itself at the run time in its launch record, because AWS does not limit how long a task runs. That is no spending limit: the controller still has to stop tasks.

| Exit code | Log state | Meaning |
| --- | --- | --- |
| 0 | `submitted` | The controller received a result |
| 2 | none | Wrong command |
| 3, 4, 5 | `stopped` | No usable clock; the run time is over; commands cannot be confined (verifier only) |
| 20–38 | `failed` | No result, and the controller was told: 20 plus the place in `AgentError`, for example 21 `Scope` |
| 40–69 | `stopped` | Before the first connection: 40 plus the place in `AwsIdentityError`, for example 66 `Integrity` |
| 70–76 | `stopped` | Connection or answer of the controller: 70 plus the place in `ClientError` without `Rejected`, for example 71 `TlsOrNetwork` |
| 80–94 | `stopped` | The controller refused a request: 80 plus the place in `ErrorCode`, for example 81 `UnauthorizedScope` |

AWS shows the code of a stopped task without a container log, so the code names the reason. Places count from 0. The codes may change with the lists; read them with the source of the same commit.

The log has one line with fixed words. It contains no identifier, address or secret.

## How a task finds its controller and secret

The launch record allows no environment variables and one fixed command, so the task definition carries two container labels:

| Label | Value |
| --- | --- |
| `rolvya.controller` | Address of the worker listener, `https://host:port/` |
| `rolvya.bootstrap-secret` | Full ARN of this attempt's secret, in the task's own account and region |

Labels are addresses, not proof. Whoever may register task definitions can already choose the image and the role, so labels give that person nothing new. With [resources per attempt](../decisions/0058-resources-per-attempt.md) the controller writes both labels itself and compares them with its record immediately before launch.

**Approved by the Owner on 2026-12-30:** the first read asks for the secret's current value instead of an exact version, which differs from the [earlier rule](aws-fargate-bootstrap-possession.md). The exact version cannot be known: it follows from the launch request, and that request already contains the task definition. In exchange, the task accepts a value only if it names this secret, the version that AWS returned and this very task, is not expired and is a first proof. The controller still checks everything against its own records. Renewals name their exact version.

## Image

- The base images are those of the controller image and the isolation test, pinned by digest. The program is the only addition.
- It runs as user 10001 with a read-only root. `/workspace` is the only writable place; the image sets its owner because Fargate gives a new volume the owner of the image's directory.
- The program shares a crate with the controller. The linker removes what the worker does not use: the release program contains no SQLite and no SQL.

Build it from one commit:

```sh
git archive HEAD | docker build -f deploy/worker/Dockerfile -t rolvya-coding-worker -
```

## Tested and not tested

Tested offline, with the real worker HTTPS server, SQLite and TLS: the first read, proof and credential; the whole coding run with a simulated model behind the proxy; and a closed proxy, which leads to a reported failure and no result. The offline validation build takes its leases through the same function. The [trial scenario](../operations/aws-worker-trial.md) runs the worker from the library as it is released, without the additions of a test build. In the image: the wrong command, a process outside a task, and a simulated metadata address up to the first request to AWS.

Not tested:

- At AWS, everything after reading the secret. On 2026-12-30 the program [started there](../operations/aws-qualification.md#results), found its two labels at the metadata address, read its secret and stopped at the worthless content.
- The complete program in one piece. It asks only AWS's real addresses for its secret, and there is no switch for a test.
- A real model. The proxy allows a call 8 seconds and a run 8 calls, which may be too little for real work; this belongs to [#59](https://github.com/ygtdmr/rolvya/issues/59).

Still missing for real workers: a [trial with real work](../operations/aws-worker-trial.md), a permanent worker network, and the open gates of [#58](https://github.com/ygtdmr/rolvya/issues/58) and #59.
