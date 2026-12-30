//! CIDR source allowlists and LAN bind address validation for remote MCP.
//!
//! Remote access only listens on a specific LAN address and only accepts
//! configured networks. Prefix `/0` ranges are rejected so the listener
//! cannot accidentally be exposed to the entire public internet.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// A parsed IPv4 or IPv6 network block with its network bits masked off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CidrBlock {
    network: IpAddr,
    prefix: u8,
}

/// Parses one IPv4 or IPv6 CIDR block or a single address.
///
/// A missing `/` prefix defaults to `/32` for IPv4 and `/128` for IPv6.
/// Prefix `/0` is rejected because it would allow the whole public internet.
pub fn parse_cidr(text: &str) -> Result<CidrBlock, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("A CIDR block must not be empty.".to_string());
    }
    let (address_text, prefix_text) = match text.split_once('/') {
        Some((address, prefix)) => (address, Some(prefix)),
        None => (text, None),
    };
    let address: IpAddr = address_text
        .parse()
        .map_err(|_| format!("Invalid IP address in CIDR block '{text}'."))?;
    let max_prefix: u32 = match address {
        IpAddr::V4(_) => 32,
        IpAddr::V6(_) => 128,
    };
    let prefix = match prefix_text {
        Some(raw) => {
            let parsed: u32 = raw
                .parse()
                .map_err(|_| format!("Invalid prefix length in CIDR block '{text}'."))?;
            if parsed > max_prefix {
                return Err(format!(
                    "CIDR block '{text}' has prefix /{parsed}, which exceeds the maximum /{max_prefix} for this address family."
                ));
            }
            parsed as u8
        }
        None => max_prefix as u8,
    };
    if prefix == 0 {
        return Err(format!(
            "CIDR block '{text}' uses prefix /0, which allows the entire public internet. Opening remote MCP access to all addresses is not supported; configure specific LAN source networks instead."
        ));
    }
    let network = match address {
        IpAddr::V4(v4) => IpAddr::V4(mask_v4(v4, prefix)),
        IpAddr::V6(v6) => IpAddr::V6(mask_v6(v6, prefix)),
    };
    Ok(CidrBlock { network, prefix })
}

/// Parses every configured CIDR entry and requires at least one valid block.
pub fn parse_cidr_list(entries: &[String]) -> Result<Vec<CidrBlock>, String> {
    if entries.is_empty() {
        return Err("At least one allowed source network must be configured.".to_string());
    }
    entries.iter().map(|entry| parse_cidr(entry)).collect()
}

/// Returns whether `ip` belongs to any of the allowed CIDR blocks.
///
/// IPv4-mapped IPv6 addresses such as `::ffff:192.168.1.10` are also matched
/// against IPv4 blocks, because a dual-stack listener may report IPv4 clients
/// in that form.
pub fn ip_in_cidrs(ip: IpAddr, cidrs: &[CidrBlock]) -> bool {
    match ip {
        IpAddr::V4(v4) => cidrs.iter().any(|block| ipv4_in_block(v4, block)),
        IpAddr::V6(v6) => {
            let mapped = v6
                .to_ipv4_mapped()
                .is_some_and(|v4| cidrs.iter().any(|block| ipv4_in_block(v4, block)));
            mapped || cidrs.iter().any(|block| ipv6_in_block(v6, block))
        }
    }
}

/// Parses a LAN listener bind address and rejects unspecified wildcard hosts.
pub fn validate_lan_bind_address(text: &str) -> Result<IpAddr, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(
            "A LAN bind address must not be empty; enter a specific IP address.".to_string(),
        );
    }
    let ip: IpAddr = trimmed.parse().map_err(|_| {
        format!("Invalid LAN bind address '{trimmed}'. Enter a valid IPv4 or IPv6 address.")
    })?;
    if ip.is_unspecified() {
        return Err(format!(
            "The unspecified bind address '{ip}' listens on every interface and is not allowed; enter a specific LAN address."
        ));
    }
    Ok(ip)
}

fn mask_v4(ip: Ipv4Addr, prefix: u8) -> Ipv4Addr {
    let mask = match prefix {
        0 => 0,
        32.. => u32::MAX,
        _ => u32::MAX << (32 - u32::from(prefix)),
    };
    Ipv4Addr::from(u32::from(ip) & mask)
}

fn mask_v6(ip: Ipv6Addr, prefix: u8) -> Ipv6Addr {
    let mask = match prefix {
        0 => 0,
        128.. => u128::MAX,
        _ => u128::MAX << (128 - u32::from(prefix)),
    };
    Ipv6Addr::from(u128::from(ip) & mask)
}

fn ipv4_in_block(ip: Ipv4Addr, block: &CidrBlock) -> bool {
    matches!(block.network, IpAddr::V4(network) if mask_v4(ip, block.prefix) == network)
}

