//! IP-derived routing position binding.
//!
//! This follows BEP42, the BitTorrent DHT security extension: a node's position
//! must have its first 21 bits and last byte match a CRC32C of the masked source
//! IP address and a small random value. The construction keeps positions
//! uniformly distributed while limiting how many positions one address can
//! claim.
//!
//! BEP42 calls this value a node ID. Highline calls it [`Position`] to keep it
//! separate from the stable peer [`crate::Fingerprint`].

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use crc::{CRC_32_ISCSI, Crc};

use crate::fingerprint::Fingerprint;
use crate::id::Position;

/// An IP address type that can derive a routing position.
///
/// This is intentionally implemented only for the concrete IPv4 and IPv6
/// address types, not for [`IpAddr`], so a structure holding a [`Position`] can
/// choose its address family at the type level.
pub trait IpBinding: Copy {
    fn position_from_seed(ip: Self, seed: &[u8; 32]) -> Position;
}

impl IpBinding for Ipv4Addr {
    fn position_from_seed(ip: Self, seed: &[u8; 32]) -> Position {
        generate_for_ipv4(ip, *seed)
    }
}

impl IpBinding for Ipv6Addr {
    fn position_from_seed(ip: Self, seed: &[u8; 32]) -> Position {
        generate_for_ipv6(ip, *seed)
    }
}

/// Derive the canonical BEP42 position for a fingerprint and observed IP.
pub fn derive_position<Ip: IpBinding>(fingerprint: Fingerprint, ip: Ip) -> Position {
    Ip::position_from_seed(ip, &fingerprint.position_seed())
}

const CRC32C: Crc<u32> = Crc::<u32>::new(&CRC_32_ISCSI);

/// BEP42 IPv4 mask.
const IPV4_MASK: u32 = 0x030f_3fff;
/// BEP42 IPv6 mask, applied to the high 64 bits of the address.
const IPV6_MASK: u64 = 0x0103_070f_1f3f_7fff;

pub fn generate_for_ip(ip: IpAddr, entropy: [u8; 32]) -> Position {
    match normalize_ip(ip) {
        IpAddr::V4(ip) => generate_for_ipv4(ip, entropy),
        IpAddr::V6(ip) => generate_for_ipv6(ip, entropy),
    }
}

pub fn generate_for_ipv4(ip: Ipv4Addr, entropy: [u8; 32]) -> Position {
    let mut bytes = entropy;
    let r = bytes[31];
    let crc = ipv4_crc(ip, r);
    apply_prefix(&mut bytes, crc);
    bytes[31] = r;
    Position::from_bytes(bytes)
}

pub fn generate_for_ipv6(ip: Ipv6Addr, entropy: [u8; 32]) -> Position {
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return generate_for_ipv4(mapped, entropy);
    }

    let mut bytes = entropy;
    let r = bytes[31];
    let crc = ipv6_crc(ip, r);
    apply_prefix(&mut bytes, crc);
    bytes[31] = r;
    Position::from_bytes(bytes)
}

pub fn is_valid_for_ip(id: &Position, ip: IpAddr) -> bool {
    match normalize_ip(ip) {
        IpAddr::V4(ip) => is_valid_for_ipv4(id, ip),
        IpAddr::V6(ip) => is_valid_for_ipv6(id, ip),
    }
}

pub fn is_valid_for_ipv4(id: &Position, ip: Ipv4Addr) -> bool {
    if is_local_ipv4(ip) {
        return true;
    }

    let bytes = id.as_bytes();
    let expected = ipv4_crc(ip, bytes[31]).to_be_bytes();
    matches_prefix(bytes, &expected)
}

pub fn is_valid_for_ipv6(id: &Position, ip: Ipv6Addr) -> bool {
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return is_valid_for_ipv4(id, mapped);
    }
    if is_local_ipv6(ip) {
        return true;
    }

    let bytes = id.as_bytes();
    let expected = ipv6_crc(ip, bytes[31]).to_be_bytes();
    matches_prefix(bytes, &expected)
}

fn normalize_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(ipv6) => match ipv6.to_ipv4_mapped() {
            Some(ipv4) => IpAddr::V4(ipv4),
            None => IpAddr::V6(ipv6),
        },
        ip => ip,
    }
}

