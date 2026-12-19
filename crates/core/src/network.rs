use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum NetworkError {
    #[error("invalid CIDR notation: {0}")]
    InvalidCidr(String),
    #[error("invalid IP address: {0}")]
    InvalidIp(String),
    #[error("IP version mismatch: expected IPv{expected}, got IPv{actual}")]
    IpVersionMismatch { expected: u8, actual: u8 },
    #[error("child prefix {child} is not contained within parent prefix {parent}")]
    PrefixNotContained { child: String, parent: String },
    #[error("invalid GPS coordinates: lat={lat}, lon={lon}")]
    InvalidCoordinates { lat: String, lon: String },
    #[error("invalid splitter ratio: {0}")]
    InvalidSplitterRatio(String),
    #[error("invalid port capacity or port number: {0}")]
    InvalidPort(String),
    #[error("invalid network code: {0}")]
    InvalidCode(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceRole {
    Bras,
    Olt,
    Router,
    Switch,
}

impl DeviceRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Bras => "bras",
            Self::Olt => "olt",
            Self::Router => "router",
            Self::Switch => "switch",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IpamPurpose {
    Container,
    DynamicPool,
    StaticIpv4,
    Ipv6Pd,
}

impl IpamPurpose {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Container => "container",
            Self::DynamicPool => "dynamic_pool",
            Self::StaticIpv4 => "static_ipv4",
            Self::Ipv6Pd => "ipv6_pd",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AllocationKind {
    StaticIpv4,
    Ipv6Pd,
    DynamicLease,
}

impl AllocationKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::StaticIpv4 => "static_ipv4",
            Self::Ipv6Pd => "ipv6_pd",
            Self::DynamicLease => "dynamic_lease",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CidrPrefix {
    pub network: IpAddr,
    pub prefix_len: u8,
}

fn ipv4_mask(prefix_len: u8) -> u32 {
    if prefix_len == 0 {
        0
    } else {
        u32::MAX << (32 - prefix_len)
    }
}

fn ipv6_mask(prefix_len: u8) -> u128 {
    if prefix_len == 0 {
        0
    } else {
        u128::MAX << (128 - prefix_len)
    }
}

impl CidrPrefix {
    pub fn parse(input: &str) -> Result<Self, NetworkError> {
        let trimmed = input.trim();
        let (addr_str, len_str) = trimmed
            .split_once('/')
            .ok_or_else(|| NetworkError::InvalidCidr(trimmed.to_string()))?;

        let addr: IpAddr = addr_str
            .parse()
            .map_err(|_| NetworkError::InvalidCidr(trimmed.to_string()))?;
        let prefix_len: u8 = len_str
            .parse()
            .map_err(|_| NetworkError::InvalidCidr(trimmed.to_string()))?;

        let network = match addr {
            IpAddr::V4(v4) => {
                if prefix_len > 32 {
                    return Err(NetworkError::InvalidCidr(trimmed.to_string()));
                }
                let masked = u32::from(v4) & ipv4_mask(prefix_len);
                IpAddr::V4(Ipv4Addr::from(masked))
            }
            IpAddr::V6(v6) => {
                if prefix_len > 128 {
                    return Err(NetworkError::InvalidCidr(trimmed.to_string()));
                }
                let masked = u128::from(v6) & ipv6_mask(prefix_len);
                IpAddr::V6(Ipv6Addr::from(masked))
            }
        };

        Ok(Self {
            network,
            prefix_len,
        })
    }

    pub fn ip_version(&self) -> u8 {
        match self.network {
            IpAddr::V4(_) => 4,
            IpAddr::V6(_) => 6,
        }
    }

    pub fn canonical_string(&self) -> String {
        format!("{}/{}", self.network, self.prefix_len)
    }

    pub fn contains_prefix(&self, child: &CidrPrefix) -> bool {
        if self.prefix_len > child.prefix_len {
            return false;
        }
        match (self.network, child.network) {
            (IpAddr::V4(parent_v4), IpAddr::V4(child_v4)) => {
                let mask = ipv4_mask(self.prefix_len);
                (u32::from(parent_v4) & mask) == (u32::from(child_v4) & mask)
            }
            (IpAddr::V6(parent_v6), IpAddr::V6(child_v6)) => {
                let mask = ipv6_mask(self.prefix_len);
                (u128::from(parent_v6) & mask) == (u128::from(child_v6) & mask)
            }
            _ => false,
        }
    }

    pub fn overlaps(&self, other: &CidrPrefix) -> bool {
        self.contains_prefix(other) || other.contains_prefix(self)
    }

    pub fn contains_ip(&self, ip: IpAddr) -> bool {
        let host_prefix = match ip {
            IpAddr::V4(_) => Self {
                network: ip,
                prefix_len: 32,
            },
            IpAddr::V6(_) => Self {
                network: ip,
                prefix_len: 128,
            },
        };
        self.contains_prefix(&host_prefix)
    }
}

pub fn validate_network_code(raw: &str) -> Result<String, NetworkError> {
    let normalized = raw.trim().to_ascii_uppercase();
    if normalized.is_empty() || normalized.len() > 64 {
        return Err(NetworkError::InvalidCode(raw.to_string()));
    }
    if !normalized
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(NetworkError::InvalidCode(raw.to_string()));
    }
    Ok(normalized)
}

pub fn validate_gps_coordinates(
    lat: Option<Decimal>,
    lon: Option<Decimal>,
) -> Result<(), NetworkError> {
    match (lat, lon) {
        (None, None) => Ok(()),
        (Some(la), Some(lo)) => {
            let min_lat = Decimal::from(-90);
            let max_lat = Decimal::from(90);
            let min_lon = Decimal::from(-180);
            let max_lon = Decimal::from(180);
            if la < min_lat || la > max_lat || lo < min_lon || lo > max_lon {
                return Err(NetworkError::InvalidCoordinates {
                    lat: la.to_string(),
                    lon: lo.to_string(),
                });
            }
            Ok(())
        }
        (la, lo) => Err(NetworkError::InvalidCoordinates {
            lat: la.map(|v| v.to_string()).unwrap_or_default(),
            lon: lo.map(|v| v.to_string()).unwrap_or_default(),
        }),
    }
}

pub fn validate_splitter_ratio(raw: &str) -> Result<u32, NetworkError> {
    let trimmed = raw.trim();
    let (lhs, rhs) = trimmed
        .split_once(':')
        .ok_or_else(|| NetworkError::InvalidSplitterRatio(trimmed.to_string()))?;
    if lhs != "1" {
        return Err(NetworkError::InvalidSplitterRatio(trimmed.to_string()));
    }
    let outputs: u32 = rhs
        .parse()
        .map_err(|_| NetworkError::InvalidSplitterRatio(trimmed.to_string()))?;
    if matches!(outputs, 2 | 4 | 8 | 16 | 32 | 64) {
        Ok(outputs)
    } else {
        Err(NetworkError::InvalidSplitterRatio(trimmed.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn cidr_parses_normalizes_and_checks_containment_and_overlap_for_ipv4_and_ipv6() {
        let parent4 = CidrPrefix::parse("103.10.20.1/24").expect("valid v4");
        assert_eq!(parent4.canonical_string(), "103.10.20.0/24");
        assert_eq!(parent4.ip_version(), 4);

        let child4 = CidrPrefix::parse("103.10.20.128/26").expect("valid child v4");
        assert!(parent4.contains_prefix(&child4));
        assert!(parent4.overlaps(&child4));
        assert!(!child4.contains_prefix(&parent4));

        let host4 = CidrPrefix::parse("103.10.20.130/32").expect("host v4");
        assert!(child4.contains_prefix(&host4));
        assert!(child4.contains_ip(IpAddr::from_str("103.10.20.130").expect("ip")));
        assert!(!child4.contains_ip(IpAddr::from_str("103.10.20.10").expect("ip")));

        let other4 = CidrPrefix::parse("103.10.21.0/24").expect("other v4");
        assert!(!parent4.overlaps(&other4));

        let parent6 = CidrPrefix::parse("2001:db8:abcd::/48").expect("valid v6");
        let pd6 = CidrPrefix::parse("2001:db8:abcd:0100::/56").expect("valid pd");
        assert_eq!(parent6.ip_version(), 6);
        assert!(parent6.contains_prefix(&pd6));
        assert!(parent6.overlaps(&pd6));
    }

    #[test]
    fn cidr_rejects_malformed_or_out_of_range_prefix_lengths() {
        assert!(CidrPrefix::parse("10.0.0.0/33").is_err());
        assert!(CidrPrefix::parse("2001:db8::/129").is_err());
        assert!(CidrPrefix::parse("not-a-cidr").is_err());
        assert!(CidrPrefix::parse("10.0.0.1").is_err());
    }

    #[test]
    fn validates_gps_coordinates_splitter_ratios_and_codes() {
        assert_eq!(
            validate_network_code(" pop-jkt-01 ").expect("code"),
            "POP-JKT-01"
        );
        assert!(validate_network_code(" ").is_err());

        assert_eq!(validate_splitter_ratio("1:8").expect("1:8"), 8);
        assert_eq!(validate_splitter_ratio("1:16").expect("1:16"), 16);
        assert!(validate_splitter_ratio("2:8").is_err());
        assert!(validate_splitter_ratio("1:7").is_err());

        assert!(validate_gps_coordinates(
            Some(Decimal::from_str("-6.208763").expect("lat")),
            Some(Decimal::from_str("106.845599").expect("lon")),
        )
        .is_ok());
        assert!(validate_gps_coordinates(
            Some(Decimal::from_str("95.000000").expect("lat")),
            Some(Decimal::from_str("106.000000").expect("lon")),
        )
        .is_err());
    }
}
