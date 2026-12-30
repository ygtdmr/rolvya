//! ADR 0057: the only networks that may connect to the installed worker listener. An
//! address is no proof of identity; the filter only keeps strangers away from TLS.
use serde::{Deserialize, Serialize};
use std::net::IpAddr;

/// One range such as `2001:db8:1::/56`, in its canonical spelling.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct AddressRange {
    network: IpAddr,
    prefix: u8,
}
/// The widest accepted ranges. A worker network at a cloud provider is smaller.
const WIDEST_V4: u8 = 16;
const WIDEST_V6: u8 = 48;
/// The address bits, left-aligned, so that one mask serves both families.
fn bits(address: IpAddr) -> u128 {
    match address {
        IpAddr::V4(a) => u128::from(a.to_bits()) << 96,
        IpAddr::V6(a) => a.to_bits(),
    }
}
fn mask(prefix: u8) -> u128 {
    u128::MAX.checked_shl(128 - u32::from(prefix)).unwrap_or(0)
}
impl AddressRange {
    pub fn contains(&self, address: IpAddr) -> bool {
        // A dual-stack socket reports IPv4 peers as IPv4-mapped IPv6 addresses.
        let address = address.to_canonical();
        address.is_ipv4() == self.network.is_ipv4()
            && bits(address) & mask(self.prefix) == bits(self.network)
    }
}
impl TryFrom<String> for AddressRange {
    type Error = &'static str;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        const INVALID: &str = "invalid address range";
        let (network, prefix) = value.split_once('/').ok_or(INVALID)?;
        let range = Self {
            network: network.parse().map_err(|_| INVALID)?,
            prefix: prefix.parse().map_err(|_| INVALID)?,
        };
        let sizes = match range.network {
            IpAddr::V4(_) => WIDEST_V4..=32,
            IpAddr::V6(_) => WIDEST_V6..=128,
        };
        if !sizes.contains(&range.prefix)
            || bits(range.network) & !mask(range.prefix) != 0
            || range.network.is_unspecified()
            || range.network.is_multicast()
            || range.network.to_canonical() != range.network
            || String::from(range.clone()) != value
        {
            return Err(INVALID);
        }
        Ok(range)
    }
}
impl From<AddressRange> for String {
    fn from(range: AddressRange) -> Self {
        format!("{}/{}", range.network, range.prefix)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn range(value: &str) -> Option<AddressRange> {
        AddressRange::try_from(value.to_owned()).ok()
    }
    #[test]
    fn a_range_contains_exactly_its_own_addresses() {
        for (network, inside, outside) in [
            (
                "2001:db8:1:a00::/56",
                &["2001:db8:1:a00::", "2001:db8:1:aff:ffff::1"][..],
                &["2001:db8:1:b00::", "2001:db8:1:9ff::1", "10.0.0.1"][..],
            ),
            (
                "10.20.0.0/16",
                &["10.20.255.255", "::ffff:10.20.0.1"],
                &["10.21.0.0", "::ffff:10.21.0.1", "::10.20.0.1"],
            ),
            ("192.0.2.7/32", &["192.0.2.7"], &["192.0.2.6"]),
            ("2001:db8::7/128", &["2001:db8::7"], &["2001:db8::6"]),
        ] {
            let network = range(network).unwrap();
            for a in inside {
                assert!(network.contains(a.parse().unwrap()), "{network:?} {a}");
            }
            for a in outside {
                assert!(!network.contains(a.parse().unwrap()), "{network:?} {a}");
            }
        }
    }
    #[test]
    fn a_wide_ambiguous_or_misspelt_range_is_refused() {
        for wrong in [
            "",
            "2001:db8::",
            "2001:db8::/47",
            "2001:db8::/129",
            "2001:db8::1/56",
            "2001:DB8::/56",
            "2001:db8::/+56",
            "2001:db8::/056",
            "::/48",
            "ff02::/48",
            "::ffff:10.0.0.0/112",
            "10.0.0.0/15",
            "10.0.0.0/33",
            "10.0.0.1/24",
            "0.0.0.0/16",
            "224.0.0.0/16",
            "10.0.0.0/24 ",
        ] {
            assert!(range(wrong).is_none(), "{wrong}");
        }
    }
}
