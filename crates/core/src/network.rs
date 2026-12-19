use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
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

impl CidrPrefix {
    pub fn parse(_input: &str) -> Result<Self, NetworkError> {
        Err(NetworkError::InvalidCidr("not implemented".to_string()))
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

    pub fn contains_prefix(&self, _child: &CidrPrefix) -> bool {
        false
    }

    pub fn overlaps(&self, _other: &CidrPrefix) -> bool {
        false
    }

    pub fn contains_ip(&self, _ip: IpAddr) -> bool {
        false
    }
}

pub fn validate_network_code(_raw: &str) -> Result<String, NetworkError> {
    Err(NetworkError::InvalidCode("not implemented".to_string()))
}

pub fn validate_gps_coordinates(
    _lat: Option<Decimal>,
    _lon: Option<Decimal>,
) -> Result<(), NetworkError> {
    Err(NetworkError::InvalidCoordinates {
        lat: String::new(),
        lon: String::new(),
    })
}

pub fn validate_splitter_ratio(_raw: &str) -> Result<u32, NetworkError> {
    Err(NetworkError::InvalidSplitterRatio(
        "not implemented".to_string(),
    ))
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
        assert_eq!(validate_network_code(" pop-jkt-01 ").expect("code"), "POP-JKT-01");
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
