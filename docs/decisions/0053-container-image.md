# ADR 0053 — Container image beside the package

Status: **Approved 2026-12-28; implemented; not yet published or used on a real host**
Date: 2026-12-28
Owner instruction: The Owner asked for Docker support "as a single image", with the package kept, and does not install their own host with Docker. The registry, tags and details below were chosen during implementation and are reviewed with the pull request.

## Context

CI produced one installable form: a sealed archive for a systemd host. Operators who run everything in containers had to write their own image, with their own mistakes in ownership, volumes and privileges.

## Decision

1. **One image, no second build.** The image contains the files of the sealed distribution, byte for byte. Nothing is compiled or downloaded while it is built. Its label names the manifest digest, and its check compares every file with the manifest.
2. **The package stays the reference.** The [systemd unit](../../deploy/controller/rolvya.service) remains the documented installation, and the better choice on a 512 MB host.
3. **Same restrictions.** Fixed user 1001 without privileges, read-only root filesystem, no capabilities, no new privileges, 384 MB, no core dumps. Configuration and keys are mounted read-only while the service runs.
4. **No secret or state in the image.** Configuration, keys, database and backups live on volumes, as [ADR 0045](0045-automatic-local-master-key-unlock.md) requires. Setup stays an explicit host procedure: the container never initializes or migrates by itself.
5. **Published from `main` only.** After the required checks of a `main` commit, CI pushes the image it checked to GitHub Packages as `sha-<commit>` and `main`. That job alone has `packages: write`, runs no repository code and never runs for pull requests. There is no `latest` tag, because there is no release yet.

## Consequences

- Merging to `main` now publishes something. An image is a build candidate, like the archive; it does not qualify a release or enable paid work.
- The Debian base brings its own security updates. Dependabot proposes a new pinned base each month; an operator gets them only with a newer image.
- The distribution's SBOM does not describe the Debian packages of the base image.
- Docker's daemon needs memory of its own.

## Alternatives

- **Compiling in the Dockerfile:** familiar, but a second binary without the reproducibility check and the acceptance evidence.
- **A distroless or empty base:** smaller. The binary needs glibc, and the setup guide needs a shell to fill the configuration volume.
- **Several images or an ARM image:** the product is one process, and CI produces x86-64 only.
- **Publishing on version tags:** can follow with the first release.

Setup: [container image](../operations/container-image.md).
