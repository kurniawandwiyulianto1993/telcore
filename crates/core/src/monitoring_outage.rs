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
    pub fn parse(raw: &str) -> Result<Self, MonitoringError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "olt" => Ok(Self::Olt),
            "pon_port" | "pon" => Ok(Self::PonPort),
            "odp" => Ok(Self::Odp),
            other => Err(MonitoringError::InvalidPayload(format!(
                "unsupported target_kind: {other}"
            ))),
        }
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

fn parse_pon_interface(raw: &str) -> Option<(i16, i16)> {
    let cleaned = raw
        .trim()
        .trim_start_matches("gpon-olt_")
        .trim_start_matches("gpon-onu_")
        .split(':')
        .next()
        .unwrap_or_default();
    let segs: Vec<&str> = cleaned.split('/').collect();
    match segs.as_slice() {
        [slot, port] => Some((slot.parse().ok()?, port.parse().ok()?)),
        [_frame, slot, port] => Some((slot.parse().ok()?, port.parse().ok()?)),
        _ => None,
    }
}

fn infer_target_kind(
    odp_code: &Option<String>,
    olt_code: &Option<String>,
    pon_slot: Option<i16>,
    pon_port: Option<i16>,
) -> Result<AlertTargetKind, MonitoringError> {
    if odp_code.is_some() {
        Ok(AlertTargetKind::Odp)
    } else if olt_code.is_some() && pon_slot.is_some() && pon_port.is_some() {
        Ok(AlertTargetKind::PonPort)
    } else if olt_code.is_some() {
        Ok(AlertTargetKind::Olt)
    } else {
        Err(MonitoringError::InvalidPayload(
            "alert must identify odp_code or olt_code (with optional pon_slot/pon_port)".into(),
        ))
    }
}

