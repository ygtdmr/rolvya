//! ADR 0052: the trusted reverse proxy. It terminates the visitor's TLS and reports the
//! visitor in `X-Forwarded-*`. Off unless the host configures exact proxy addresses.
use super::*;
use axum::http::HeaderMap;
use std::net::IpAddr;

pub(super) struct TrustedProxy {
    addresses: Vec<IpAddr>,
    /// Host and port of the canonical origin, as a browser sends them.
    authority: String,
    port: String,
}
impl TrustedProxy {
    pub(super) fn new(addresses: Vec<IpAddr>, expected: &str) -> Result<Self, AuthError> {
        let port = origin(expected)?
            .port_or_known_default()
            .ok_or(AuthError::InvalidInput)?;
        Ok(Self {
            addresses,
            authority: expected
                .strip_prefix("https://")
                .ok_or(AuthError::InvalidInput)?
                .to_owned(),
            port: port.to_string(),
        })
    }
    pub(super) fn trusts(&self, peer: IpAddr) -> bool {
        // A dual-stack listener reports IPv4 peers as IPv4-mapped addresses.
        self.addresses.contains(&peer.to_canonical())
    }
    /// The one visitor the proxy reports. Anything missing, repeated or contradictory is
    /// refused: a list of addresses means that the proxy passed on a header that the
    /// visitor wrote. The headers are removed, so no later code can read them.
    pub(super) fn visitor(&self, headers: &mut HeaderMap) -> Result<IpAddr, AuthError> {
        if headers.contains_key("forwarded") {
            return Err(AuthError::Denied);
        }
        let mut visitor = None;
        let mut https = false;
        // Every value is visited, so a repeated header is seen twice.
        for (name, value) in headers.iter() {
            let Some(field) = name.as_str().strip_prefix("x-forwarded-") else {
                continue;
            };
            let value = value.to_str().map_err(|_| AuthError::Denied)?;
            let accepted = match field {
                "for" => {
                    let ip: IpAddr = value.parse().map_err(|_| AuthError::Denied)?;
                    visitor.replace(ip.to_canonical()).is_none()
                }
                "proto" => !std::mem::replace(&mut https, true) && value == "https",
                "host" => value == self.authority,
                "port" => value == self.port,
                // Traefik names itself here; nothing reads it.
                "server" => true,
                _ => false,
            };
            if !accepted {
                return Err(AuthError::Denied);
            }
        }
        for field in ["for", "proto", "host", "port", "server"] {
            headers.remove(format!("x-forwarded-{field}"));
        }
        visitor.filter(|_| https).ok_or(AuthError::Denied)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn visitor(headers: &[(&'static str, &'static str)]) -> Result<String, AuthError> {
        let proxy = TrustedProxy::new(vec![], "https://host.test").unwrap();
        let mut map = HeaderMap::new();
        for (name, value) in headers {
            map.append(*name, header::HeaderValue::from_static(value));
        }
        let ip = proxy.visitor(&mut map)?;
        assert!(map.keys().all(|k| !k.as_str().starts_with("x-forwarded-")));
        Ok(ip.to_string())
    }
    #[test]
    fn one_well_formed_visitor_is_required() {
        const FOR: &str = "x-forwarded-for";
        const HTTPS: (&str, &str) = ("x-forwarded-proto", "https");
        assert_eq!(
            visitor(&[(FOR, "203.0.113.7"), HTTPS]).unwrap(),
            "203.0.113.7"
        );
        assert_eq!(
            visitor(&[(FOR, "2001:db8::7"), HTTPS]).unwrap(),
            "2001:db8::7"
        );
        assert_eq!(
            visitor(&[(FOR, "::ffff:203.0.113.7"), HTTPS]).unwrap(),
            "203.0.113.7"
        );
        let extra = [
            (FOR, "203.0.113.7"),
            HTTPS,
            ("x-forwarded-host", "host.test"),
            ("x-forwarded-port", "443"),
            ("x-forwarded-server", "edge"),
        ];
        assert!(visitor(&extra).is_ok());
        for wrong in [
            vec![],
            vec![HTTPS],
            vec![(FOR, "203.0.113.7")],
            vec![(FOR, "203.0.113.7"), ("x-forwarded-proto", "http")],
            vec![(FOR, "203.0.113.7"), HTTPS, HTTPS],
            vec![(FOR, "203.0.113.7"), (FOR, "203.0.113.7"), HTTPS],
            vec![(FOR, "198.51.100.1, 203.0.113.7"), HTTPS],
            vec![(FOR, "203.0.113.7:4000"), HTTPS],
            vec![(FOR, "unknown"), HTTPS],
            vec![(FOR, ""), HTTPS],
            vec![
                (FOR, "203.0.113.7"),
                HTTPS,
                ("x-forwarded-host", "evil.test"),
            ],
            vec![(FOR, "203.0.113.7"), HTTPS, ("x-forwarded-port", "80")],
            vec![(FOR, "203.0.113.7"), HTTPS, ("x-forwarded-user", "owner")],
            vec![
                (FOR, "203.0.113.7"),
                HTTPS,
                ("forwarded", "for=203.0.113.7"),
            ],
        ] {
            assert!(visitor(&wrong).is_err(), "{wrong:?}");
        }
    }
    #[test]
    fn a_mapped_peer_address_matches_its_ipv4_form() {
        let proxy =
            TrustedProxy::new(vec!["10.66.0.1".parse().unwrap()], "https://host.test").unwrap();
        assert!(proxy.trusts("10.66.0.1".parse().unwrap()));
        assert!(proxy.trusts("::ffff:10.66.0.1".parse().unwrap()));
        assert!(!proxy.trusts("10.66.0.2".parse().unwrap()));
    }
}
