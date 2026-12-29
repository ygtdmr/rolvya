# The isolation probe alone. The build context is `git archive` of one commit.
FROM rust:1.99.1-bookworm@sha256:e6f2cff35d0f309acf8433b4f05878ed77092602c5065cc81801177da0bb3a9c AS build
COPY . /source
WORKDIR /source
RUN cargo build --release --locked -p rolvya-isolation-probe

# The base of the controller image, so that the result also holds for a later worker image.
FROM debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979
COPY --from=build --chmod=0555 /source/target/release/rolvya-isolation-probe /usr/local/bin/
USER 10001:10001
CMD ["rolvya-isolation-probe"]
