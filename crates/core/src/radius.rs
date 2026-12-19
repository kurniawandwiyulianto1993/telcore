use serde::{Deserialize, Serialize};
use thiserror::Error;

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

pub fn validate_radius_username(_raw: &str) -> Result<String, RadiusError> {
    Err(RadiusError::InvalidUsername("not implemented".to_string()))
}

pub fn build_radius_sync_plan(_spec: &RadiusAccountSpec) -> Result<RadiusSyncPlan, RadiusError> {
    Err(RadiusError::InvalidUsername("not implemented".to_string()))
}

pub fn aggregate_quota_usage(_samples: &[RadacctSample]) -> QuotaUsageSummary {
    QuotaUsageSummary {
        upload_bytes: 0,
        download_bytes: 0,
        total_bytes: 0,
        active_sessions: 0,
        total_session_seconds: 0,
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
        assert!(isolated.radreply.iter().any(|r| r.attribute == "Framed-Pool" && r.value == "pool-isolir"));
        assert!(!isolated.radreply.iter().any(|r| r.attribute == "Framed-IP-Address"));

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
