# Packs the sealed controller distribution. Nothing is compiled or downloaded
# here: the build context is the distribution directory, see scripts/build-image.sh.
# The installed acceptance journey runs in the same Debian release.
FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0 AS base

# Root-owned and read-only, like the installation on a host. The systemd unit has
# no use in a container.
FROM base AS files
COPY . /distribution
RUN cd /distribution \
 && install -d -m 0755 /opt/rolvya/bin /opt/rolvya/web /opt/rolvya/config \
 && install -m 0555 bin/rolvya-controller /opt/rolvya/bin/ \
 && install -m 0444 web/* /opt/rolvya/web/ \
 && install -m 0444 config/* /opt/rolvya/config/ \
 && install -m 0444 LICENSE THIRD-PARTY-NOTICES.txt SBOM.spdx.json SOURCE.json EVIDENCE.json COVERAGE.json \
    MANIFEST.json MANIFEST.sha256 /opt/rolvya/

FROM base

# Fixed identity: `service_uid` in the configuration must be 1001. New named
# volumes take the owner and mode of these directories.
RUN groupadd --gid 1001 rolvya \
 && useradd --uid 1001 --gid 1001 --no-create-home --home-dir /var/lib/rolvya --shell /usr/sbin/nologin rolvya \
 && install -d -o rolvya -g rolvya -m 0700 /var/lib/rolvya /var/lib/rolvya-scratch /var/lib/rolvya-keys \
    /var/lib/rolvya-backup-keys /srv/rolvya-backups /etc/rolvya

COPY --from=files /opt/rolvya /opt/rolvya

USER 1001:1001
WORKDIR /var/lib/rolvya
STOPSIGNAL SIGTERM
EXPOSE 8443
ENTRYPOINT ["/opt/rolvya/bin/rolvya-controller"]
CMD ["serve", "/etc/rolvya/deployment.json"]
