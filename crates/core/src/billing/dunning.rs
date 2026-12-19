use crate::billing::BillingError;
use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DunningChannel {
    Email,
    Whatsapp,
}

impl DunningChannel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Email => "email",
            Self::Whatsapp => "whatsapp",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DunningPolicyConfig {
    /// Days relative to `due_date` on which reminders are sent (e.g. `[-5, -1, 1]` = H-5, H-1, H+1).
    pub reminder_offsets_days: Vec<i64>,
    /// Days after `due_date` before automatic isolation triggers (`days_overdue > grace_period_days`).
    pub grace_period_days: i64,
    /// Flat late fee amount in invoice currency (fixed-point `Decimal` arithmetic).
    pub late_fee_flat: Decimal,
    /// Percentage late fee rate (e.g. `2.5` means 2.5% of unpaid invoice amount).
    pub late_fee_percent: Decimal,
    /// Maximum percentage of active subscriptions allowed to be suspended in a single dunning cycle.
    pub circuit_breaker_max_percent: Decimal,
    /// Minimum active subscription base before percentage circuit-breaker activates.
    pub circuit_breaker_min_active_base: i64,
}

impl Default for DunningPolicyConfig {
    fn default() -> Self {
        Self {
            reminder_offsets_days: vec![-5, -1, 1],
            grace_period_days: 3,
            late_fee_flat: Decimal::ZERO,
            late_fee_percent: Decimal::ZERO,
            circuit_breaker_max_percent: Decimal::new(5, 0),
            circuit_breaker_min_active_base: 20,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DunningCandidate {
    pub due_date: NaiveDate,
    pub unpaid_amount: Decimal,
    pub active_ptp_until: Option<NaiveDate>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DunningAction {
    None,
    SendReminder {
        stage: String,
        channels: Vec<DunningChannel>,
        days_offset: i64,
    },
    SkippedByPromiseToPay {
        promised_until: NaiveDate,
    },
    SuspendService {
        days_overdue: i64,
        late_fee: Decimal,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DunningEvaluation {
    pub days_offset: i64,
    pub action: DunningAction,
    pub late_fee: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CircuitBreakerDecision {
    Allowed {
        candidate_count: i64,
        active_base: i64,
        ratio_percent: Decimal,
    },
    Tripped {
        candidate_count: i64,
        active_base: i64,
        ratio_percent: Decimal,
        threshold_percent: Decimal,
    },
}

/// Formats a day offset relative to invoice due date as a dunning stage label (`H-5`, `H0`, `H+1`).
pub fn format_reminder_stage(days_offset: i64) -> String {
    if days_offset < 0 {
        format!("H{days_offset}")
    } else if days_offset == 0 {
        "H0".to_string()
    } else {
        format!("H+{days_offset}")
    }
}

/// Computes exact `Decimal` late fee (`flat_fee + unpaid_amount * percent_rate / 100`), rounded to
/// 4 decimal places using banker's rounding (fixed-point `Decimal` arithmetic).
pub fn calculate_late_fee(
    unpaid_amount: Decimal,
    flat_fee: Decimal,
    percent_rate: Decimal,
) -> Result<Decimal, BillingError> {
    if unpaid_amount < Decimal::ZERO {
        return Err(BillingError::InvalidInput(
            "unpaid_amount cannot be negative".into(),
        ));
    }
    if flat_fee < Decimal::ZERO {
        return Err(BillingError::InvalidInput(
            "late_fee_flat cannot be negative".into(),
        ));
    }
    if percent_rate < Decimal::ZERO {
        return Err(BillingError::InvalidInput(
            "late_fee_percent cannot be negative".into(),
        ));
    }
    let hundred = Decimal::from(100);
    let pct_component = (unpaid_amount * percent_rate) / hundred;
    let total = (flat_fee + pct_component).round_dp(4);
    Ok(total)
}

/// Evaluates the dunning action for an unpaid invoice candidate on `today`.
pub fn evaluate_dunning_candidate(
    policy: &DunningPolicyConfig,
    candidate: &DunningCandidate,
    today: NaiveDate,
) -> Result<DunningEvaluation, BillingError> {
    if policy.grace_period_days < 0 {
        return Err(BillingError::InvalidInput(
            "grace_period_days cannot be negative".into(),
        ));
    }
    if candidate.unpaid_amount <= Decimal::ZERO {
        return Ok(DunningEvaluation {
            days_offset: (today - candidate.due_date).num_days(),
            action: DunningAction::None,
            late_fee: Decimal::ZERO,
        });
    }

    let days_offset = (today - candidate.due_date).num_days();

    // 1. Overdue beyond grace period -> check Promise-to-Pay first, else suspend
    if days_offset > policy.grace_period_days {
        if let Some(promised_until) = candidate.active_ptp_until {
            if today <= promised_until {
                return Ok(DunningEvaluation {
                    days_offset,
                    action: DunningAction::SkippedByPromiseToPay { promised_until },
                    late_fee: Decimal::ZERO,
                });
            }
        }
        let late_fee = calculate_late_fee(
            candidate.unpaid_amount,
            policy.late_fee_flat,
            policy.late_fee_percent,
        )?;
        return Ok(DunningEvaluation {
            days_offset,
            action: DunningAction::SuspendService {
                days_overdue: days_offset,
                late_fee,
            },
            late_fee,
        });
    }

    // 2. Scheduled staged reminder (e.g. H-5, H-1, H+1)
    if policy.reminder_offsets_days.contains(&days_offset) {
        return Ok(DunningEvaluation {
            days_offset,
            action: DunningAction::SendReminder {
                stage: format_reminder_stage(days_offset),
                channels: vec![DunningChannel::Email, DunningChannel::Whatsapp],
                days_offset,
            },
            late_fee: Decimal::ZERO,
        });
    }

    Ok(DunningEvaluation {
        days_offset,
        action: DunningAction::None,
        late_fee: Decimal::ZERO,
    })
}

/// Evaluates whether a batch of suspension candidates trips the mass-isolation circuit breaker.
pub fn evaluate_circuit_breaker(
    active_subscription_count: i64,
    suspension_candidate_count: i64,
    max_percent: Decimal,
    min_active_base: i64,
) -> Result<CircuitBreakerDecision, BillingError> {
    if active_subscription_count < 0 || suspension_candidate_count < 0 || min_active_base < 0 {
        return Err(BillingError::InvalidInput(
            "circuit breaker counts cannot be negative".into(),
        ));
    }
    if max_percent <= Decimal::ZERO || max_percent > Decimal::from(100) {
        return Err(BillingError::InvalidInput(
            "circuit_breaker_max_percent must be in (0, 100]".into(),
        ));
    }
    if active_subscription_count == 0 || suspension_candidate_count == 0 {
        return Ok(CircuitBreakerDecision::Allowed {
            candidate_count: suspension_candidate_count,
            active_base: active_subscription_count,
            ratio_percent: Decimal::ZERO,
        });
    }

    let ratio_percent = (Decimal::from(suspension_candidate_count) * Decimal::from(100)
        / Decimal::from(active_subscription_count))
    .round_dp(4);

    if active_subscription_count >= min_active_base && ratio_percent > max_percent {
        return Ok(CircuitBreakerDecision::Tripped {
            candidate_count: suspension_candidate_count,
            active_base: active_subscription_count,
            ratio_percent,
            threshold_percent: max_percent,
        });
    }

    Ok(CircuitBreakerDecision::Allowed {
        candidate_count: suspension_candidate_count,
        active_base: active_subscription_count,
        ratio_percent,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    fn dec(s: &str) -> Decimal {
        Decimal::from_str(s).expect("valid decimal")
    }

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).expect("valid date")
    }

    #[test]
    fn reminder_stages_fire_on_configured_offsets() {
        let policy = DunningPolicyConfig {
            reminder_offsets_days: vec![-5, -1, 1],
            grace_period_days: 3,
            late_fee_flat: dec("10000"),
            late_fee_percent: dec("2"),
            circuit_breaker_max_percent: dec("5"),
            circuit_breaker_min_active_base: 20,
        };
        let candidate = DunningCandidate {
            due_date: d(2026, 12, 10),
            unpaid_amount: dec("350000"),
            active_ptp_until: None,
        };

        let h_minus_5 = evaluate_dunning_candidate(&policy, &candidate, d(2026, 12, 5)).unwrap();
        assert_eq!(h_minus_5.days_offset, -5);
        assert_eq!(h_minus_5.late_fee, dec("0"));
        assert_eq!(
            h_minus_5.action,
            DunningAction::SendReminder {
                stage: "H-5".to_string(),
                channels: vec![DunningChannel::Email, DunningChannel::Whatsapp],
                days_offset: -5,
            }
        );

        let h_plus_1 = evaluate_dunning_candidate(&policy, &candidate, d(2026, 12, 11)).unwrap();
        assert_eq!(h_plus_1.days_offset, 1);
        assert_eq!(
            h_plus_1.action,
            DunningAction::SendReminder {
                stage: "H+1".to_string(),
                channels: vec![DunningChannel::Email, DunningChannel::Whatsapp],
                days_offset: 1,
            }
        );
    }

    #[test]
    fn overdue_beyond_grace_period_triggers_suspension_with_decimal_late_fee() {
        let policy = DunningPolicyConfig {
            reminder_offsets_days: vec![-5, -1, 1],
            grace_period_days: 3,
            late_fee_flat: dec("10000"),
            late_fee_percent: dec("2.5"),
            circuit_breaker_max_percent: dec("5"),
            circuit_breaker_min_active_base: 20,
        };
        let candidate = DunningCandidate {
            due_date: d(2026, 12, 10),
            unpaid_amount: dec("400000"),
            active_ptp_until: None,
        };

        // Day H+3 is still within grace period -> no suspension yet
        let within_grace =
            evaluate_dunning_candidate(&policy, &candidate, d(2026, 12, 13)).unwrap();
        assert_eq!(within_grace.action, DunningAction::None);

        // Day H+4 exceeds grace_period_days=3 -> suspend + late fee (10000 + 2.5% of 400000 = 20000)
        let overdue = evaluate_dunning_candidate(&policy, &candidate, d(2026, 12, 14)).unwrap();
        assert_eq!(overdue.days_offset, 4);
        assert_eq!(overdue.late_fee, dec("20000.0000"));
        assert_eq!(
            overdue.action,
            DunningAction::SuspendService {
                days_overdue: 4,
                late_fee: dec("20000.0000"),
            }
        );
    }

    #[test]
    fn active_promise_to_pay_skips_suspension_until_promised_date_expires() {
        let policy = DunningPolicyConfig {
            reminder_offsets_days: vec![-5, -1, 1],
            grace_period_days: 2,
            late_fee_flat: dec("5000"),
            late_fee_percent: dec("0"),
            circuit_breaker_max_percent: dec("5"),
            circuit_breaker_min_active_base: 20,
        };
        let candidate = DunningCandidate {
            due_date: d(2026, 12, 10),
            unpaid_amount: dec("250000"),
            active_ptp_until: Some(d(2026, 12, 18)),
        };

        // On promised date (2026-12-18), PTP is still active -> skipped
        let on_ptp = evaluate_dunning_candidate(&policy, &candidate, d(2026, 12, 18)).unwrap();
        assert_eq!(
            on_ptp.action,
            DunningAction::SkippedByPromiseToPay {
                promised_until: d(2026, 12, 18),
            }
        );

        // One day after promised date (2026-12-19), PTP expired -> suspend
        let after_ptp = evaluate_dunning_candidate(&policy, &candidate, d(2026, 12, 19)).unwrap();
        assert_eq!(
            after_ptp.action,
            DunningAction::SuspendService {
                days_overdue: 9,
                late_fee: dec("5000.0000"),
            }
        );
    }

    #[test]
    fn circuit_breaker_halts_anomalous_mass_isolation() {
        // 4 out of 100 active = 4% <= 5% -> Allowed
        let ok = evaluate_circuit_breaker(100, 4, dec("5"), 20).unwrap();
        assert_eq!(
            ok,
            CircuitBreakerDecision::Allowed {
                candidate_count: 4,
                active_base: 100,
                ratio_percent: dec("4.0000"),
            }
        );

        // 12 out of 100 active = 12% > 5% -> Tripped
        let tripped = evaluate_circuit_breaker(100, 12, dec("5"), 20).unwrap();
        assert_eq!(
            tripped,
            CircuitBreakerDecision::Tripped {
                candidate_count: 12,
                active_base: 100,
                ratio_percent: dec("12.0000"),
                threshold_percent: dec("5"),
            }
        );

        // Below min_active_base (e.g. 5 active < 20 min) -> Allowed even if 2/5 = 40%
        let small_base = evaluate_circuit_breaker(5, 2, dec("5"), 20).unwrap();
        assert!(matches!(small_base, CircuitBreakerDecision::Allowed { .. }));
    }

    #[test]
    fn late_fee_rejects_negative_inputs() {
        assert!(calculate_late_fee(dec("-1"), dec("0"), dec("0")).is_err());
        assert!(calculate_late_fee(dec("100000"), dec("-500"), dec("0")).is_err());
        assert!(calculate_late_fee(dec("100000"), dec("0"), dec("-1")).is_err());
    }
}
