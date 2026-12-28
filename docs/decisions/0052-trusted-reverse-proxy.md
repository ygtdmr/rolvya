# ADR 0052 — Trusted reverse proxy in front of the browser listener

Status: **Approved 2026-12-28; implemented; not yet used on a real host**
Date: 2026-12-28
Owner instruction: The Owner asked for general reverse proxy support "with a good security rule", rather than something specific to Caddy. Told that the proxy then sees passwords and sessions in clear text, the Owner accepted that TLS ends at a trusted proxy.

## Context

The controller terminates TLS itself and refused every forwarded header. A host that already serves other sites on port 443 could therefore not publish the panel through its existing proxy. If a proxy only relayed the bytes, the controller would see one address for all visitors: its limits per client would be shared, and one attacker could lock out everyone.

## Decision

1. **Off by default.** Without `reverse_proxy` in the host configuration nothing changes: browsers connect directly, and forwarded headers are refused.
2. **Exact proxy addresses.** `trusted_addresses` lists one to four IP addresses. Ranges, wildcard, multicast and IPv4-mapped addresses are refused. While it is set, a connection from any other address is closed before TLS.
3. **One visitor per request.** The proxy must send exactly one `X-Forwarded-For` header with exactly one IP address, and `X-Forwarded-Proto: https`. `X-Forwarded-Host` and `X-Forwarded-Port` are optional but must match the canonical origin. `X-Forwarded-Server` is ignored. A missing, repeated or malformed value, `Forwarded`, or any other `X-Forwarded-*` header is refused. A list of addresses is refused because it means that the proxy passed on what the visitor wrote.
4. **Limits follow the visitor.** Request, sign-in and email limits use the reported address.
5. **TLS stays on between proxy and controller.** There is no plain HTTP listener. All other checks stay the same: `Host`, `Origin`, `Sec-Fetch-Site`, CSRF and cookies.
6. **A private certificate is allowed on that connection only.** Browsers never see it, and the proxy is configured to trust exactly this certificate. The controller still checks its name, dates, chain and key, with the last configured certificate as the root. No public certificate, open port 80 or renewal hook is needed on the controller host.

## Consequences

- **The proxy host becomes part of the trusted base.** Whoever controls it can read passwords, one-time codes and session cookies, and act as a signed-in user. It needs the same care as the controller host.
- The controller believes the proxy about the visitor's address. A proxy that copies the visitor's own header would defeat the limits; rule 3 detects the common form of this mistake.
- This covers the browser listener only. The worker protocol is not published through this proxy.

## Alternatives

- **PROXY protocol** keeps TLS in the controller and is safer against a compromised proxy. It needs a plugin in Caddy and a TCP mode in other proxies. Not implemented; it can be added later.
- **Trusting address ranges or a hop count** is common elsewhere, but easier to configure too widely.

Setup: [public TLS](../operations/public-tls-and-storage.md#behind-a-reverse-proxy).
