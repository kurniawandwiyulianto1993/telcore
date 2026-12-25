pub mod kb_csat;
pub use kb_csat::*;

use std::collections::HashSet;

use chrono::{
    DateTime, Datelike, Duration, FixedOffset, NaiveDate, NaiveTime, TimeZone, Utc, Weekday,
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const INCIDENT_CATEGORIES: &[&str] = &[
    "connection_down",
    "fiber_cut",
    "high_attenuation",
    "packet_loss",
    "other_incident",
];

pub const SERVICE_REQUEST_CATEGORIES: &[&str] = &[
    "psb_installation",
    "relocation",
    "cpe_replacement",
    "dismantle",
    "package_change",
    "other_request",
];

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SlaEscalationLevel {
    None,
    Warning75,
    Critical90,
    Breached,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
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

pub fn compute_priority(impact: ImpactLevel, urgency: UrgencyLevel) -> TicketPriority {
    match (impact, urgency) {
        (ImpactLevel::High, UrgencyLevel::High) => TicketPriority::P1,
        (ImpactLevel::High, UrgencyLevel::Medium) | (ImpactLevel::Medium, UrgencyLevel::High) => {
            TicketPriority::P2
        }
        (ImpactLevel::High, UrgencyLevel::Low)
        | (ImpactLevel::Medium, UrgencyLevel::Medium)
        | (ImpactLevel::Low, UrgencyLevel::High) => TicketPriority::P3,
        (ImpactLevel::Medium, UrgencyLevel::Low)
        | (ImpactLevel::Low, UrgencyLevel::Medium)
        | (ImpactLevel::Low, UrgencyLevel::Low) => TicketPriority::P4,
    }
}

pub fn validate_ticket_category(
    ticket_type: TicketType,
    category: &str,
) -> Result<(), TicketingError> {
    let normalized = category.trim().to_ascii_lowercase();
    let allowed = match ticket_type {
        TicketType::Incident => INCIDENT_CATEGORIES,
        TicketType::ServiceRequest => SERVICE_REQUEST_CATEGORIES,
    };
    if !allowed.contains(&normalized.as_str()) {
        return Err(TicketingError::InvalidCategory {
            ticket_type: ticket_type.as_str(),
            category: normalized,
        });
    }
    Ok(())
}

pub fn validate_ticket_transition(
    from: TicketStatus,
    to: TicketStatus,
) -> Result<(), TicketingError> {
    let allowed = matches!(
        (from, to),
        (TicketStatus::New, TicketStatus::Assigned)
            | (TicketStatus::New, TicketStatus::InProgress)
            | (TicketStatus::New, TicketStatus::Cancelled)
            | (TicketStatus::Assigned, TicketStatus::InProgress)
            | (TicketStatus::Assigned, TicketStatus::PendingCustomer)
            | (TicketStatus::Assigned, TicketStatus::Cancelled)
            | (TicketStatus::InProgress, TicketStatus::PendingCustomer)
            | (TicketStatus::InProgress, TicketStatus::Resolved)
            | (TicketStatus::InProgress, TicketStatus::Cancelled)
            | (TicketStatus::PendingCustomer, TicketStatus::InProgress)
            | (TicketStatus::PendingCustomer, TicketStatus::Resolved)
            | (TicketStatus::PendingCustomer, TicketStatus::Cancelled)
            | (TicketStatus::Resolved, TicketStatus::Closed)
            | (TicketStatus::Resolved, TicketStatus::InProgress)
    );
    if !allowed {
        return Err(TicketingError::IllegalTransition {
            from: from.as_str(),
            to: to.as_str(),
        });
    }
    Ok(())
}

fn active_calendar_minutes(
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    calendar: &SlaCalendar,
) -> i64 {
    if end <= start {
        return 0;
    }
    match calendar {
        SlaCalendar::Always24x7 => (end - start).num_minutes().max(0),
        SlaCalendar::BusinessHours {
            tz_offset_minutes,
            work_start_hour,
            work_end_hour,
            holidays,
        } => {
            if work_end_hour <= work_start_hour || *work_end_hour > 24 {
                return 0;
            }
            let offset = FixedOffset::east_opt(tz_offset_minutes * 60)
                .unwrap_or_else(|| FixedOffset::east_opt(0).expect("utc"));
            let start_local = start.with_timezone(&offset);
            let end_local = end.with_timezone(&offset);
            let holiday_set: HashSet<NaiveDate> = holidays.iter().copied().collect();

            let mut total_secs: i64 = 0;
            let mut cur_date = start_local.date_naive();
            let last_date = end_local.date_naive();

            while cur_date <= last_date {
                let wd = cur_date.weekday();
                let is_weekend = matches!(wd, Weekday::Sat | Weekday::Sun);
                if !is_weekend && !holiday_set.contains(&cur_date) {
                    let day_open_naive = cur_date.and_time(
                        NaiveTime::from_hms_opt(*work_start_hour, 0, 0).expect("valid start hour"),
                    );
                    let day_close_naive = if *work_end_hour == 24 {
                        (cur_date + Duration::days(1))
                            .and_time(NaiveTime::from_hms_opt(0, 0, 0).expect("midnight"))
                    } else {
                        cur_date.and_time(
                            NaiveTime::from_hms_opt(*work_end_hour, 0, 0).expect("valid end hour"),
                        )
                    };
                    let open_dt = offset
                        .from_local_datetime(&day_open_naive)
                        .single()
                        .expect("fixed offset")
                        .with_timezone(&Utc);
                    let close_dt = offset
                        .from_local_datetime(&day_close_naive)
                        .single()
                        .expect("fixed offset")
                        .with_timezone(&Utc);

                    let overlap_start = start.max(open_dt);
                    let overlap_end = end.min(close_dt);
                    if overlap_end > overlap_start {
                        total_secs += (overlap_end - overlap_start).num_seconds();
                    }
                }
                cur_date += Duration::days(1);
            }
            total_secs / 60
        }
    }
}

pub fn compute_elapsed_sla_minutes(
    start: DateTime<Utc>,
    as_of: DateTime<Utc>,
    calendar: &SlaCalendar,
    pauses: &[SlaPauseInterval],
) -> i64 {
    if as_of <= start {
        return 0;
    }
    let gross = active_calendar_minutes(start, as_of, calendar);
    let mut paused_total: i64 = 0;
    for p in pauses {
        let p_start = p.paused_at.max(start);
        let p_end = p.resumed_at.unwrap_or(as_of).min(as_of);
        if p_end > p_start {
            paused_total += active_calendar_minutes(p_start, p_end, calendar);
        }
    }
    (gross - paused_total).max(0)
}

pub fn evaluate_sla_status(
    start: DateTime<Utc>,
    as_of: DateTime<Utc>,
    target_minutes: i64,
    calendar: &SlaCalendar,
    pauses: &[SlaPauseInterval],
) -> SlaClockSnapshot {
    let elapsed_minutes = compute_elapsed_sla_minutes(start, as_of, calendar, pauses);
    let is_paused = pauses.iter().any(|p| p.resumed_at.is_none());
    let safe_target = target_minutes.max(1);
    let percent_consumed =
        (Decimal::from(elapsed_minutes) * Decimal::from(100)) / Decimal::from(safe_target);
    let percent_rounded = percent_consumed.round_dp(2);

    let escalation_level = if elapsed_minutes >= safe_target {
        SlaEscalationLevel::Breached
    } else if percent_consumed >= Decimal::from(90) {
        SlaEscalationLevel::Critical90
    } else if percent_consumed >= Decimal::from(75) {
        SlaEscalationLevel::Warning75
    } else {
        SlaEscalationLevel::None
    };

    SlaClockSnapshot {
        elapsed_minutes,
        target_minutes: safe_target,
        percent_consumed: percent_rounded,
        is_paused,
        is_breached: escalation_level == SlaEscalationLevel::Breached,
        escalation_level,
    }
}

pub fn should_dispatch_customer_notification(visibility: CommentVisibility) -> bool {
    matches!(visibility, CommentVisibility::Public)
}

pub fn validate_attachment_key(storage_key: &str) -> Result<String, TicketingError> {
    let trimmed = storage_key.trim();
    if trimmed.is_empty() || trimmed.contains("..") || trimmed.starts_with('/') {
        return Err(TicketingError::InvalidValue(
            "invalid attachment storage_key".into(),
        ));
    }
    Ok(trimmed.to_string())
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
        assert!(validate_ticket_transition(
            TicketStatus::InProgress,
            TicketStatus::PendingCustomer
        )
        .is_ok());
        assert!(validate_ticket_transition(
            TicketStatus::PendingCustomer,
            TicketStatus::InProgress
        )
        .is_ok());
        assert!(
            validate_ticket_transition(TicketStatus::Closed, TicketStatus::InProgress).is_err()
        );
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
