use chrono::NaiveDate;
use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum AnalyticsError {
    #[error("period_end ({end}) must be on or after period_start ({start})")]
    InvalidDateRange { start: NaiveDate, end: NaiveDate },
    #[error("date range exceeds maximum allowed window of {max_days} days")]
    DateRangeTooWide { max_days: i64 },
    #[error("invalid customer segment filter: {0}")]
    InvalidCustomerSegment(String),
    #[error("metric input cannot be negative: {0}")]
    NegativeInput(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CustomerSegmentFilter {
    All,
    Residential,
    Corporate,
}

impl CustomerSegmentFilter {
    pub fn parse(raw: Option<&str>) -> Result<Self, AnalyticsError> {
        let Some(val) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(Self::All);
        };
        match val.to_ascii_lowercase().as_str() {
            "all" => Ok(Self::All),
            "residential" => Ok(Self::Residential),
            "corporate" => Ok(Self::Corporate),
            other => Err(AnalyticsError::InvalidCustomerSegment(other.to_string())),
        }
    }

    pub fn as_db_filter(self) -> Option<&'static str> {
        match self {
            Self::All => None,
            Self::Residential => Some("residential"),
            Self::Corporate => Some("corporate"),
        }
    }
}

pub const MAX_ANALYTICS_RANGE_DAYS: i64 = 366;

fn round2(val: Decimal) -> Decimal {
    val.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero)
}

pub fn validate_analytics_date_range(
    period_start: NaiveDate,
    period_end: NaiveDate,
) -> Result<i64, AnalyticsError> {
    if period_end < period_start {
        return Err(AnalyticsError::InvalidDateRange {
            start: period_start,
            end: period_end,
        });
    }
    let inclusive_days = (period_end - period_start).num_days() + 1;
    if inclusive_days > MAX_ANALYTICS_RANGE_DAYS {
        return Err(AnalyticsError::DateRangeTooWide {
            max_days: MAX_ANALYTICS_RANGE_DAYS,
        });
    }
    Ok(inclusive_days)
}

pub fn compute_arpu(mrr: Decimal, active_customers: i64) -> Result<Decimal, AnalyticsError> {
    if mrr < Decimal::ZERO {
        return Err(AnalyticsError::NegativeInput("mrr"));
    }
    if active_customers < 0 {
        return Err(AnalyticsError::NegativeInput("active_customers"));
    }
    if active_customers == 0 {
        return Ok(Decimal::new(0, 2));
    }
    Ok(round2(mrr / Decimal::from(active_customers)))
}

pub fn compute_churn_rate_percent(
    churned_count: i64,
    active_base_count: i64,
) -> Result<Decimal, AnalyticsError> {
    if churned_count < 0 {
        return Err(AnalyticsError::NegativeInput("churned_count"));
    }
    if active_base_count < 0 {
        return Err(AnalyticsError::NegativeInput("active_base_count"));
    }
    if active_base_count == 0 {
        return Ok(Decimal::new(0, 2));
    }
    let pct =
        (Decimal::from(churned_count) * Decimal::from(100)) / Decimal::from(active_base_count);
    Ok(round2(pct))
}

pub fn compute_collection_ratio_percent(
    total_collected: Decimal,
    total_invoiced: Decimal,
) -> Result<Decimal, AnalyticsError> {
    if total_collected < Decimal::ZERO {
        return Err(AnalyticsError::NegativeInput("total_collected"));
    }
    if total_invoiced < Decimal::ZERO {
        return Err(AnalyticsError::NegativeInput("total_invoiced"));
    }
    if total_invoiced == Decimal::ZERO {
        return Ok(Decimal::new(0, 2));
    }
    let pct = (total_collected * Decimal::from(100)) / total_invoiced;
    Ok(round2(pct))
}

