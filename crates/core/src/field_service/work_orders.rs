use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkOrderKind {
    PsbInstallation,
    IncidentRepair,
    Relocation,
    Dismantle,
}

impl WorkOrderKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::PsbInstallation => "psb_installation",
            Self::IncidentRepair => "incident_repair",
            Self::Relocation => "relocation",
            Self::Dismantle => "dismantle",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, FieldServiceError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "psb_installation" => Ok(Self::PsbInstallation),
            "incident_repair" => Ok(Self::IncidentRepair),
            "relocation" => Ok(Self::Relocation),
            "dismantle" => Ok(Self::Dismantle),
            other => Err(FieldServiceError::InvalidValue(format!(
                "invalid work order kind: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkOrderStatus {
    Assigned,
    Accepted,
    CheckedIn,
    Completed,
    Cancelled,
}

impl WorkOrderStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Assigned => "assigned",
            Self::Accepted => "accepted",
            Self::CheckedIn => "checked_in",
            Self::Completed => "completed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, FieldServiceError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "assigned" => Ok(Self::Assigned),
            "accepted" => Ok(Self::Accepted),
            "checked_in" => Ok(Self::CheckedIn),
            "completed" => Ok(Self::Completed),
            "cancelled" => Ok(Self::Cancelled),
            other => Err(FieldServiceError::InvalidValue(format!(
                "invalid work order status: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpticalSignalQuality {
    Good,
    Warning,
    Critical,
}

impl OpticalSignalQuality {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Good => "good",
            Self::Warning => "warning",
            Self::Critical => "critical",
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum FieldServiceError {
    #[error("invalid value: {0}")]
    InvalidValue(String),
    #[error("illegal work order transition from {from} to {to}")]
    IllegalTransition {
        from: &'static str,
        to: &'static str,
    },
    #[error("invalid GPS coordinates: {0}")]
    InvalidGps(String),
    #[error("invalid optical attenuation: {0}")]
    InvalidOpticalPower(String),
}

pub fn validate_work_order_transition(
    from: WorkOrderStatus,
    to: WorkOrderStatus,
) -> Result<(), FieldServiceError> {
    let allowed = matches!(
        (from, to),
        (WorkOrderStatus::Assigned, WorkOrderStatus::Accepted)
            | (WorkOrderStatus::Assigned, WorkOrderStatus::Cancelled)
            | (WorkOrderStatus::Accepted, WorkOrderStatus::CheckedIn)
            | (WorkOrderStatus::Accepted, WorkOrderStatus::Cancelled)
            | (WorkOrderStatus::CheckedIn, WorkOrderStatus::Completed)
            | (WorkOrderStatus::CheckedIn, WorkOrderStatus::Cancelled)
    );
    if !allowed {
        return Err(FieldServiceError::IllegalTransition {
            from: from.as_str(),
            to: to.as_str(),
        });
    }
    Ok(())
}

pub fn validate_gps_checkin(lat: f64, lon: f64) -> Result<(), FieldServiceError> {
    if !lat.is_finite()
        || !lon.is_finite()
        || !(-90.0..=90.0).contains(&lat)
        || !(-180.0..=180.0).contains(&lon)
    {
        return Err(FieldServiceError::InvalidGps(format!(
            "latitude ({lat}) or longitude ({lon}) out of bounds"
        )));
    }
    Ok(())
}

pub fn validate_optical_attenuation_dbm(
    rx_power_dbm: Decimal,
) -> Result<OpticalSignalQuality, FieldServiceError> {
    let max_valid = Decimal::ZERO;
    let min_valid = Decimal::from(-45);
    if rx_power_dbm > max_valid || rx_power_dbm < min_valid {
        return Err(FieldServiceError::InvalidOpticalPower(format!(
            "optical Rx power {rx_power_dbm} dBm is outside physical range [-45, 0]"
        )));
    }
    let good_high = Decimal::from(-8);
    let good_low = Decimal::from(-25);
    let warn_low = Decimal::from(-28);

    if rx_power_dbm <= good_high && rx_power_dbm >= good_low {
        Ok(OpticalSignalQuality::Good)
    } else if rx_power_dbm < good_low && rx_power_dbm >= warn_low {
        Ok(OpticalSignalQuality::Warning)
    } else {
        Ok(OpticalSignalQuality::Critical)
    }
}

pub fn can_technician_view_work_order(
    viewer_id: Uuid,
    is_field_tech_only: bool,
    assigned_technician_id: Uuid,
    viewer_team_id: Option<Uuid>,
    wo_team_id: Option<Uuid>,
) -> bool {
    if !is_field_tech_only {
        return true;
    }
    if viewer_id == assigned_technician_id {
        return true;
    }
    matches!((viewer_team_id, wo_team_id), (Some(vt), Some(wt)) if vt == wt)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn work_order_transitions_enforce_accept_checkin_complete_sequence() {
        assert!(validate_work_order_transition(
            WorkOrderStatus::Assigned,
            WorkOrderStatus::Accepted
        )
        .is_ok());
        assert!(validate_work_order_transition(
            WorkOrderStatus::Accepted,
            WorkOrderStatus::CheckedIn
        )
        .is_ok());
        assert!(validate_work_order_transition(
            WorkOrderStatus::CheckedIn,
            WorkOrderStatus::Completed
        )
        .is_ok());
        assert!(validate_work_order_transition(
            WorkOrderStatus::Assigned,
            WorkOrderStatus::Completed
        )
        .is_err());
        assert!(validate_work_order_transition(
            WorkOrderStatus::Completed,
            WorkOrderStatus::Cancelled
        )
        .is_err());
    }

    #[test]
    fn gps_checkin_and_optical_attenuation_validate_and_classify() {
        assert!(validate_gps_checkin(3.5952, 98.6722).is_ok());
        assert!(validate_gps_checkin(95.0, 98.6722).is_err());
        assert!(validate_gps_checkin(3.5952, 185.0).is_err());

        assert_eq!(
            validate_optical_attenuation_dbm(Decimal::from_str("-18.5").unwrap()).unwrap(),
            OpticalSignalQuality::Good
        );
        assert_eq!(
            validate_optical_attenuation_dbm(Decimal::from_str("-26.2").unwrap()).unwrap(),
            OpticalSignalQuality::Warning
        );
        assert_eq!(
            validate_optical_attenuation_dbm(Decimal::from_str("-31.0").unwrap()).unwrap(),
            OpticalSignalQuality::Critical
        );
        assert!(validate_optical_attenuation_dbm(Decimal::from_str("2.0").unwrap()).is_err());
        assert!(validate_optical_attenuation_dbm(Decimal::from_str("-50.0").unwrap()).is_err());
    }

    #[test]
    fn technician_visibility_isolates_to_own_or_team_work_orders() {
        let tech_a = Uuid::new_v4();
        let tech_b = Uuid::new_v4();
        let team_1 = Uuid::new_v4();
        let team_2 = Uuid::new_v4();

        assert!(can_technician_view_work_order(
            tech_a,
            true,
            tech_a,
            Some(team_1),
            Some(team_2)
        ));
        assert!(can_technician_view_work_order(
            tech_a,
            true,
            tech_b,
            Some(team_1),
            Some(team_1)
        ));
        assert!(!can_technician_view_work_order(
            tech_a,
            true,
            tech_b,
            Some(team_1),
            Some(team_2)
        ));
        assert!(can_technician_view_work_order(
            tech_a,
            false,
            tech_b,
            None,
            Some(team_2)
        ));
    }
}
