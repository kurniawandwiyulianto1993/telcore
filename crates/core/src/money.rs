use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};
use std::str::FromStr;
use thiserror::Error;

/// Standard PostgreSQL NUMERIC(18,4) scale.
pub const MONEY_SCALE: u32 = 4;
/// Maximum absolute value representable in NUMERIC(18,4): 99_999_999_999_999.9999.
pub const MAX_MONEY_AMOUNT: &str = "99999999999999.9999";

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
pub enum Currency {
    #[default]
    IDR,
    USD,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum MoneyError {
    #[error("invalid decimal format: {0}")]
    InvalidFormat(String),
    #[error("amount exceeds NUMERIC(18,4) bounds: {0}")]
    OutOfRange(Decimal),
    #[error("currency mismatch: expected {expected:?}, got {actual:?}")]
    CurrencyMismatch {
        expected: Currency,
        actual: Currency,
    },
    #[error("arithmetic overflow")]
    Overflow,
    #[error("invalid tax rate: {0}")]
    InvalidTaxRate(Decimal),
}

/// Exact monetary value aligned with PostgreSQL `NUMERIC(18,4)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Money {
    #[serde(with = "rust_decimal::serde::str")]
    amount: Decimal,
    currency: Currency,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaxRate(#[serde(with = "rust_decimal::serde::str")] Decimal);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaxBreakdown {
    pub dpp: Money,
    pub tax: Money,
    pub total: Money,
}

fn max_money_decimal() -> Decimal {
    // 99_999_999_999_999.9999 == 999_999_999_999_999_999 * 10^-4
    Decimal::new(999_999_999_999_999_999, MONEY_SCALE)
}

fn normalize_scale(amount: Decimal) -> Decimal {
    let rounded =
        amount.round_dp_with_strategy(MONEY_SCALE, RoundingStrategy::MidpointAwayFromZero);
    let mut scaled = rounded;
    if scaled.scale() < MONEY_SCALE {
        let diff = MONEY_SCALE - scaled.scale();
        let factor = 10_i128.pow(diff);
        if let Some(m) = scaled.mantissa().checked_mul(factor) {
            scaled = Decimal::from_i128_with_scale(m, MONEY_SCALE);
        }
    }
    scaled
}

impl Money {
    pub fn new(amount: Decimal, currency: Currency) -> Result<Self, MoneyError> {
        let normalized = normalize_scale(amount);
        let limit = max_money_decimal();
        if normalized.abs() > limit {
            return Err(MoneyError::OutOfRange(normalized));
        }
        Ok(Self {
            amount: normalized,
            currency,
        })
    }

    pub fn idr(amount: Decimal) -> Result<Self, MoneyError> {
        Self::new(amount, Currency::IDR)
    }

    pub fn parse(raw: &str, currency: Currency) -> Result<Self, MoneyError> {
        let dec = Decimal::from_str(raw.trim())
            .map_err(|_| MoneyError::InvalidFormat(raw.to_string()))?;
        Self::new(dec, currency)
    }

    pub fn zero(currency: Currency) -> Self {
        Self {
            amount: Decimal::from_i128_with_scale(0, MONEY_SCALE),
            currency,
        }
    }

    pub fn amount(&self) -> Decimal {
        self.amount
    }

    pub fn currency(&self) -> Currency {
        self.currency
    }

    pub fn checked_add(self, rhs: Self) -> Result<Self, MoneyError> {
        if self.currency != rhs.currency {
            return Err(MoneyError::CurrencyMismatch {
                expected: self.currency,
                actual: rhs.currency,
            });
        }
        let sum = self
            .amount
            .checked_add(rhs.amount)
            .ok_or(MoneyError::Overflow)?;
        Self::new(sum, self.currency)
    }

    pub fn checked_sub(self, rhs: Self) -> Result<Self, MoneyError> {
        if self.currency != rhs.currency {
            return Err(MoneyError::CurrencyMismatch {
                expected: self.currency,
                actual: rhs.currency,
            });
        }
        let diff = self
            .amount
            .checked_sub(rhs.amount)
            .ok_or(MoneyError::Overflow)?;
        Self::new(diff, self.currency)
    }

    pub fn calculate_tax(self, rate: TaxRate) -> Result<TaxBreakdown, MoneyError> {
        let raw_tax = self
            .amount
            .checked_mul(rate.0)
            .ok_or(MoneyError::Overflow)?;
        let tax = Self::new(raw_tax, self.currency)?;
        let total = self.checked_add(tax)?;
        Ok(TaxBreakdown {
            dpp: self,
            tax,
            total,
        })
    }
}

impl TaxRate {
    /// Creates a tax rate from a decimal fraction (e.g. `0.11` for 11% PPN).
    pub fn from_fraction(fraction: Decimal) -> Result<Self, MoneyError> {
        if fraction.is_sign_negative() || fraction > Decimal::ONE {
            return Err(MoneyError::InvalidTaxRate(fraction));
        }
        Ok(Self(fraction))
    }

    pub fn as_decimal(&self) -> Decimal {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn exact_decimal_addition_has_no_floating_point_drift() {
        let a = Money::parse("0.1", Currency::IDR).expect("parse 0.1");
        let b = Money::parse("0.2", Currency::IDR).expect("parse 0.2");
        let sum = a.checked_add(b).expect("sum");
        assert_eq!(sum.amount().to_string(), "0.3000");
        assert_eq!(sum.amount().scale(), MONEY_SCALE);
    }

    #[test]
    fn enforces_numeric_18_4_bounds() {
        let max_valid = Money::parse(MAX_MONEY_AMOUNT, Currency::IDR);
        assert!(max_valid.is_ok());

        let overflow = Money::parse("100000000000000.0000", Currency::IDR);
        assert!(matches!(overflow, Err(MoneyError::OutOfRange(_))));
    }

    #[test]
    fn rejects_currency_mismatch_on_addition_and_subtraction() {
        let idr = Money::parse("100000", Currency::IDR).expect("idr");
        let usd = Money::parse("10", Currency::USD).expect("usd");
        assert!(matches!(
            idr.checked_add(usd),
            Err(MoneyError::CurrencyMismatch { .. })
        ));
        assert!(matches!(
            idr.checked_sub(usd),
            Err(MoneyError::CurrencyMismatch { .. })
        ));
    }

    #[test]
    fn calculates_ppn_11_percent_with_exact_rounding() {
        let dpp = Money::parse("250000", Currency::IDR).expect("dpp");
        let ppn = TaxRate::from_fraction(Decimal::from_str("0.11").expect("0.11")).expect("rate");
        let breakdown = dpp.calculate_tax(ppn).expect("tax");

        assert_eq!(breakdown.dpp.amount().to_string(), "250000.0000");
        assert_eq!(breakdown.tax.amount().to_string(), "27500.0000");
        assert_eq!(breakdown.total.amount().to_string(), "277500.0000");
    }

    #[test]
    fn rejects_negative_or_above_one_tax_rate() {
        assert!(TaxRate::from_fraction(Decimal::from_str("-0.01").expect("neg")).is_err());
        assert!(TaxRate::from_fraction(Decimal::from_str("1.5").expect("high")).is_err());
    }
}
