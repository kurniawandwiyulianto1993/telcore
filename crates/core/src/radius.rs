use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;
use thiserror::Error;

use crate::network::CidrPrefix;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum RadiusError {
    #[error("invalid RADIUS username: {0}")]
    InvalidUsername(String),
    #[error("PPPoE password must not be empty")]
    MissingPassword,
    #[error("invalid static IPv4 address: {0}")]
    InvalidStaticIpv4(String),
    #[error("invalid IPv6 PD prefix: {0}")]
    InvalidIpv6Pd(String),
    #[error("bandwidth must be positive")]
    InvalidBandwidth,
    #[error("invalid profile or group name: {0}")]
    InvalidGroup(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessMethod {
    Pppoe,
    Ipoe,
}

impl AccessMethod {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pppoe => "pppoe",
            Self::Ipoe => "ipoe",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RadiusServiceState {
    Active,
    Isolated,
    Terminated,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadiusAccountSpec {
    pub username: String,
    pub password: Option<String>,
    pub access_method: AccessMethod,
    pub state: RadiusServiceState,
    pub download_mbps: u32,
    pub upload_mbps: u32,
    pub radius_profile: String,
    pub static_ipv4: Option<String>,
    pub ipv6_pd: Option<String>,
    pub isolation_group: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadiusAvPair {
    pub attribute: String,
    pub op: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadiusUserGroupEntry {
    pub groupname: String,
    pub priority: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadiusSyncPlan {
    pub username: String,
    pub radcheck: Vec<RadiusAvPair>,
    pub radreply: Vec<RadiusAvPair>,
    pub radusergroup: Vec<RadiusUserGroupEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadacctSample {
    pub input_octets: u64,
    pub output_octets: u64,
    pub session_seconds: u64,
    pub is_active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotaUsageSummary {
    pub upload_bytes: u64,
    pub download_bytes: u64,
    pub total_bytes: u64,
    pub active_sessions: u64,
    pub total_session_seconds: u64,
}

pub fn validate_radius_username(raw: &str) -> Result<String, RadiusError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err(RadiusError::InvalidUsername(raw.to_string()));
    }
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(RadiusError::InvalidUsername(raw.to_string()));
    }
    Ok(trimmed.to_string())
}

fn parse_static_ipv4(raw: &str) -> Result<String, RadiusError> {
    let trimmed = raw.trim();
    if let Some((ip_part, prefix_part)) = trimmed.split_once('/') {
        if prefix_part != "32" {
            return Err(RadiusError::InvalidStaticIpv4(trimmed.to_string()));
        }
        let ip: Ipv4Addr = ip_part
            .parse()
            .map_err(|_| RadiusError::InvalidStaticIpv4(trimmed.to_string()))?;
        Ok(ip.to_string())
    } else {
        let ip: Ipv4Addr = trimmed
            .parse()
            .map_err(|_| RadiusError::InvalidStaticIpv4(trimmed.to_string()))?;
        Ok(ip.to_string())
    }
}

pub fn build_radius_sync_plan(spec: &RadiusAccountSpec) -> Result<RadiusSyncPlan, RadiusError> {
    let username = validate_radius_username(&spec.username)?;

    if spec.state == RadiusServiceState::Terminated {
        return Ok(RadiusSyncPlan {
            username,
            radcheck: vec![RadiusAvPair {
                attribute: "Auth-Type".to_string(),
                op: ":=".to_string(),
                value: "Reject".to_string(),
            }],
            radreply: Vec::new(),
            radusergroup: Vec::new(),
        });
    }

    let radcheck = match spec.access_method {
        AccessMethod::Pppoe => {
            let pw = spec
                .password
                .as_deref()
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .ok_or(RadiusError::MissingPassword)?;
            vec![RadiusAvPair {
                attribute: "Cleartext-Password".to_string(),
                op: ":=".to_string(),
                value: pw.to_string(),
            }]
        }
        AccessMethod::Ipoe => vec![RadiusAvPair {
            attribute: "Auth-Type".to_string(),
            op: ":=".to_string(),
            value: "Accept".to_string(),
        }],
    };

    if spec.state == RadiusServiceState::Isolated {
        let iso_group = spec.isolation_group.trim();
        if iso_group.is_empty() || iso_group.len() > 64 {
            return Err(RadiusError::InvalidGroup(spec.isolation_group.clone()));
        }
        return Ok(RadiusSyncPlan {
            username,
            radcheck,
            radreply: vec![
                RadiusAvPair {
                    attribute: "Framed-Pool".to_string(),
                    op: ":=".to_string(),
                    value: "pool-isolir".to_string(),
                },
                RadiusAvPair {
                    attribute: "Mikrotik-Rate-Limit".to_string(),
                    op: ":=".to_string(),
                    value: "128k/128k".to_string(),
                },
                RadiusAvPair {
                    attribute: "Filter-Id".to_string(),
                    op: ":=".to_string(),
                    value: "isolir".to_string(),
                },
            ],
            radusergroup: vec![RadiusUserGroupEntry {
                groupname: iso_group.to_string(),
                priority: 1,
            }],
        });
    }

    if spec.download_mbps == 0 || spec.upload_mbps == 0 {
        return Err(RadiusError::InvalidBandwidth);
    }
    let profile = spec.radius_profile.trim();
    if profile.is_empty() || profile.len() > 64 {
        return Err(RadiusError::InvalidGroup(spec.radius_profile.clone()));
    }

    let mut radreply = vec![
        RadiusAvPair {
            attribute: "Mikrotik-Rate-Limit".to_string(),
            op: ":=".to_string(),
            value: format!("{}M/{}M", spec.upload_mbps, spec.download_mbps),
        },
        RadiusAvPair {
            attribute: "Filter-Id".to_string(),
            op: ":=".to_string(),
            value: profile.to_string(),
        },
    ];

    if let Some(ref raw_v4) = spec.static_ipv4 {
        if !raw_v4.trim().is_empty() {
            let ip = parse_static_ipv4(raw_v4)?;
            radreply.push(RadiusAvPair {
                attribute: "Framed-IP-Address".to_string(),
                op: ":=".to_string(),
                value: ip,
            });
        }
    }

    if let Some(ref raw_v6) = spec.ipv6_pd {
        if !raw_v6.trim().is_empty() {
            let cidr = CidrPrefix::parse(raw_v6)
                .map_err(|_| RadiusError::InvalidIpv6Pd(raw_v6.clone()))?;
            if cidr.ip_version() != 6 {
                return Err(RadiusError::InvalidIpv6Pd(raw_v6.clone()));
            }
            radreply.push(RadiusAvPair {
                attribute: "Delegated-IPv6-Prefix".to_string(),
                op: ":=".to_string(),
                value: cidr.canonical_string(),
            });
        }
    }

    Ok(RadiusSyncPlan {
        username,
        radcheck,
        radreply,
        radusergroup: vec![RadiusUserGroupEntry {
            groupname: profile.to_string(),
            priority: 1,
        }],
    })
}

pub fn aggregate_quota_usage(samples: &[RadacctSample]) -> QuotaUsageSummary {
    let mut upload_bytes = 0u64;
    let mut download_bytes = 0u64;
    let mut active_sessions = 0u64;
    let mut total_session_seconds = 0u64;

    for s in samples {
        upload_bytes = upload_bytes.saturating_add(s.input_octets);
        download_bytes = download_bytes.saturating_add(s.output_octets);
        total_session_seconds = total_session_seconds.saturating_add(s.session_seconds);
        if s.is_active {
            active_sessions = active_sessions.saturating_add(1);
        }
    }

    QuotaUsageSummary {
        upload_bytes,
        download_bytes,
        total_bytes: upload_bytes.saturating_add(download_bytes),
        active_sessions,
        total_session_seconds,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_pppoe_active_plan_with_rate_limit_static_ipv4_ipv6_pd_and_group() {
        let spec = RadiusAccountSpec {
            username: "cust1001@telcore.id".into(),
            password: Some("Ppp0e!Secret".into()),
            access_method: AccessMethod::Pppoe,
            state: RadiusServiceState::Active,
            download_mbps: 100,
            upload_mbps: 50,
            radius_profile: "prof-100m".into(),
            static_ipv4: Some("103.10.20.55/32".into()),
            ipv6_pd: Some("2001:db8:abcd:100::/56".into()),
            isolation_group: "isolir-group".into(),
        };

        let plan = build_radius_sync_plan(&spec).expect("valid active plan");
        assert_eq!(plan.username, "cust1001@telcore.id");
        assert_eq!(
            plan.radcheck,
            vec![RadiusAvPair {
                attribute: "Cleartext-Password".into(),
                op: ":=".into(),
                value: "Ppp0e!Secret".into(),
            }]
        );
        assert!(plan.radreply.contains(&RadiusAvPair {
            attribute: "Mikrotik-Rate-Limit".into(),
            op: ":=".into(),
            value: "50M/100M".into(),
        }));
        assert!(plan.radreply.contains(&RadiusAvPair {
            attribute: "Framed-IP-Address".into(),
            op: ":=".into(),
            value: "103.10.20.55".into(),
        }));
        assert!(plan.radreply.contains(&RadiusAvPair {
            attribute: "Delegated-IPv6-Prefix".into(),
            op: ":=".into(),
            value: "2001:db8:abcd:100::/56".into(),
        }));
        assert_eq!(
            plan.radusergroup,
            vec![RadiusUserGroupEntry {
                groupname: "prof-100m".into(),
                priority: 1,
            }]
        );
    }

    #[test]
    fn builds_isolated_and_terminated_plans_consistently() {
        let isolated = build_radius_sync_plan(&RadiusAccountSpec {
            username: "cust2002@telcore.id".into(),
            password: Some("Pass1234".into()),
            access_method: AccessMethod::Pppoe,
            state: RadiusServiceState::Isolated,
            download_mbps: 100,
            upload_mbps: 100,
            radius_profile: "prof-100m".into(),
            static_ipv4: Some("103.10.20.99".into()),
            ipv6_pd: None,
            isolation_group: "isolir-group".into(),
        })
        .expect("isolated plan");

        assert_eq!(
            isolated.radusergroup,
            vec![RadiusUserGroupEntry {
                groupname: "isolir-group".into(),
                priority: 1,
            }]
        );
        assert!(isolated
            .radreply
            .iter()
            .any(|r| r.attribute == "Framed-Pool" && r.value == "pool-isolir"));
        assert!(!isolated
            .radreply
            .iter()
            .any(|r| r.attribute == "Framed-IP-Address"));

        let terminated = build_radius_sync_plan(&RadiusAccountSpec {
            username: "cust2002@telcore.id".into(),
            password: Some("Pass1234".into()),
            access_method: AccessMethod::Pppoe,
            state: RadiusServiceState::Terminated,
            download_mbps: 100,
            upload_mbps: 100,
            radius_profile: "prof-100m".into(),
            static_ipv4: None,
            ipv6_pd: None,
            isolation_group: "isolir-group".into(),
        })
        .expect("terminated plan");

        assert_eq!(
            terminated.radcheck,
            vec![RadiusAvPair {
                attribute: "Auth-Type".into(),
                op: ":=".into(),
                value: "Reject".into(),
            }]
        );
        assert!(terminated.radreply.is_empty());
        assert!(terminated.radusergroup.is_empty());
    }

    #[test]
    fn builds_ipoe_accept_plan_and_aggregates_exact_quota_bytes() {
        let ipoe = build_radius_sync_plan(&RadiusAccountSpec {
            username: "AA:BB:CC:DD:EE:FF".into(),
            password: None,
            access_method: AccessMethod::Ipoe,
            state: RadiusServiceState::Active,
            download_mbps: 50,
            upload_mbps: 50,
            radius_profile: "prof-50m".into(),
            static_ipv4: None,
            ipv6_pd: None,
            isolation_group: "isolir-group".into(),
        })
        .expect("ipoe plan");
        assert_eq!(ipoe.radcheck[0].attribute, "Auth-Type");
        assert_eq!(ipoe.radcheck[0].value, "Accept");

        let summary = aggregate_quota_usage(&[
            RadacctSample {
                input_octets: 1_000_000,
                output_octets: 5_000_000,
                session_seconds: 3600,
                is_active: true,
            },
            RadacctSample {
                input_octets: 2_500_000,
                output_octets: 7_500_000,
                session_seconds: 7200,
                is_active: false,
            },
        ]);
        assert_eq!(summary.upload_bytes, 3_500_000);
        assert_eq!(summary.download_bytes, 12_500_000);
        assert_eq!(summary.total_bytes, 16_000_000);
        assert_eq!(summary.active_sessions, 1);
        assert_eq!(summary.total_session_seconds, 10_800);
    }
}
