# ADR 0057 — A direct listener for workers

Status: **Approved** by the Owner on 2026-12-30; implemented, admits no worker yet; reached from AWS in a [test](../operations/aws-qualification.md#results) on 2026-12-30
Date: 2026-12-30
Owner instruction: Shown the alternatives below, the Owner approved a separate port on the controller's own IPv6 address, limited to the worker network, and a certificate digest that the worker receives with its one-use secret.

## Context

A worker proves possession of its secret for one TLS connection. The proof fails if that connection ends anywhere but in the controller, so a reverse proxy ([ADR 0052](0052-trusted-reverse-proxy.md)) or a CDN cannot carry it. An installed controller that publishes its panel through such a proxy therefore has no path for workers. Until now the worker program also accepted only publicly trusted certificates, which would need a public name, a renewal service and usually a DNS credential on the controller host.

## Decision

1. **Off by default.** Without `worker_listener` in the host configuration no port is opened.
2. **Its own port and certificate.** The listener serves only the worker protocol, never the panel. Its port must differ from the panel's.
3. **A direct path.** Workers connect to the controller's own address. IPv6 needs neither a proxy nor an address translation. The address may be written without a DNS name.
4. **Named networks only.** `allowed_networks` lists one to four ranges, at the widest `/48` for IPv6 and `/16` for IPv4. A connection from elsewhere is closed before TLS. The host's firewall must enforce the same ranges; the address filter is a second barrier and no proof of identity.
5. **The certificate is pinned.** The controller writes the SHA-256 digest of the listener's certificate into the one-use secret. The task accepts exactly this certificate, and only for the right name and within its dates. Public certificate authorities have no say on this connection. This replaces the rule "public certificates only" for workers and the verifier; the panel, AWS and GitHub connections keep it.
6. **Nothing is enabled.** The installed listener refuses every worker: its policy permits nothing, no secret can be delivered, and neither coding work nor the model proxy is attached. Opening those gates needs the evidence of [#58](https://github.com/ygtdmr/rolvya/issues/58) and [#59](https://github.com/ygtdmr/rolvya/issues/59).

## Consequences

- Whoever can write the one-use secret decides which controller the worker trusts. That was already the most sensitive value of an attempt: it is the proof itself.
- Nothing renews the certificate. `check-tls` covers it. **Replace it only while no worker runs:** a running worker knows the old one and cannot connect again. A secret that was delivered with the old digest is useless afterwards.
- The controller host has one more reachable port. The panel's path does not change.
- The separate verifier has its own connection to the controller and follows the same rule: its protected payload names the digest too, and it accepts no other certificate.

## Alternatives

- **Forwarding TLS unopened through the proxy host** keeps the proof intact, but opens another way into a host that serves other things.
- **Peering with the provider's private network** can bypass the host's firewall and expose neighbouring hosts to the worker network.
- **A public certificate** keeps the old rule, but needs renewal, a name in public certificate logs, and trust in every public authority.

Setup: [listener for workers](../operations/controller-installation.md#listener-for-workers).
