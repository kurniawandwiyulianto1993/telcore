use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TicketType {
    Incident,
    ServiceRequest,
}

impl TicketType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Incident => "incident",
            Self::ServiceRequest => "service_request",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, TicketingError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "incident" => Ok(Self::Incident),
            "service_request" => Ok(Self::ServiceRequest),
            other => Err(TicketingError::InvalidValue(format!(
                "invalid ticket_type: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TicketStatus {
    New,
    Assigned,
    InProgress,
    PendingCustomer,
    Resolved,
    Closed,
    Cancelled,
}

impl TicketStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Assigned => "assigned",
            Self::InProgress => "in_progress",
            Self::PendingCustomer => "pending_customer",
            Self::Resolved => "resolved",
            Self::Closed => "closed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, TicketingError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "new" => Ok(Self::New),
            "assigned" => Ok(Self::Assigned),
            "in_progress" => Ok(Self::InProgress),
            "pending_customer" => Ok(Self::PendingCustomer),
            "resolved" => Ok(Self::Resolved),
            "closed" => Ok(Self::Closed),
            "cancelled" => Ok(Self::Cancelled),
            other => Err(TicketingError::InvalidValue(format!(
                "invalid ticket status: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImpactLevel {
    High,
    Medium,
    Low,
}

impl ImpactLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UrgencyLevel {
    High,
    Medium,
    Low,
}

impl UrgencyLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TicketPriority {
    P1,
    P2,
    P3,
    P4,
}

impl TicketPriority {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::P1 => "p1",
            Self::P2 => "p2",
            Self::P3 => "p3",
            Self::P4 => "p4",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, TicketingError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "p1" => Ok(Self::P1),
            "p2" => Ok(Self::P2),
            "p3" => Ok(Self::P3),
            "p4" => Ok(Self::P4),
            other => Err(TicketingError::InvalidValue(format!(
                "invalid priority: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommentVisibility {
    Public,
    Internal,
}

impl CommentVisibility {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Internal => "internal",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum SlaCalendar {
    #[serde(rename = "24x7")]
    Always24x7,
    BusinessHours {
        tz_offset_minutes: i32,
        work_start_hour: u32,
        work_end_hour: u32,
        holidays: Vec<NaiveDate>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlaPauseInterval {
    pub paused_at: DateTime<Utc>,
    pub resumed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlaEscalationLevel {
    None,
    Warning75,
    Critical90,
    Breached,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlaClockSnapshot {
    pub elapsed_minutes: i64,
    pub target_minutes: i64,
    pub percent_consumed: Decimal,
    pub is_paused: bool,
    pub is_breached: bool,
    pub escalation_level: SlaEscalationLevel,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum TicketingError {
    #[error("invalid value: {0}")]
    InvalidValue(String),
    #[error("category '{category}' is not valid for ticket type '{ticket_type}'")]
    InvalidCategory {
        ticket_type: &'static str,
        category: String,
    },
    #[error("illegal ticket transition from {from} to {to}")]
    IllegalTransition {
        from: &'static str,
        to: &'static str,
    },
}

pub fn compute_priority(_impact: ImpactLevel, _urgency: UrgencyLevel) -> TicketPriority {
    todo!("implement Impact x Urgency priority matrix")
}

pub fn validate_ticket_category(
    _ticket_type: TicketType,
    _category: &str,
) -> Result<(), TicketingError> {
    todo!("implement incident vs service request category validation")
}

pub fn validate_ticket_transition(
    _from: TicketStatus,
    _to: TicketStatus,
) -> Result<(), TicketingError> {
    todo!("implement ticket lifecycle transition validation")
}

pub fn compute_elapsed_sla_minutes(
    _start: DateTime<Utc>,
    _as_of: DateTime<Utc>,
    _calendar: &SlaCalendar,
    _pauses: &[SlaPauseInterval],
) -> i64 {
    todo!("implement SLA elapsed minutes with business hours, holidays & pauses")
}

pub fn evaluate_sla_status(
    _start: DateTime<Utc>,
    _as_of: DateTime<Utc>,
    _target_minutes: i64,
    _calendar: &SlaCalendar,
    _pauses: &[SlaPauseInterval],
) -> SlaClockSnapshot {
    todo!("implement SLA evaluation with 75%/90%/breach triggers")
}

pub fn should_dispatch_customer_notification(_visibility: CommentVisibility) -> bool {
    todo!("implement strict internal note notification guard")
}

pub fn validate_attachment_key(_storage_key: &str) -> Result<String, TicketingError> {
    todo!("implement attachment storage key validation")
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn priority_matrix_maps_impact_times_urgency_to_p1_through_p4() {
        assert_eq!(
            compute_priority(ImpactLevel::High, UrgencyLevel::High),
            TicketPriority::P1
        );
        assert_eq!(
            compute_priority(ImpactLevel::High, UrgencyLevel::Medium),
            TicketPriority::P2
        );
        assert_eq!(
            compute_priority(ImpactLevel::Medium, UrgencyLevel::High),
            TicketPriority::P2
        );
        assert_eq!(
            compute_priority(ImpactLevel::Medium, UrgencyLevel::Medium),
            TicketPriority::P3
        );
        assert_eq!(
            compute_priority(ImpactLevel::High, UrgencyLevel::Low),
            TicketPriority::P3
        );
        assert_eq!(
            compute_priority(ImpactLevel::Low, UrgencyLevel::High),
            TicketPriority::P3
        );
        assert_eq!(
            compute_priority(ImpactLevel::Medium, UrgencyLevel::Low),
            TicketPriority::P4
        );
        assert_eq!(
            compute_priority(ImpactLevel::Low, UrgencyLevel::Low),
            TicketPriority::P4
        );
    }

    #[test]
    fn incident_and_service_request_categories_and_transitions_are_strictly_separated() {
        assert!(validate_ticket_category(TicketType::Incident, "fiber_cut").is_ok());
        assert!(validate_ticket_category(TicketType::Incident, "high_attenuation").is_ok());
        assert!(validate_ticket_category(TicketType::Incident, "psb_installation").is_err());

        assert!(validate_ticket_category(TicketType::ServiceRequest, "psb_installation").is_ok());
        assert!(validate_ticket_category(TicketType::ServiceRequest, "relocation").is_ok());
        assert!(validate_ticket_category(TicketType::ServiceRequest, "fiber_cut").is_err());

        assert!(validate_ticket_transition(TicketStatus::New, TicketStatus::Assigned).is_ok());
        assert!(
            validate_ticket_transition(TicketStatus::InProgress, TicketStatus::PendingCustomer)
                .is_ok()
        );
        assert!(
            validate_ticket_transition(TicketStatus::PendingCustomer, TicketStatus::InProgress)
                .is_ok()
        );
        assert!(validate_ticket_transition(TicketStatus::Closed, TicketStatus::InProgress).is_err());
    }

    #[test]
    fn sla_timer_respects_business_hours_weekends_holidays_pauses_and_75_90_triggers() {
        // WIB = UTC+7 (420 min), work hours 08:00..17:00 (9h = 540 min/day).
        // Friday 2026-12-25 is a holiday; Sat 26 & Sun 27 are weekend.
        let calendar = SlaCalendar::BusinessHours {
            tz_offset_minutes: 420,
            work_start_hour: 8,
            work_end_hour: 17,
            holidays: vec![NaiveDate::from_ymd_opt(2026, 12, 25).unwrap()],
        };

        // Ticket opened Thu 2026-12-24 15:00 WIB (= 08:00 UTC).
        // Thu active: 15:00..17:00 WIB = 120 min.
        // Fri 25 (holiday), Sat 26, Sun 27 = 0 min.
        // Mon 2026-12-28 08:00..11:00 WIB (= 01:00..04:00 UTC) = 180 min.
        // Total without pause = 300 min.
        // With 60 min pause on Mon 09:00..10:00 WIB (= 02:00..03:00 UTC) -> net = 240 min.
        let start = Utc.with_ymd_and_hms(2026, 12, 24, 8, 0, 0).unwrap();
        let as_of = Utc.with_ymd_and_hms(2026, 12, 28, 4, 0, 0).unwrap();
        let pauses = vec![SlaPauseInterval {
            paused_at: Utc.with_ymd_and_hms(2026, 12, 28, 2, 0, 0).unwrap(),
            resumed_at: Some(Utc.with_ymd_and_hms(2026, 12, 28, 3, 0, 0).unwrap()),
        }];

        let elapsed = compute_elapsed_sla_minutes(start, as_of, &calendar, &pauses);
        assert_eq!(elapsed, 240);

        // Target 300 min -> 240/300 = 80% -> Warning75
        let snap75 = evaluate_sla_status(start, as_of, 300, &calendar, &pauses);
        assert_eq!(snap75.escalation_level, SlaEscalationLevel::Warning75);
        assert!(!snap75.is_breached);

        // Target 260 min -> 240/260 = 92.3% -> Critical90
        let snap90 = evaluate_sla_status(start, as_of, 260, &calendar, &pauses);
        assert_eq!(snap90.escalation_level, SlaEscalationLevel::Critical90);
        assert!(!snap90.is_breached);

        // Target 240 min -> 100% -> Breached
        let snap_breach = evaluate_sla_status(start, as_of, 240, &calendar, &pauses);
        assert_eq!(snap_breach.escalation_level, SlaEscalationLevel::Breached);
        assert!(snap_breach.is_breached);
    }

    #[test]
    fn internal_notes_never_dispatch_customer_notifications_and_attachments_reject_traversal() {
        assert!(should_dispatch_customer_notification(
            CommentVisibility::Public
        ));
        assert!(!should_dispatch_customer_notification(
            CommentVisibility::Internal
        ));
        assert!(validate_attachment_key("tickets/2026/otdr-trace.png").is_ok());
        assert!(validate_attachment_key("../etc/passwd").is_err());
    }
}
