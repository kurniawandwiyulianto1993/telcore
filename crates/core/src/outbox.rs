use chrono::Duration;

/// Deterministic exponential backoff policy for transactional outbox publishing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutboxRetryPolicy {
    pub base_delay_seconds: i64,
    pub max_delay_seconds: i64,
    pub max_attempts: i32,
}

impl Default for OutboxRetryPolicy {
    fn default() -> Self {
        Self {
            base_delay_seconds: 5,
            max_delay_seconds: 300,
            max_attempts: 5,
        }
    }
}

impl OutboxRetryPolicy {
    /// Computes exponential backoff delay for the given 1-based attempt number:
    /// `base_delay_seconds * 2^(attempt - 1)` clamped to `max_delay_seconds`.
    pub fn backoff_delay(&self, _attempt: i32) -> Duration {
        todo!("implement OutboxRetryPolicy::backoff_delay")
    }

    /// Returns `true` when `attempt_count` has reached or exceeded `max_attempts`.
    pub fn should_dead_letter(&self, _attempt_count: i32, _max_attempts: i32) -> bool {
        todo!("implement OutboxRetryPolicy::should_dead_letter")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exponential_backoff_doubles_and_caps_at_max_delay() {
        let policy = OutboxRetryPolicy {
            base_delay_seconds: 5,
            max_delay_seconds: 30,
            max_attempts: 4,
        };

        assert_eq!(policy.backoff_delay(1), Duration::seconds(5));
        assert_eq!(policy.backoff_delay(2), Duration::seconds(10));
        assert_eq!(policy.backoff_delay(3), Duration::seconds(20));
        assert_eq!(policy.backoff_delay(4), Duration::seconds(30));
        assert_eq!(policy.backoff_delay(10), Duration::seconds(30));
    }

    #[test]
    fn dead_letter_triggers_when_attempts_reach_max() {
        let policy = OutboxRetryPolicy::default();
        assert!(!policy.should_dead_letter(1, 3));
        assert!(!policy.should_dead_letter(2, 3));
        assert!(policy.should_dead_letter(3, 3));
        assert!(policy.should_dead_letter(4, 3));
    }
}
