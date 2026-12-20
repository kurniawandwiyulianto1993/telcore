use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum OltError {
    #[error("unsupported OLT vendor: {0}")]
    UnsupportedVendor(String),
    #[error("validation error: {0}")]
    Validation(String),
    #[error("failed to parse OLT response: {0}")]
    ParseError(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OltVendor {
    Zte,
    CData,
    Huawei,
}

impl OltVendor {
    pub fn parse(_raw: &str) -> Result<Self, OltError> {
        todo!("parse OLT vendor")
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Zte => "zte",
            Self::CData => "cdata",
            Self::Huawei => "huawei",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OntOperStatus {
    Online,
    Los,
    DyingGasp,
    Offline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OntOpticalHealth {
    Optimal,
    Warning,
    Critical,
    Los,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnconfiguredOnt {
    pub pon_slot: i16,
    pub pon_port: i16,
    pub onu_serial: String,
    pub vendor_model: Option<String>,
    pub discovered_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OntProvisionRequest {
    pub olt_code: String,
    pub vendor: OltVendor,
    pub pon_slot: i16,
    pub pon_port: i16,
    pub onu_id: u16,
    pub onu_serial: String,
    pub vlan_id: u16,
    pub tcont_id: u16,
    pub gem_port_id: u16,
    pub line_profile: String,
    pub service_profile: String,
    pub description: String,
}

impl OntProvisionRequest {
    pub fn validate(&self) -> Result<(), OltError> {
        todo!("validate ONT provision request")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OntProvisionCommandPlan {
    pub vendor: OltVendor,
    pub commands: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OntOpticalStatus {
    pub onu_serial: String,
    pub oper_status: OntOperStatus,
    pub rx_power_dbm: Option<Decimal>,
    pub tx_power_dbm: Option<Decimal>,
    pub temperature_c: Option<Decimal>,
    pub voltage_v: Option<Decimal>,
    pub health: OntOpticalHealth,
    pub sampled_at: DateTime<Utc>,
}

pub fn classify_optical_health(
    _oper_status: OntOperStatus,
    _rx_power_dbm: Option<Decimal>,
) -> OntOpticalHealth {
    todo!("classify optical health")
}

/// Pluggable multi-vendor OLT adapter trait (ZTE, C-Data, Huawei).
pub trait OltVendorAdapter: Send + Sync {
    fn vendor(&self) -> OltVendor;
    fn build_provision_commands(
        &self,
        req: &OntProvisionRequest,
    ) -> Result<OntProvisionCommandPlan, OltError>;
    fn parse_unconfigured_onts(
        &self,
        raw_output: &str,
        now: DateTime<Utc>,
    ) -> Result<Vec<UnconfiguredOnt>, OltError>;
    fn parse_optical_status(
        &self,
        onu_serial: &str,
        raw_output: &str,
        now: DateTime<Utc>,
    ) -> Result<OntOpticalStatus, OltError>;
}

pub struct ZteOltAdapter;
pub struct CDataOltAdapter;
pub struct HuaweiOltAdapter;

impl OltVendorAdapter for ZteOltAdapter {
    fn vendor(&self) -> OltVendor {
        OltVendor::Zte
    }

    fn build_provision_commands(
        &self,
        _req: &OntProvisionRequest,
    ) -> Result<OntProvisionCommandPlan, OltError> {
        todo!("ZTE commands")
    }

    fn parse_unconfigured_onts(
        &self,
        _raw_output: &str,
        _now: DateTime<Utc>,
    ) -> Result<Vec<UnconfiguredOnt>, OltError> {
        todo!("ZTE unconfigured")
    }

    fn parse_optical_status(
        &self,
        _onu_serial: &str,
        _raw_output: &str,
        _now: DateTime<Utc>,
    ) -> Result<OntOpticalStatus, OltError> {
        todo!("ZTE optical")
    }
}

impl OltVendorAdapter for CDataOltAdapter {
    fn vendor(&self) -> OltVendor {
        OltVendor::CData
    }

    fn build_provision_commands(
        &self,
        _req: &OntProvisionRequest,
    ) -> Result<OntProvisionCommandPlan, OltError> {
        todo!("C-Data commands")
    }

    fn parse_unconfigured_onts(
        &self,
        _raw_output: &str,
        _now: DateTime<Utc>,
    ) -> Result<Vec<UnconfiguredOnt>, OltError> {
        todo!("C-Data unconfigured")
    }

    fn parse_optical_status(
        &self,
        _onu_serial: &str,
        _raw_output: &str,
        _now: DateTime<Utc>,
    ) -> Result<OntOpticalStatus, OltError> {
        todo!("C-Data optical")
    }
}

impl OltVendorAdapter for HuaweiOltAdapter {
    fn vendor(&self) -> OltVendor {
        OltVendor::Huawei
    }

    fn build_provision_commands(
        &self,
        _req: &OntProvisionRequest,
    ) -> Result<OntProvisionCommandPlan, OltError> {
        todo!("Huawei commands")
    }

    fn parse_unconfigured_onts(
        &self,
        _raw_output: &str,
        _now: DateTime<Utc>,
    ) -> Result<Vec<UnconfiguredOnt>, OltError> {
        todo!("Huawei unconfigured")
    }

    fn parse_optical_status(
        &self,
        _onu_serial: &str,
        _raw_output: &str,
        _now: DateTime<Utc>,
    ) -> Result<OntOpticalStatus, OltError> {
        todo!("Huawei optical")
    }
}

pub fn adapter_for_vendor(vendor: OltVendor) -> Box<dyn OltVendorAdapter> {
    match vendor {
        OltVendor::Zte => Box::new(ZteOltAdapter),
        OltVendor::CData => Box::new(CDataOltAdapter),
        OltVendor::Huawei => Box::new(HuaweiOltAdapter),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    fn sample_req(vendor: OltVendor) -> OntProvisionRequest {
        OntProvisionRequest {
            olt_code: "OLT-JKT-01".into(),
            vendor,
            pon_slot: 1,
            pon_port: 3,
            onu_id: 12,
            onu_serial: "ZTEGC8A12345".into(),
            vlan_id: 210,
            tcont_id: 1,
            gem_port_id: 1,
            line_profile: "LP-100M".into(),
            service_profile: "SP-FTTH-RES".into(),
            description: "SUB-001-Budi".into(),
        }
    }

    #[test]
    fn vendor_parser_handles_zte_cdata_huawei_and_rejects_unknown() {
        assert_eq!(OltVendor::parse("ZTE").unwrap(), OltVendor::Zte);
        assert_eq!(OltVendor::parse("C-Data").unwrap(), OltVendor::CData);
        assert_eq!(OltVendor::parse("cdata").unwrap(), OltVendor::CData);
        assert_eq!(OltVendor::parse("Huawei").unwrap(), OltVendor::Huawei);
        assert!(matches!(
            OltVendor::parse("MikroTik"),
            Err(OltError::UnsupportedVendor(_))
        ));
    }

    #[test]
    fn pluggable_adapters_build_vendor_specific_vlan_tcont_gem_and_profile_commands() {
        for (vendor, expected_snippet) in [
            (OltVendor::Zte, "interface gpon-olt_1/1/3"),
            (OltVendor::CData, "ont add 3 12 sn-auth ZTEGC8A12345"),
            (OltVendor::Huawei, "service-port vlan 210 gpon 0/1/3 ont 12 gemport 1"),
        ] {
            let adapter = adapter_for_vendor(vendor);
            let plan = adapter
                .build_provision_commands(&sample_req(vendor))
                .expect("plan");
            assert_eq!(plan.vendor, vendor);
            let joined = plan.commands.join("\n");
            assert!(
                joined.contains(expected_snippet),
                "vendor {:?} missing `{expected_snippet}` in:\n{joined}",
                vendor
            );
            assert!(joined.contains("210"), "VLAN 210 missing");
        }

        // Invalid VLAN (> 4094) must fail validation
        let mut bad = sample_req(OltVendor::Zte);
        bad.vlan_id = 4095;
        assert!(matches!(
            adapter_for_vendor(OltVendor::Zte).build_provision_commands(&bad),
            Err(OltError::Validation(_))
        ));
    }

    #[test]
    fn adapters_parse_unconfigured_ont_discovery_for_zte_cdata_and_huawei() {
        let now = Utc::now();

        let zte_raw = "gpon-onu_1/2/5:1   ZTEGC1112223   F670L\ngpon-onu_1/2/6:2   ZTEGC4445556   F609";
        let zte_list = adapter_for_vendor(OltVendor::Zte)
            .parse_unconfigured_onts(zte_raw, now)
            .expect("zte");
        assert_eq!(zte_list.len(), 2);
        assert_eq!(zte_list[0].pon_slot, 2);
        assert_eq!(zte_list[0].pon_port, 5);
        assert_eq!(zte_list[0].onu_serial, "ZTEGC1112223");

        let cdata_raw = "0/1/4  CDAT99887766  FD511G";
        let cdata_list = adapter_for_vendor(OltVendor::CData)
            .parse_unconfigured_onts(cdata_raw, now)
            .expect("cdata");
        assert_eq!(cdata_list.len(), 1);
        assert_eq!(cdata_list[0].pon_slot, 1);
        assert_eq!(cdata_list[0].pon_port, 4);
        assert_eq!(cdata_list[0].onu_serial, "CDAT99887766");

        let huawei_raw = "F/S/P: 0/3/7  ONT-SN: HWTCABCD1234  Model: HG8245H5";
        let huawei_list = adapter_for_vendor(OltVendor::Huawei)
            .parse_unconfigured_onts(huawei_raw, now)
            .expect("huawei");
        assert_eq!(huawei_list.len(), 1);
        assert_eq!(huawei_list[0].pon_slot, 3);
        assert_eq!(huawei_list[0].pon_port, 7);
        assert_eq!(huawei_list[0].onu_serial, "HWTCABCD1234");
    }

    #[test]
    fn optical_status_parser_and_health_classifier_handle_optimal_warning_critical_and_los() {
        let now = Utc::now();
        let raw = "status=online rx_dbm=-19.45 tx_dbm=2.15 temp_c=42.5 volt_v=3.31";
        let st = adapter_for_vendor(OltVendor::Huawei)
            .parse_optical_status("HWTCABCD1234", raw, now)
            .expect("optical");
        assert_eq!(st.oper_status, OntOperStatus::Online);
        assert_eq!(st.rx_power_dbm, Some(dec!(-19.45)));
        assert_eq!(st.tx_power_dbm, Some(dec!(2.15)));
        assert_eq!(st.health, OntOpticalHealth::Optimal);

        assert_eq!(
            classify_optical_health(OntOperStatus::Online, Some(dec!(-26.50))),
            OntOpticalHealth::Warning
        );
        assert_eq!(
            classify_optical_health(OntOperStatus::Online, Some(dec!(-30.10))),
            OntOpticalHealth::Critical
        );
        assert_eq!(
            classify_optical_health(OntOperStatus::Los, None),
            OntOpticalHealth::Los
        );
    }
}