fn ipv6_in_block(ip: Ipv6Addr, block: &CidrBlock) -> bool {
    matches!(block.network, IpAddr::V6(network) if mask_v6(ip, block.prefix) == network)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(text: &str) -> CidrBlock {
        parse_cidr(text).expect("valid CIDR block")
    }
    fn ip(text: &str) -> IpAddr {
        text.parse().expect("valid IP address")
    }

    #[test]
    fn parses_and_matches_ipv4_and_ipv6_blocks() {
        let ten = block("10.0.0.0/8");
        assert_eq!(ten.prefix, 8);
        assert_eq!(ten.network, ip("10.0.0.0"));
        assert!(ip_in_cidrs(ip("10.1.2.3"), &[ten]));
        assert!(!ip_in_cidrs(IpAddr::V4(Ipv4Addr::LOCALHOST), &[ten]));
        let lan = block("192.168.1.0/24");
        let host = block("192.168.1.50/32");
        assert!(ip_in_cidrs(ip("192.168.1.200"), &[lan]));
        assert!(!ip_in_cidrs(ip("192.168.2.1"), &[lan]));
        assert!(ip_in_cidrs(ip("192.168.1.50"), &[host]));
        assert!(!ip_in_cidrs(ip("192.168.1.51"), &[host]));
        assert_eq!(block("192.168.1.50").prefix, 32);
        assert_eq!(block("fd00::1").prefix, 128);
        assert_eq!(block("fd00::1").network, ip("fd00::1"));
        let ula = block("fd00::/8");
        assert!(ip_in_cidrs(ip("fd12:3456::1"), &[ula]));
        assert!(!ip_in_cidrs(ip("fe80::1"), &[ula]));
        let subnet = block("2001:db8:0:0::/64");
        assert!(ip_in_cidrs(ip("2001:db8::abcd"), &[subnet]));
        assert!(!ip_in_cidrs(IpAddr::V6(Ipv6Addr::LOCALHOST), &[subnet]));
        let host6 = block("2001:db8::1/128");
        assert!(ip_in_cidrs(ip("2001:db8::1"), &[host6]));
        assert!(!ip_in_cidrs(ip("2001:db8::2"), &[host6]));
    }

    #[test]
    fn masks_prefix_bits_without_overflowing_at_boundaries() {
        assert_eq!(block("192.168.1.50/32").network, ip("192.168.1.50"));
        assert_eq!(block("10.255.255.255/8").network, ip("10.0.0.0"));
        assert_eq!(block("172.16.99.7/24").network, ip("172.16.99.0"));
        assert_eq!(block("fd00::/8").network, ip("fd00::"));
        assert_eq!(block("2001:db8::1/128").network, ip("2001:db8::1"));
        assert_eq!(block("2001:db8::ffff/64").network, ip("2001:db8::"));
        assert_eq!(
            mask_v4(Ipv4Addr::new(1, 2, 3, 4), 32),
            Ipv4Addr::new(1, 2, 3, 4)
        );
        assert_eq!(mask_v6(Ipv6Addr::LOCALHOST, 128), Ipv6Addr::LOCALHOST);
    }

    #[test]
    fn matches_ipv4_mapped_ipv6_against_ipv4_blocks() {
        let lan = block("192.168.1.0/24");
        assert!(ip_in_cidrs(ip("::ffff:192.168.1.25"), &[lan]));
        assert!(!ip_in_cidrs(ip("::ffff:192.168.2.25"), &[lan]));
        assert!(ip_in_cidrs(
            ip("::ffff:192.168.1.25"),
            &[block("10.0.0.0/8"), lan]
        ));
    }

    #[test]
    fn rejects_wildcard_empty_and_out_of_range_cidrs() {
        for wildcard in ["0.0.0.0/0", "::/0"] {
            let error = parse_cidr(wildcard).expect_err("wildcard must be rejected");
            assert!(error.contains("/0"), "{error}");
            assert!(error.contains("public internet"), "{error}");
        }
        for invalid in ["", "not-an-ip", "10.0.0.1/33", "fd00::/129", "10.0.0.1/"] {
            assert!(parse_cidr(invalid).is_err(), "{invalid} should be rejected");
        }
    }

    #[test]
    fn validates_lists_and_lan_bind_addresses() {
        let error = parse_cidr_list(&[]).expect_err("empty list must be rejected");
        assert!(error.contains("At least one"), "{error}");
        let parsed = parse_cidr_list(&["10.0.0.0/8".to_string(), "fd00::/8".to_string()])
            .expect("valid list");
        assert_eq!(parsed.len(), 2);
        let error = parse_cidr_list(&["10.0.0.0/8".to_string(), "0.0.0.0/0".to_string()])
            .expect_err("invalid entry must reject the list");
        assert!(error.contains("/0"), "{error}");
        assert_eq!(
            validate_lan_bind_address(" 127.0.0.1 ").expect("loopback"),
            ip("127.0.0.1")
        );
        assert_eq!(
            validate_lan_bind_address("192.168.1.50").expect("LAN IPv4"),
            ip("192.168.1.50")
        );
        assert_eq!(
            validate_lan_bind_address("::1").expect("IPv6 loopback"),
            ip("::1")
        );
        for invalid in ["", "  ", "0.0.0.0", "::", "localhost", "192.168.1.999"] {
            assert!(
                validate_lan_bind_address(invalid).is_err(),
                "{invalid} should be rejected"
            );
        }
        let error = validate_lan_bind_address("0.0.0.0").expect_err("unspecified");
        assert!(error.contains("every interface"), "{error}");
    }
}
