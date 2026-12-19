use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CustomerType {
    Residential,
    Corporate,
}

impl CustomerType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Residential => "residential",
            Self::Corporate => "corporate",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, CustomerValidationError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "residential" => Ok(Self::Residential),
            "corporate" => Ok(Self::Corporate),
            _ => Err(CustomerValidationError::InvalidCustomerType(raw.to_string())),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactPerson {
    pub name: String,
    pub email: Option<String>,
    pub phone: String,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CustomerValidationError {
    #[error("invalid customer type: {0}")]
    InvalidCustomerType(String),
    #[error("customer code must be 3..=32 ASCII alphanumeric/hyphen characters")]
    InvalidCustomerCode,
    #[error("NIK must consist of exactly 16 digits")]
    InvalidNik,
    #[error("NPWP must consist of 15 or 16 digits")]
    InvalidNpwp,
    #[error("residential customer requires a valid NIK")]
    ResidentialRequiresNik,
    #[error("residential customer must not specify company_name")]
    ResidentialForbidsCompanyName,
    #[error("corporate customer requires company_name and a valid NPWP")]
    CorporateRequiresCompanyAndNpwp,
    #[error("invalid document storage key")]
    InvalidStorageKey,
    #[error("field '{0}' must not be empty")]
    EmptyField(&'static str),
}

/// Validated 16-digit Indonesian NIK (Nomor Induk Kependudukan).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Nik(String);

impl Nik {
    pub fn parse(_raw: &str) -> Result<Self, CustomerValidationError> {
        todo!("implement Nik::parse (16 digits)")
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Validated 15-digit (legacy) or 16-digit (NIK-integrated) Indonesian NPWP.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Npwp(String);

impl Npwp {
    pub fn parse(_raw: &str) -> Result<Self, CustomerValidationError> {
        todo!("implement Npwp::parse (15 or 16 digits after stripping dots/hyphens)")
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Normalized uppercase customer code (e.g. `CUST-2026-0001`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CustomerCode(String);

impl CustomerCode {
    pub fn parse(_raw: &str) -> Result<Self, CustomerValidationError> {
        todo!("implement CustomerCode::parse")
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedCustomerIdentity {
    pub customer_type: CustomerType,
    pub company_name: Option<String>,
    pub nik: Option<Nik>,
    pub npwp: Option<Npwp>,
}

/// Enforces profile consistency between residential and corporate customers.
pub fn validate_customer_identity(
    _customer_type: CustomerType,
    _company_name: Option<&str>,
    _raw_nik: Option<&str>,
    _raw_npwp: Option<&str>,
) -> Result<ValidatedCustomerIdentity, CustomerValidationError> {
    todo!("implement validate_customer_identity")
}

/// Validates an Object Storage key (non-empty, no path traversal `..` or leading `/`).
pub fn validate_storage_key(_raw: &str) -> Result<String, CustomerValidationError> {
    todo!("implement validate_storage_key")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nik_validates_16_digits_and_strips_separators() {
        let nik = Nik::parse("1271-0123-4567-8901").expect("valid nik");
        assert_eq!(nik.as_str(), "1271012345678901");
        assert!(matches!(
            Nik::parse("12345"),
            Err(CustomerValidationError::InvalidNik)
        ));
        assert!(matches!(
            Nik::parse("127101234567890A"),
            Err(CustomerValidationError::InvalidNik)
        ));
    }

    #[test]
    fn npwp_validates_15_and_16_digit_formats() {
        let legacy = Npwp::parse("01.234.567.8-901.000").expect("15-digit npwp");
        assert_eq!(legacy.as_str(), "012345678901000");

        let nik_npwp = Npwp::parse("1271012345678901").expect("16-digit npwp");
        assert_eq!(nik_npwp.as_str(), "1271012345678901");

        assert!(matches!(
            Npwp::parse("12.345"),
            Err(CustomerValidationError::InvalidNpwp)
        ));
    }

    #[test]
    fn residential_vs_corporate_identity_rules_are_consistent() {
        // Residential requires NIK and forbids company_name
        assert!(matches!(
            validate_customer_identity(CustomerType::Residential, None, None, None),
            Err(CustomerValidationError::ResidentialRequiresNik)
        ));
        assert!(matches!(
            validate_customer_identity(
                CustomerType::Residential,
                Some("PT Salah"),
                Some("1271012345678901"),
                None
            ),
            Err(CustomerValidationError::ResidentialForbidsCompanyName)
        ));
        let res_ok = validate_customer_identity(
            CustomerType::Residential,
            None,
            Some("1271012345678901"),
            None,
        )
        .expect("valid residential");
        assert_eq!(res_ok.nik.as_ref().map(Nik::as_str), Some("1271012345678901"));

        // Corporate requires company_name AND NPWP
        assert!(matches!(
            validate_customer_identity(CustomerType::Corporate, Some("PT Telcore"), None, None),
            Err(CustomerValidationError::CorporateRequiresCompanyAndNpwp)
        ));
        assert!(matches!(
            validate_customer_identity(
                CustomerType::Corporate,
                None,
                None,
                Some("01.234.567.8-901.000")
            ),
            Err(CustomerValidationError::CorporateRequiresCompanyAndNpwp)
        ));
        let corp_ok = validate_customer_identity(
            CustomerType::Corporate,
            Some("PT Telcore Nusantara"),
            None,
            Some("01.234.567.8-901.000"),
        )
        .expect("valid corporate");
        assert_eq!(corp_ok.company_name.as_deref(), Some("PT Telcore Nusantara"));
        assert_eq!(corp_ok.npwp.as_ref().map(Npwp::as_str), Some("012345678901000"));
    }

    #[test]
    fn storage_key_rejects_traversal_and_blank() {
        assert_eq!(
            validate_storage_key("customers/2026/ktp-001.pdf").expect("valid key"),
            "customers/2026/ktp-001.pdf"
        );
        assert!(validate_storage_key("../secret/key").is_err());
        assert!(validate_storage_key("/etc/passwd").is_err());
        assert!(validate_storage_key("   ").is_err());
    }
}
