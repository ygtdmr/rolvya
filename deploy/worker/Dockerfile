# The coding worker alone. The build context is `git archive` of one commit.
FROM rust:1.99.1-bookworm@sha256:e6f2cff35d0f309acf8433b4f05878ed77092602c5065cc81801177da0bb3a9c AS build
COPY . /source
WORKDIR /source
RUN cargo build --release --locked -p rolvya-worker --bin rolvya-coding-worker && install -d -m 0700 /empty

# The base of the controller image and of the isolation test.
FROM debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979
COPY --from=build --chmod=0555 /source/target/release/rolvya-coding-worker /usr/local/bin/
# Fargate gives an empty volume the owner and mode of the directory named by VOLUME.
COPY --from=build --chown=10001:10001 --chmod=0700 /empty /workspace
VOLUME ["/workspace"]
USER 10001:10001
CMD ["rolvya-coding-worker", "--provider-proxy"]