pub fn compute_sla_compliance_percent(
    compliant_tickets: i64,
    total_tickets: i64,
) -> Result<Decimal, AnalyticsError> {
    if compliant_tickets < 0 {
        return Err(AnalyticsError::NegativeInput("compliant_tickets"));
    }
    if total_tickets < 0 {
        return Err(AnalyticsError::NegativeInput("total_tickets"));
    }
    if total_tickets == 0 {
        return Ok(Decimal::new(10000, 2));
    }
    let bounded = compliant_tickets.min(total_tickets);
    let pct = (Decimal::from(bounded) * Decimal::from(100)) / Decimal::from(total_tickets);
    Ok(round2(pct))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Decimal {
        Decimal::from_str_exact(s).unwrap()
    }

    #[test]
    fn arpu_and_mrr_use_exact_decimal_and_handle_zero_customers() {
        assert_eq!(compute_arpu(d("1000000.00"), 3).unwrap(), d("333333.33"));
        assert_eq!(compute_arpu(d("0.00"), 0).unwrap(), d("0.00"));
        assert!(matches!(
            compute_arpu(d("-100.00"), 2),
            Err(AnalyticsError::NegativeInput("mrr"))
        ));
        assert!(matches!(
            compute_arpu(d("100.00"), -1),
            Err(AnalyticsError::NegativeInput("active_customers"))
        ));
    }

    #[test]
    fn growth_and_churn_rate_calculate_percentage_precisely() {
        assert_eq!(compute_churn_rate_percent(5, 200).unwrap(), d("2.50"));
        assert_eq!(compute_churn_rate_percent(0, 0).unwrap(), d("0.00"));
        assert_eq!(compute_churn_rate_percent(3, 7).unwrap(), d("42.86"));
        assert!(matches!(
            compute_churn_rate_percent(-1, 10),
            Err(AnalyticsError::NegativeInput("churned_count"))
        ));
    }

    #[test]
    fn collection_ratio_matches_invoice_and_subledger_totals_with_zero_guard() {
        assert_eq!(
            compute_collection_ratio_percent(d("850000.00"), d("1000000.00")).unwrap(),
            d("85.00")
        );
        assert_eq!(
            compute_collection_ratio_percent(d("0.00"), d("0.00")).unwrap(),
            d("0.00")
        );
        assert_eq!(
            compute_collection_ratio_percent(d("1000000.00"), d("1000000.00")).unwrap(),
            d("100.00")
        );
        assert!(matches!(
            compute_collection_ratio_percent(d("-1.00"), d("100.00")),
            Err(AnalyticsError::NegativeInput("total_collected"))
        ));
    }

    #[test]
    fn sla_compliance_segment_and_date_range_validation_enforce_bounds() {
        assert_eq!(compute_sla_compliance_percent(19, 20).unwrap(), d("95.00"));
        assert_eq!(compute_sla_compliance_percent(0, 0).unwrap(), d("100.00"));

        assert_eq!(
            CustomerSegmentFilter::parse(None).unwrap(),
            CustomerSegmentFilter::All
        );
        assert_eq!(
            CustomerSegmentFilter::parse(Some("residential")).unwrap(),
            CustomerSegmentFilter::Residential
        );
        assert_eq!(
            CustomerSegmentFilter::parse(Some("CORPORATE")).unwrap(),
            CustomerSegmentFilter::Corporate
        );
        assert!(matches!(
            CustomerSegmentFilter::parse(Some("wholesale")),
            Err(AnalyticsError::InvalidCustomerSegment(_))
        ));

        let d1 = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let d2 = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
        assert_eq!(validate_analytics_date_range(d1, d2).unwrap(), 31);
        assert!(matches!(
            validate_analytics_date_range(d2, d1),
            Err(AnalyticsError::InvalidDateRange { .. })
        ));
        let d3 = NaiveDate::from_ymd_opt(2028, 12, 31).unwrap();
        assert!(matches!(
            validate_analytics_date_range(d1, d3),
            Err(AnalyticsError::DateRangeTooWide { .. })
        ));
    }
}