pub fn parse_zabbix_webhook(
    payload: &serde_json::Value,
    now: DateTime<Utc>,
) -> Result<NormalizedMonitoringAlert, MonitoringError> {
    let event_id = payload
        .get("event_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| MonitoringError::InvalidPayload("zabbix event_id is required".into()))?
        .to_string();

    let status_raw = payload
        .get("status")
        .and_then(|v| v.as_str())
        .unwrap_or("PROBLEM")
        .trim()
        .to_ascii_uppercase();
    let status = match status_raw.as_str() {
        "OK" | "RESOLVED" => AlertStatus::Resolved,
        _ => AlertStatus::Firing,
    };

    let severity = payload
        .get("severity")
        .and_then(|v| v.as_str())
        .unwrap_or("high")
        .trim()
        .to_ascii_lowercase();

    let summary = payload
        .get("trigger_name")
        .or_else(|| payload.get("summary"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Zabbix Network Alert")
        .to_string();

    let description = payload
        .get("message")
        .or_else(|| payload.get("description"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&summary)
        .to_string();

    let olt_code = payload
        .get("olt_code")
        .or_else(|| payload.get("host"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let odp_code = payload
        .get("odp_code")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let mut pon_slot = payload
        .get("pon_slot")
        .and_then(|v| v.as_i64())
        .and_then(|n| i16::try_from(n).ok());
    let mut pon_port = payload
        .get("pon_port")
        .and_then(|v| v.as_i64())
        .and_then(|n| i16::try_from(n).ok());

    if pon_slot.is_none() || pon_port.is_none() {
        if let Some((s, p)) = payload
            .get("pon_interface")
            .and_then(|v| v.as_str())
            .and_then(parse_pon_interface)
        {
            pon_slot = Some(s);
            pon_port = Some(p);
        }
    }

    let target_kind = infer_target_kind(&odp_code, &olt_code, pon_slot, pon_port)?;

    Ok(NormalizedMonitoringAlert {
        source: MonitoringSource::Zabbix,
        external_alert_id: event_id,
        status,
        severity,
        summary,
        description,
        target_kind,
        olt_code,
        pon_slot,
        pon_port,
        odp_code,
        fired_at: now,
    })
}

pub fn parse_prometheus_alertmanager_webhook(
    payload: &serde_json::Value,
    now: DateTime<Utc>,
) -> Result<Vec<NormalizedMonitoringAlert>, MonitoringError> {
    let alerts_arr = payload
        .get("alerts")
        .and_then(|v| v.as_array())
        .filter(|a| !a.is_empty())
        .ok_or_else(|| {
            MonitoringError::InvalidPayload("prometheus webhook requires non-empty alerts[]".into())
        })?;

    let mut out = Vec::with_capacity(alerts_arr.len());
    for (idx, item) in alerts_arr.iter().enumerate() {
        let labels = item.get("labels").unwrap_or(&serde_json::Value::Null);
        let annotations = item.get("annotations").unwrap_or(&serde_json::Value::Null);

        let fingerprint = item
            .get("fingerprint")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| {
                let name = labels
                    .get("alertname")
                    .and_then(|v| v.as_str())
                    .unwrap_or("alert");
                format!("{name}-{idx}")
            });

        let status_raw = item
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("firing")
            .trim()
            .to_ascii_lowercase();
        let status = if status_raw == "resolved" {
            AlertStatus::Resolved
        } else {
            AlertStatus::Firing
        };

        let severity = labels
            .get("severity")
            .and_then(|v| v.as_str())
            .unwrap_or("high")
            .trim()
            .to_ascii_lowercase();

        let summary = annotations
            .get("summary")
            .or_else(|| labels.get("alertname"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Prometheus Alert")
            .to_string();

        let description = annotations
            .get("description")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&summary)
            .to_string();

        let olt_code = labels
            .get("olt_code")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        let odp_code = labels
            .get("odp_code")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        let mut pon_slot = labels.get("pon_slot").and_then(|v| {
            v.as_str()
                .and_then(|s| s.parse::<i16>().ok())
                .or_else(|| v.as_i64().and_then(|n| i16::try_from(n).ok()))
        });
        let mut pon_port = labels.get("pon_port").and_then(|v| {
            v.as_str()
                .and_then(|s| s.parse::<i16>().ok())
                .or_else(|| v.as_i64().and_then(|n| i16::try_from(n).ok()))
        });

        if pon_slot.is_none() || pon_port.is_none() {
            if let Some((s, p)) = labels
                .get("pon_interface")
                .and_then(|v| v.as_str())
                .and_then(parse_pon_interface)
            {
                pon_slot = Some(s);
                pon_port = Some(p);
            }
        }

        let target_kind = infer_target_kind(&odp_code, &olt_code, pon_slot, pon_port)?;

        out.push(NormalizedMonitoringAlert {
            source: MonitoringSource::Prometheus,
            external_alert_id: fingerprint,
            status,
            severity,
            summary,
            description,
            target_kind,
            olt_code,
            pon_slot,
            pon_port,
            odp_code,
            fired_at: now,
        });
    }

    Ok(out)
}

pub fn map_alert_severity_to_impact_urgency(severity: &str) -> (&'static str, &'static str) {
    match severity.trim().to_ascii_lowercase().as_str() {
        "disaster" | "critical" | "p1" => ("high", "high"),
        "high" | "major" | "p2" => ("high", "medium"),
        "warning" | "average" | "medium" | "p3" => ("medium", "medium"),
        _ => ("low", "low"),
    }
}

pub fn build_mass_outage_resolution_message(
    parent_ticket_number: &str,
    child_ticket_number: &str,
    customer_name: &str,
    resolution_note: &str,
) -> String {
    format!(
        "Halo {}, gangguan massal ({}) terkait tiket Anda ({}) telah selesai ditangani. Catatan penyelesaian: {}. Terima kasih atas kesabaran Anda.",
        customer_name.trim(),
        parent_ticket_number.trim(),
        child_ticket_number.trim(),
        resolution_note.trim()
    )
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
