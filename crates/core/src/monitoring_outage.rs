use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum MonitoringError {
    #[error("unsupported monitoring source: {0}")]
    UnsupportedSource(String),
    #[error("invalid webhook payload: {0}")]
    InvalidPayload(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonitoringSource {
    Zabbix,
    Prometheus,
}

impl MonitoringSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Zabbix => "zabbix",
            Self::Prometheus => "prometheus",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertStatus {
    Firing,
    Resolved,
}

impl AlertStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Firing => "firing",
            Self::Resolved => "resolved",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertTargetKind {
    Olt,
    PonPort,
    Odp,
}

impl AlertTargetKind {
    pub fn parse(_raw: &str) -> Result<Self, MonitoringError> {
        todo!("parse alert target kind")
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Olt => "olt",
            Self::PonPort => "pon_port",
            Self::Odp => "odp",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NormalizedMonitoringAlert {
    pub source: MonitoringSource,
    pub external_alert_id: String,
    pub status: AlertStatus,
    pub severity: String,
    pub summary: String,
    pub description: String,
    pub target_kind: AlertTargetKind,
    pub olt_code: Option<String>,
    pub pon_slot: Option<i16>,
    pub pon_port: Option<i16>,
    pub odp_code: Option<String>,
    pub fired_at: DateTime<Utc>,
}

pub fn parse_zabbix_webhook(
    _payload: &serde_json::Value,
    _now: DateTime<Utc>,
) -> Result<NormalizedMonitoringAlert, MonitoringError> {
    todo!("parse zabbix webhook")
}

pub fn parse_prometheus_alertmanager_webhook(
    _payload: &serde_json::Value,
    _now: DateTime<Utc>,
) -> Result<Vec<NormalizedMonitoringAlert>, MonitoringError> {
    todo!("parse prometheus alertmanager webhook")
}

pub fn map_alert_severity_to_impact_urgency(_severity: &str) -> (&'static str, &'static str) {
    todo!("map severity to impact and urgency")
}

pub fn build_mass_outage_resolution_message(
    _parent_ticket_number: &str,
    _child_ticket_number: &str,
    _customer_name: &str,
    _resolution_note: &str,
) -> String {
    todo!("build mass outage resolution notification")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn zabbix_webhook_parses_pon_port_down_alert_and_maps_priority() {
        let now = Utc::now();
        let payload = json!({
            "event_id": "ZBX-99881",
            "status": "PROBLEM",
            "severity": "disaster",
            "trigger_name": "OLT PON Port 1/3 LOS",
            "olt_code": "OLT-JKT-01",
            "pon_interface": "1/3",
            "message": "Fiber cut detected on GPON 1/3"
        });
        let alert = parse_zabbix_webhook(&payload, now).expect("zabbix");
        assert_eq!(alert.source, MonitoringSource::Zabbix);
        assert_eq!(alert.external_alert_id, "ZBX-99881");
        assert_eq!(alert.status, AlertStatus::Firing);
        assert_eq!(alert.target_kind, AlertTargetKind::PonPort);
        assert_eq!(alert.olt_code.as_deref(), Some("OLT-JKT-01"));
        assert_eq!(alert.pon_slot, Some(1));
        assert_eq!(alert.pon_port, Some(3));
        assert_eq!(
            map_alert_severity_to_impact_urgency(&alert.severity),
            ("high", "high")
        );
    }

    #[test]
    fn prometheus_alertmanager_webhook_parses_multiple_alerts_including_odp_and_resolved() {
        let now = Utc::now();
        let payload = json!({
            "version": "4",
            "alerts": [
                {
                    "status": "firing",
                    "fingerprint": "prom-fp-1",
                    "labels": {
                        "alertname": "OdpSplitterDown",
                        "severity": "critical",
                        "odp_code": "ODP-JKT-01"
                    },
                    "annotations": {
                        "summary": "ODP-JKT-01 all ONTs LOS",
                        "description": "8 ONTs offline simultaneously"
                    }
                },
                {
                    "status": "resolved",
                    "fingerprint": "prom-fp-2",
                    "labels": {
                        "alertname": "OltUnreachable",
                        "severity": "high",
                        "olt_code": "OLT-BDG-02"
                    },
                    "annotations": {
                        "summary": "OLT-BDG-02 recovered"
                    }
                }
            ]
        });
        let alerts = parse_prometheus_alertmanager_webhook(&payload, now).expect("prom");
        assert_eq!(alerts.len(), 2);
        assert_eq!(alerts[0].target_kind, AlertTargetKind::Odp);
        assert_eq!(alerts[0].odp_code.as_deref(), Some("ODP-JKT-01"));
        assert_eq!(alerts[0].status, AlertStatus::Firing);
        assert_eq!(alerts[1].target_kind, AlertTargetKind::Olt);
        assert_eq!(alerts[1].status, AlertStatus::Resolved);
    }

    #[test]
    fn mass_outage_resolution_message_includes_parent_child_and_note() {
        let msg = build_mass_outage_resolution_message(
            "INC-2026-0001",
            "INC-2026-0002",
            "Budi Santoso",
            "Fiber backbone telah disambung ulang",
        );
        assert!(msg.contains("INC-2026-0001"));
        assert!(msg.contains("INC-2026-0002"));
        assert!(msg.contains("Budi Santoso"));
        assert!(msg.contains("Fiber backbone telah disambung ulang"));
    }
}