fn apply_prefix(bytes: &mut [u8; 32], crc: u32) {
    let crc = crc.to_be_bytes();
    bytes[0] = crc[0];
    bytes[1] = crc[1];
    bytes[2] = (crc[2] & 0xf8) | (bytes[2] & 0x07);
}

fn matches_prefix(bytes: &[u8; 32], expected: &[u8; 4]) -> bool {
    bytes[0] == expected[0] && bytes[1] == expected[1] && (bytes[2] & 0xf8) == (expected[2] & 0xf8)
}

fn ipv4_crc(ip: Ipv4Addr, r: u8) -> u32 {
    let masked = (u32::from(ip) & IPV4_MASK) | (u32::from(r & 0x07) << 29);
    crc32c(&masked.to_be_bytes())
}

fn ipv6_crc(ip: Ipv6Addr, r: u8) -> u32 {
    let octets = ip.octets();
    let mut high_bytes = [0u8; 8];
    high_bytes.copy_from_slice(&octets[..8]);
    let high = u64::from_be_bytes(high_bytes);
    let masked = (high & IPV6_MASK) | (u64::from(r & 0x07) << 61);
    crc32c(&masked.to_be_bytes())
}

fn crc32c(bytes: &[u8]) -> u32 {
    let mut digest = CRC32C.digest();
    digest.update(bytes);
    digest.finalize()
}

pub fn is_local_ipv4(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_loopback() || ip.is_link_local()
}

