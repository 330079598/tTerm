//! Decode only numeric TCP listeners. Wildcard listeners are reached via loopback.
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

fn from_ss(row: &str) -> Option<SocketAddr> {
    let (family, local) = row.split_once(' ')?;
    let (host, port) = local.rsplit_once(':')?;
    // ss annotates interface-bound IPv4 and IPv6 listeners with %dev, e.g.
    // 127.0.0.53%lo or [fe80::1%eth0].
    let host = host.trim_matches(['[', ']']);
    let host = host.split_once('%').map_or(host, |(ip, _)| ip);
    let ip = match (family, host) {
        ("4", "*") => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        ("6", "*") => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
        _ => host.parse().ok()?,
    };
    Some(SocketAddr::new(ip, port.parse().ok()?))
}

fn from_proc(row: &str) -> Option<SocketAddr> {
    let (addr, port) = row.split_once(':')?;
    if !addr.is_ascii() {
        return None;
    }
    let word = |s: &str| u32::from_str_radix(s, 16).ok().map(u32::to_le_bytes);
    let ip = match addr.len() {
        8 => IpAddr::V4(Ipv4Addr::from(word(addr)?)),
        32 => {
            let mut bytes = [0; 16];
            for i in (0..16).step_by(4) {
                bytes[i..i + 4].copy_from_slice(&word(&addr[2 * i..2 * i + 8])?);
            }
            IpAddr::V6(Ipv6Addr::from(bytes))
        }
        _ => return None,
    };
    Some(SocketAddr::new(ip, u16::from_str_radix(port, 16).ok()?))
}

pub(super) fn parse(output: &str) -> Option<Vec<SocketAddr>> {
    if !output.contains("__TTERM_LIST_END__") {
        return None;
    }
    let mut entries = output
        .lines()
        .filter_map(|line| {
            if let Some(row) = line.strip_prefix("__TTERM_LISTEN__ ") {
                from_ss(row.trim())
            } else {
                from_proc(line.strip_prefix("__TTERM_TCP_HEX__ ")?.trim())
            }
        })
        .filter(|s| s.port() != 0)
        .take(256)
        .collect::<Vec<_>>();
    entries.sort_unstable_by_key(|s| (s.port(), s.ip()));
    entries.dedup();
    entries.truncate(128);
    Some(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numeric_endpoints_are_sorted_and_deduplicated() {
        let sample = "__TTERM_LISTEN__ 6 [::1]:443\n__TTERM_LISTEN__ 4 *:80\n__TTERM_LISTEN__ 4 invalid:12\n__TTERM_TCP_HEX__ 0100007F:0016\n__TTERM_TCP_HEX__ 00000000000000000000000001000000:01BB\n__TTERM_LIST_END__";
        assert_eq!(
            parse(sample)
                .unwrap()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            ["127.0.0.1:22", "0.0.0.0:80", "[::1]:443"]
        );
        assert_eq!(
            from_ss("4 127.0.0.53%lo:53"),
            Some("127.0.0.53:53".parse().unwrap())
        );
        assert_eq!(
            from_ss("6 [fe80::1%eth0]:22"),
            Some("[fe80::1]:22".parse().unwrap())
        );
        assert_eq!(from_ss("6 [::1%lo]:53"), Some("[::1]:53".parse().unwrap()));
        assert!(parse("").is_none());
    }
}
