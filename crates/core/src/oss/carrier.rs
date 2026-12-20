use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum OpsAdvancedError {
    #[error("validation error: {0}")]
    Validation(String),
}

pub fn validate_asn(asn: u32) -> Result<u32, OpsAdvancedError> {
    if asn == 0 || asn == u32::MAX {
        return Err(OpsAdvancedError::Validation(
            "ASN harus bernilai 1..=4294967294".into(),
        ));
    }
    Ok(asn)
}

pub fn validate_vlan_id(vlan_id: i32) -> Result<i32, OpsAdvancedError> {
    if !(1..=4094).contains(&vlan_id) {
        return Err(OpsAdvancedError::Validation(
            "VLAN ID harus berada dalam rentang 1..=4094".into(),
        ));
    }
    Ok(vlan_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carrier_asn_and_vlan_validation_rules() {
        assert_eq!(validate_asn(65001).expect("asn"), 65001);
        assert_eq!(validate_asn(138_000).expect("32-bit asn"), 138_000);
        assert!(validate_asn(0).is_err());

        assert_eq!(validate_vlan_id(100).expect("vlan"), 100);
        assert_eq!(validate_vlan_id(4094).expect("vlan max"), 4094);
        assert!(validate_vlan_id(0).is_err());
        assert!(validate_vlan_id(4095).is_err());
    }
}
