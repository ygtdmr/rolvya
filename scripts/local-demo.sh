#!/usr/bin/env bash
# Local preview of the real controller in its offline-validation profile.
#
# Builds the production web panel, the offline controller binary and the release
# tool inside Docker (non-root), installs a fresh controller from empty disk, runs
# a simulated project to completion and keeps the panel at https://localhost:9443
# (override with ROLVYA_DEMO_PORT). Model, AWS, GitHub and charges are simulated:
# nothing can spend money or reach another host. This is a preview, not release
# evidence and not a deployment. Only the image and dependency downloads use the
# network, before anything is installed.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
port="${ROLVYA_DEMO_PORT:-9443}"
toolchain="$(sed -n 's/^channel *= *"\(.*\)"/\1/p' rust-toolchain.toml)"
node_image="node:24-bookworm"
rust_image="rust:${toolchain}-bookworm"

for volume in rolvya-demo-work rolvya-demo-cargo; do
  docker volume create "$volume" >/dev/null
done
# New volumes belong to root; hand them to the unprivileged build user.
docker run --rm -v rolvya-demo-work:/work -v rolvya-demo-cargo:/cargo "$rust_image" \
  chown 1000:1000 /work /cargo

common=(--rm --user 1000:1000 -v "$PWD":/host:ro -v rolvya-demo-work:/work
  -e HOME=/work/home -e TMPDIR=/work/tmp)

echo "demo: copying the source and building the web panel"
docker run "${common[@]}" "$node_image" bash -euo pipefail -c '
  mkdir -p /work/home /work/tmp /work/src
  cd /work/src
  find . -mindepth 1 -maxdepth 1 -exec rm -rf {} +
  tar -C /host --exclude=./target --exclude=./apps/web/node_modules \
    --exclude=./graphify-out --exclude=./.git -cf - . | tar -xf -
  cd apps/web
  npm ci --ignore-scripts --no-audit --no-fund --loglevel=error
  npm run build >/dev/null
'

tty=()
[[ -t 0 && -t 1 ]] && tty=(-it)
echo "demo: building the offline controller and the release tool (first run takes a while)"
exec docker run "${common[@]}" ${tty[@]+"${tty[@]}"} --init \
  -p "127.0.0.1:${port}:${port}" \
  -v rolvya-demo-cargo:/cargo -e CARGO_HOME=/cargo -e RUSTUP_TOOLCHAIN="$toolchain" \
  -e CARGO_TARGET_DIR=/work/target -e PORT="$port" \
  "$rust_image" bash -euo pipefail -c '
    cd /work/src
    cargo build -q --release --locked -p rolvya-controller \
      --features offline-validation --bin rolvya-controller-offline
    cargo build -q --release --locked -p rolvya-release --features journey
    # The offline profile listens on loopback only. Relay the published container
    # port to it so the host browser can connect; the origin stays localhost.
    python3 -I -c "
import os, socket, threading
port = int(os.environ[\"PORT\"])
def pipe(a, b):
    try:
        while (d := a.recv(65536)):
            b.sendall(d)
    except OSError:
        pass
    finally:
        a.close(); b.close()
s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind((socket.gethostbyname(socket.gethostname()), port)); s.listen()
while True:
    c, _ = s.accept()
    try:
        u = socket.create_connection((\"127.0.0.1\", port))
    except OSError:
        c.close(); continue
    threading.Thread(target=pipe, args=(c, u), daemon=True).start()
    threading.Thread(target=pipe, args=(u, c), daemon=True).start()
" &
    exec /work/target/release/rolvya-release offline-demo \
      /work/target/release/rolvya-controller-offline apps/web/dist "$PORT"
  '