pub fn is_local_ipv6(ip: Ipv6Addr) -> bool {
    let octets = ip.octets();
    let unique_local = (octets[0] & 0xfe) == 0xfc;
    let link_local = octets[0] == 0xfe && (octets[1] & 0xc0) == 0x80;

    ip.is_loopback() || ip.is_unspecified() || unique_local || link_local
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_fixed_hex<const N: usize>(hex: &str) -> [u8; N] {
        assert_eq!(hex.len(), N * 2);
        let chars = hex.as_bytes();
        let mut out = [0u8; N];
        for (index, slot) in out.iter_mut().enumerate() {
            let hi = hex_nibble(chars[index * 2]).unwrap();
            let lo = hex_nibble(chars[index * 2 + 1]).unwrap();
            *slot = hi << 4 | lo;
        }
        out
    }

    fn hex_nibble(byte: u8) -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    }

    fn expand_20_byte_id(hex: &str) -> Position {
        let short: [u8; 20] = parse_fixed_hex(hex);
        let mut bytes = [0u8; 32];
        bytes[..19].copy_from_slice(&short[..19]);
        bytes[31] = short[19];
        Position::from_bytes(bytes)
    }

    #[test]
    fn ipv4_bep42_vectors_validate() {
        let vectors = [
            (
                Ipv4Addr::new(124, 31, 75, 21),
                "5fbfbff10c5d6a4ec8a88e4c6ab4c28b95eee401",
            ),
            (
                Ipv4Addr::new(21, 75, 31, 124),
                "5a3ce9c14e7a08645677bbd1cfe7d8f956d53256",
            ),
            (
                Ipv4Addr::new(65, 23, 51, 170),
                "a5d43220bc8f112a3d426c84764f8c2a1150e616",
            ),
            (
                Ipv4Addr::new(84, 124, 73, 14),
                "1b0321dd1bb1fe518101ceef99462b947a01ff41",
            ),
            (
                Ipv4Addr::new(43, 213, 53, 83),
                "e56f6cbf5b7c4be0237986d5243b87aa6d51305a",
            ),
        ];

        for (ip, hex) in vectors {
            let id = expand_20_byte_id(hex);
            assert!(
                is_valid_for_ipv4(&id, ip),
                "vector {hex} should be valid for {ip}"
            );

            let mut wrong = id.into_bytes();
            wrong[0] ^= 0x80;
            assert!(!is_valid_for_ipv4(&Position::from_bytes(wrong), ip));
        }
    }

    #[test]
    fn ipv4_generation_matches_vectors() {
        let vectors = [
            (Ipv4Addr::new(124, 31, 75, 21), 1, [0x5f, 0xbf, 0xbf]),
            (Ipv4Addr::new(21, 75, 31, 124), 86, [0x5a, 0x3c, 0xe9]),
            (Ipv4Addr::new(65, 23, 51, 170), 22, [0xa5, 0xd4, 0x32]),
            (Ipv4Addr::new(84, 124, 73, 14), 65, [0x1b, 0x03, 0x21]),
            (Ipv4Addr::new(43, 213, 53, 83), 90, [0xe5, 0x6f, 0x6c]),
        ];

        for (ip, r, expected_prefix) in vectors {
            let mut entropy = [0xaa; 32];
            entropy[31] = r;
            let id = generate_for_ipv4(ip, entropy);
            let bytes = id.as_bytes();

            assert_eq!(bytes[0], expected_prefix[0]);
            assert_eq!(bytes[1], expected_prefix[1]);
            assert_eq!(bytes[2] & 0xf8, expected_prefix[2] & 0xf8);
            assert_eq!(bytes[31], r);
            assert!(is_valid_for_ipv4(&id, ip));
        }
    }

    #[test]
    fn ipv4_local_addresses_are_exempt() {
        let local = [
            Ipv4Addr::new(10, 0, 0, 1),
            Ipv4Addr::new(172, 16, 0, 1),
            Ipv4Addr::new(192, 168, 1, 1),
            Ipv4Addr::new(169, 254, 1, 1),
            Ipv4Addr::new(127, 0, 0, 1),
        ];
        let arbitrary = Position::from_bytes([0; 32]);

        for ip in local {
            assert!(is_local_ipv4(ip));
            assert!(is_valid_for_ipv4(&arbitrary, ip));
        }

        let public = Ipv4Addr::new(203, 0, 113, 10);
        assert!(!is_local_ipv4(public));
        assert!(!is_valid_for_ipv4(&arbitrary, public));
    }

    #[test]
    fn ipv6_generation_and_validation_roundtrip() {
        let ip: Ipv6Addr = "2001:db8:1234:5678:9abc:def0:1234:5678".parse().unwrap();
        let entropy = [0x42; 32];
        let id = generate_for_ipv6(ip, entropy);

        assert!(is_valid_for_ipv6(&id, ip));
        assert!(is_valid_for_ip(&id, IpAddr::V6(ip)));

        let other_ip: Ipv6Addr = "2001:db8:1234:5679:9abc:def0:1234:5678".parse().unwrap();
        assert!(!is_valid_for_ipv6(&id, other_ip));

        let mut wrong = id.into_bytes();
        wrong[0] ^= 0x80;
        assert!(!is_valid_for_ipv6(&Position::from_bytes(wrong), ip));
    }

    #[test]
    fn ipv6_local_addresses_are_exempt() {
        let local = [
            "::1".parse::<Ipv6Addr>().unwrap(),
            "::".parse::<Ipv6Addr>().unwrap(),
            "fe80::1".parse::<Ipv6Addr>().unwrap(),
            "fc00::1".parse::<Ipv6Addr>().unwrap(),
            "fd12:3456::1".parse::<Ipv6Addr>().unwrap(),
        ];
        let arbitrary = Position::from_bytes([0; 32]);

        for ip in local {
            assert!(is_local_ipv6(ip), "{ip} should be local");
            assert!(is_valid_for_ipv6(&arbitrary, ip));
        }

        let public: Ipv6Addr = "2001:db8::1".parse().unwrap();
        assert!(!is_local_ipv6(public));
    }

    #[test]
    fn ipv4_mapped_ipv6_uses_ipv4_binding() {
        let v4 = Ipv4Addr::new(124, 31, 75, 21);
        let mapped = v4.to_ipv6_mapped();
        let entropy = [0x11; 32];

        let from_v4 = generate_for_ipv4(v4, entropy);
        assert_eq!(generate_for_ipv6(mapped, entropy), from_v4);
        assert_eq!(generate_for_ip(IpAddr::V6(mapped), entropy), from_v4);
        assert!(is_valid_for_ipv6(&from_v4, mapped));
        assert!(is_valid_for_ip(&from_v4, IpAddr::V6(mapped)));
    }
}
