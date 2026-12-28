# Container image

An alternative to the package for hosts that already run Docker ([ADR 0053](../decisions/0053-container-image.md)). It holds the same files, so everything in [controller installation](controller-installation.md) applies, including the open gates: it is a build candidate, not a qualified release. On a 512 MB host prefer the package with systemd, because Docker needs memory of its own.

## Get the image

CI publishes `ghcr.io/ygtdmr/rolvya` for x86-64 from `main`: `sha-<commit>` for one commit and `main` for the newest. Choose a commit, then use the digest, since a tag can move:

```sh
docker pull ghcr.io/ygtdmr/rolvya:sha-COMMIT
docker image inspect --format '{{index .RepoDigests 0}}' ghcr.io/ygtdmr/rolvya:sha-COMMIT
```

A new package on GitHub starts private; until the Owner makes it public, pulling needs a login. To build the image yourself, unpack the CI archive `rolvya-candidate.tar.gz` into a new directory and pass the digest from `MANIFEST.sha256`:

```sh
scripts/build-image.sh /absolute/distribution MANIFEST_SHA256 rolvya:local
scripts/check-image.sh rolvya:local MANIFEST_SHA256
```

The first script refuses a distribution with a changed, missing or additional file. The second one installs the image on disposable volumes and removes them again.

## Layout

| Path | Volume | While serving |
| --- | --- | --- |
| `/etc/rolvya` | configuration, TLS files, enrollment key | read-only |
| `/var/lib/rolvya` | database | writable |
| `/var/lib/rolvya-scratch` | scratch | writable |
| `/var/lib/rolvya-keys` | controller key | read-only |
| `/var/lib/rolvya-backup-keys` | backup key | read-only |
| `/srv/rolvya-backups` | backups | writable |
| `/opt/rolvya` | in the image: controller, panel, notices, SBOM | read-only |

The container runs as user and group 1001. Keep `"service_uid": 1001` and the paths of [the example configuration](../../deploy/controller/deployment.example.json). A new named volume gets the right owner and mode from the image; a bind-mounted directory must belong to 1001 with mode 0700. The volumes must be on ext4, XFS or Btrfs. Do not put the backups, or a copy of the keys, only on the same disk.

## Set up

Use [`deploy/container/compose.yaml`](../../deploy/container/compose.yaml) and set `ROLVYA_IMAGE` to the digest. The service mounts configuration and keys read-only, so the setup commands use their own writable mounts:

```sh
export ROLVYA_IMAGE=ghcr.io/ygtdmr/rolvya@sha256:DIGEST
rolvya() {
  docker run --rm -i --network none --read-only --cap-drop ALL --security-opt no-new-privileges \
    --tmpfs /tmp:mode=1777,size=16m --ulimit core=0 \
    -v rolvya_config:/etc/rolvya -v rolvya_data:/var/lib/rolvya -v rolvya_scratch:/var/lib/rolvya-scratch \
    -v rolvya_keys:/var/lib/rolvya-keys -v rolvya_backup-keys:/var/lib/rolvya-backup-keys \
    -v rolvya_backups:/srv/rolvya-backups "$ROLVYA_IMAGE" "$@"
}
```

1. Prepare `deployment.json`, the DER certificate files and `enrollment.pub` in a private directory on the host. `rolvya asset-digest /opt/rolvya/web` prints the value for `asset_sha256`. In a container `listen` must be `0.0.0.0:8443`.
2. Copy that directory into the configuration volume, then delete the originals:
   ```sh
   tar -C PRIVATE_DIRECTORY -cf - . | docker run --rm -i --network none --user 0 --entrypoint sh \
     -v rolvya_config:/etc/rolvya "$ROLVYA_IMAGE" \
     -c 'tar -C /etc/rolvya -xf - && chown -R rolvya:rolvya /etc/rolvya && chmod -R u=rwX,go= /etc/rolvya'
   ```
3. Create the backup key with `rolvya generate-secret /var/lib/rolvya-backup-keys/backup.key`.
4. Follow [deliberate setup](controller-installation.md#deliberate-setup) and [first human](controller-installation.md#first-human-and-initial-project-binding), with `rolvya COMMAND /etc/rolvya/deployment.json` for each host command. `serve` refuses to start before the first human is enrolled.
5. Start it with `docker compose -f deploy/container/compose.yaml up -d`. The volumes already exist, so Compose warns that it did not create them.

Compose publishes port 8443 on `127.0.0.1` only, for a [trusted reverse proxy](public-tls-and-storage.md#behind-a-reverse-proxy) on the same host. The controller sees such a proxy as the gateway of the Compose network, so the example fixes that address:

```json
"reverse_proxy": { "trusted_addresses": ["10.66.1.1"] }
```

Every program on that host that can reach the port looks the same, so run nothing untrusted there. A proxy in a container needs a fixed address on the same Docker network instead. To serve browsers directly, publish the port of the canonical origin on the public address; Docker's own rules can pass a host firewall. Docker Desktop may report other source addresses and is for trials only.

## Upgrade

Take a backup, stop the service, run `migrate` with the new image, then start it. The container never migrates by itself:

```sh
rolvya backup /etc/rolvya/deployment.json daily
docker compose -f deploy/container/compose.yaml down
export ROLVYA_IMAGE=ghcr.io/ygtdmr/rolvya@sha256:NEW_DIGEST
rolvya migrate /etc/rolvya/deployment.json
docker compose -f deploy/container/compose.yaml up -d
```

`asset_sha256` changes when the panel changed: compute it again with the new image before the start. Never use `docker compose down --volumes`: it deletes the database, the keys and the backups.

## What is checked

`scripts/check-image.sh` runs in CI for every pull request. It proves that the image holds exactly the sealed files and no writable ones, that an empty installation can be set up and enrolled, that the distributed controller serves the panel over TLS to the trusted proxy address with read-only configuration and keys, that a request without the visitor's address is refused, and that a stop is clean. It uses throwaway keys and no public certificate. It does not test Compose upgrades between versions, other architectures, Podman or Kubernetes.
