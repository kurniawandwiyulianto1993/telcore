use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlaTier {
    BestEffort,
    Bronze,
    Silver,
    Gold,
    Platinum,
}

impl SlaTier {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::BestEffort => "best_effort",
            Self::Bronze => "bronze",
            Self::Silver => "silver",
            Self::Gold => "gold",
            Self::Platinum => "platinum",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, CatalogError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "best_effort" => Ok(Self::BestEffort),
            "bronze" => Ok(Self::Bronze),
            "silver" => Ok(Self::Silver),
            "gold" => Ok(Self::Gold),
            "platinum" => Ok(Self::Platinum),
            _ => Err(CatalogError::InvalidSlaTier(raw.to_string())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AddonKind {
    StaticPublicIp,
    ExtraRouterCpe,
    ManagedWifi,
    Other,
}

impl AddonKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::StaticPublicIp => "static_public_ip",
            Self::ExtraRouterCpe => "extra_router_cpe",
            Self::ManagedWifi => "managed_wifi",
            Self::Other => "other",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, CatalogError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "static_public_ip" => Ok(Self::StaticPublicIp),
            "extra_router_cpe" => Ok(Self::ExtraRouterCpe),
            "managed_wifi" => Ok(Self::ManagedWifi),
            "other" => Ok(Self::Other),
            _ => Err(CatalogError::InvalidAddonKind(raw.to_string())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionStatus {
    Draft,
    Survey,
    PendingInstall,
    Provisioning,
    Active,
    Suspended,
    Terminated,
}

impl SubscriptionStatus {
    pub const ALL: [Self; 7] = [
        Self::Draft,
        Self::Survey,
        Self::PendingInstall,
        Self::Provisioning,
        Self::Active,
        Self::Suspended,
        Self::Terminated,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Survey => "survey",
            Self::PendingInstall => "pending_install",
            Self::Provisioning => "provisioning",
            Self::Active => "active",
            Self::Suspended => "suspended",
            Self::Terminated => "terminated",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, CatalogError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "draft" => Ok(Self::Draft),
            "survey" => Ok(Self::Survey),
            "pending_install" => Ok(Self::PendingInstall),
            "provisioning" => Ok(Self::Provisioning),
            "active" => Ok(Self::Active),
            "suspended" => Ok(Self::Suspended),
            "terminated" => Ok(Self::Terminated),
            _ => Err(CatalogError::InvalidSubscriptionStatus(raw.to_string())),
        }
    }

    pub fn can_transition_to(&self, next: Self) -> bool {
        use SubscriptionStatus::*;
        matches!(
            (self, next),
            (Draft, Survey | Terminated)
                | (Survey, PendingInstall | Terminated)
                | (PendingInstall, Provisioning | Active | Terminated)
                | (Provisioning, Active | Terminated)
                | (Active, Suspended | Terminated)
                | (Suspended, Active | Terminated)
        )
    }

    pub fn transition(self, next: Self) -> Result<Self, CatalogError> {
        if self.can_transition_to(next) {
            Ok(next)
        } else {
            Err(CatalogError::IllegalTransition {
                from: self.as_str(),
                to: next.as_str(),
            })
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CatalogError {
    #[error("code must be 3..=32 ASCII alphanumeric/hyphen characters")]
    InvalidCode,
    #[error("invalid SLA tier: {0}")]
    InvalidSlaTier(String),
    #[error("invalid add-on kind: {0}")]
    InvalidAddonKind(String),
    #[error("invalid subscription status: {0}")]
    InvalidSubscriptionStatus(String),
    #[error("bandwidth speeds (download_mbps, upload_mbps) must be positive")]
    InvalidBandwidth,
    #[error("monetary amounts (otc_amount, mrc_amount, discount_amount) must be non-negative")]
    NegativeAmount,
    #[error("fup_gb must be positive when specified")]
    InvalidFup,
    #[error("field '{0}' must not be empty")]
    EmptyField(&'static str),
    #[error("illegal subscription status transition from '{from}' to '{to}'")]
    IllegalTransition {
        from: &'static str,
        to: &'static str,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CatalogCode(String);

impl CatalogCode {
    pub fn parse(raw: &str) -> Result<Self, CatalogError> {
        let normalized = raw.trim().to_ascii_uppercase();
        if !(3..=32).contains(&normalized.len())
            || !normalized
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            return Err(CatalogError::InvalidCode);
        }
        Ok(Self(normalized))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

pub fn validate_package_spec(
    download_mbps: i32,
    upload_mbps: i32,
    fup_gb: Option<i32>,
    otc_amount: Decimal,
    mrc_amount: Decimal,
    radius_profile: &str,
) -> Result<(), CatalogError> {
    if download_mbps <= 0 || upload_mbps <= 0 {
        return Err(CatalogError::InvalidBandwidth);
    }
    if let Some(fup) = fup_gb {
        if fup <= 0 {
            return Err(CatalogError::InvalidFup);
        }
    }
    if otc_amount.is_sign_negative() || mrc_amount.is_sign_negative() {
        return Err(CatalogError::NegativeAmount);
    }
    if radius_profile.trim().is_empty() {
        return Err(CatalogError::EmptyField("radius_profile"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn exhaustive_subscription_state_machine_transition_matrix() {
        use SubscriptionStatus::*;

        let expected_legal = [
            (Draft, Survey),
            (Draft, Terminated),
            (Survey, PendingInstall),
            (Survey, Terminated),
            (PendingInstall, Provisioning),
            (PendingInstall, Active),
            (PendingInstall, Terminated),
            (Provisioning, Active),
            (Provisioning, Terminated),
            (Active, Suspended),
            (Active, Terminated),
            (Suspended, Active),
            (Suspended, Terminated),
        ];

        for from in SubscriptionStatus::ALL {
            for to in SubscriptionStatus::ALL {
                let should_allow = expected_legal.contains(&(from, to));
                assert_eq!(
                    from.can_transition_to(to),
                    should_allow,
                    "unexpected transition allowance for {from:?} -> {to:?}"
                );
                let res = from.transition(to);
                if should_allow {
                    assert_eq!(res, Ok(to));
                } else {
                    assert_eq!(
                        res,
                        Err(CatalogError::IllegalTransition {
                            from: from.as_str(),
                            to: to.as_str(),
                        })
                    );
                }
            }
        }
    }

    #[test]
    fn package_spec_validates_bandwidth_fup_decimal_pricing_and_radius_profile() {
        let otc = Decimal::from_str("250000.0000").expect("dec");
        let mrc = Decimal::from_str("350000.0000").expect("dec");

        assert!(validate_package_spec(100, 50, Some(1000), otc, mrc, "pppoe-100m").is_ok());
        assert!(matches!(
            validate_package_spec(0, 50, None, otc, mrc, "pppoe-100m"),
            Err(CatalogError::InvalidBandwidth)
        ));
        assert!(matches!(
            validate_package_spec(100, 50, Some(0), otc, mrc, "pppoe-100m"),
            Err(CatalogError::InvalidFup)
        ));
        assert!(matches!(
            validate_package_spec(100, 50, None, Decimal::from(-1), mrc, "pppoe-100m"),
            Err(CatalogError::NegativeAmount)
        ));
        assert!(matches!(
            validate_package_spec(100, 50, None, otc, mrc, "   "),
            Err(CatalogError::EmptyField("radius_profile"))
        ));
    }
}
