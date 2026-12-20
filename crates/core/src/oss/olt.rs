use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::str::FromStr;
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
    pub fn parse(raw: &str) -> Result<Self, OltError> {
        match raw
            .trim()
            .to_ascii_lowercase()
            .replace(['-', '_', ' '], "")
            .as_str()
        {
            "zte" => Ok(Self::Zte),
            "cdata" => Ok(Self::CData),
            "huawei" => Ok(Self::Huawei),
            _ => Err(OltError::UnsupportedVendor(raw.trim().to_string())),
        }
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

impl OntOperStatus {
    pub fn parse(raw: &str) -> Self {
        match raw
            .trim()
            .to_ascii_lowercase()
            .replace(['-', ' '], "_")
            .as_str()
        {
            "online" | "working" | "up" => Self::Online,
            "los" | "loss_of_signal" => Self::Los,
            "dying_gasp" | "dyinggasp" => Self::DyingGasp,
            _ => Self::Offline,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Online => "online",
            Self::Los => "los",
            Self::DyingGasp => "dying_gasp",
            Self::Offline => "offline",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OntOpticalHealth {
    Optimal,
    Warning,
    Critical,
    Los,
}

impl OntOpticalHealth {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Optimal => "optimal",
            Self::Warning => "warning",
            Self::Critical => "critical",
            Self::Los => "los",
        }
    }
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
        if self.olt_code.trim().is_empty() {
            return Err(OltError::Validation("olt_code is required".into()));
        }
        if self.pon_slot < 0 || self.pon_port < 0 {
            return Err(OltError::Validation(
                "pon_slot and pon_port must be >= 0".into(),
            ));
        }
        if self.onu_id == 0 || self.onu_id > 128 {
            return Err(OltError::Validation("onu_id must be within 1..=128".into()));
        }
        if self.onu_serial.trim().len() < 8 || self.onu_serial.trim().len() > 32 {
            return Err(OltError::Validation(
                "onu_serial must be 8..=32 characters".into(),
            ));
        }
        if self.vlan_id == 0 || self.vlan_id > 4094 {
            return Err(OltError::Validation(
                "vlan_id must be within 1..=4094".into(),
            ));
        }
        if self.tcont_id == 0 || self.tcont_id > 128 {
            return Err(OltError::Validation(
                "tcont_id must be within 1..=128".into(),
            ));
        }
        if self.gem_port_id == 0 || self.gem_port_id > 4095 {
            return Err(OltError::Validation(
                "gem_port_id must be within 1..=4095".into(),
            ));
        }
        if self.line_profile.trim().is_empty() || self.service_profile.trim().is_empty() {
            return Err(OltError::Validation(
                "line_profile and service_profile are required".into(),
            ));
        }
        Ok(())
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
    oper_status: OntOperStatus,
    rx_power_dbm: Option<Decimal>,
) -> OntOpticalHealth {
    if oper_status != OntOperStatus::Online {
        return OntOpticalHealth::Los;
    }
    let Some(rx) = rx_power_dbm else {
        return OntOpticalHealth::Warning;
    };
    let max_optimal = Decimal::new(-800, 2); // -8.00 dBm
    let min_optimal = Decimal::new(-2500, 2); // -25.00 dBm
    let min_warning = Decimal::new(-2800, 2); // -28.00 dBm

    if rx <= max_optimal && rx >= min_optimal {
        OntOpticalHealth::Optimal
    } else if rx < min_warning {
        OntOpticalHealth::Critical
    } else {
        OntOpticalHealth::Warning
    }
}

fn parse_kv_optical_status(
    onu_serial: &str,
    raw_output: &str,
    now: DateTime<Utc>,
) -> Result<OntOpticalStatus, OltError> {
    let mut oper_status = OntOperStatus::Online;
    let mut rx_power_dbm = None;
    let mut tx_power_dbm = None;
    let mut temperature_c = None;
    let mut voltage_v = None;
    let mut found_any = false;

    for token in raw_output.split_whitespace() {
        let Some((k, v)) = token.split_once('=') else {
            continue;
        };
        found_any = true;
        match k.trim().to_ascii_lowercase().as_str() {
            "status" | "oper_status" | "state" => oper_status = OntOperStatus::parse(v),
            "rx" | "rx_dbm" | "rx_power_dbm" => {
                rx_power_dbm = Decimal::from_str(v.trim()).ok();
            }
            "tx" | "tx_dbm" | "tx_power_dbm" => {
                tx_power_dbm = Decimal::from_str(v.trim()).ok();
            }
            "temp" | "temp_c" | "temperature_c" => {
                temperature_c = Decimal::from_str(v.trim()).ok();
            }
            "volt" | "volt_v" | "voltage_v" => {
                voltage_v = Decimal::from_str(v.trim()).ok();
            }
            _ => {}
        }
    }

    if !found_any {
        return Err(OltError::ParseError(
            "no recognizable key=value optical telemetry fields found".into(),
        ));
    }

    let health = classify_optical_health(oper_status, rx_power_dbm);
    Ok(OntOpticalStatus {
        onu_serial: onu_serial.trim().to_ascii_uppercase(),
        oper_status,
        rx_power_dbm,
        tx_power_dbm,
        temperature_c,
        voltage_v,
        health,
        sampled_at: now,
    })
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
        req: &OntProvisionRequest,
    ) -> Result<OntProvisionCommandPlan, OltError> {
        req.validate()?;
        let sn = req.onu_serial.trim().to_ascii_uppercase();
        let desc = req.description.trim();
        let lp = req.line_profile.trim();
        let sp = req.service_profile.trim();
        Ok(OntProvisionCommandPlan {
            vendor: OltVendor::Zte,
            commands: vec![
                "configure terminal".to_string(),
                format!("interface gpon-olt_1/{}/{}", req.pon_slot, req.pon_port),
                format!("onu {} type ALL sn {}", req.onu_id, sn),
                "exit".to_string(),
                format!(
                    "interface gpon-onu_1/{}/{}:{}",
                    req.pon_slot, req.pon_port, req.onu_id
                ),
                format!("name {}", desc),
                format!("tcont {} profile {}", req.tcont_id, lp),
                format!("gemport {} tcont {}", req.gem_port_id, req.tcont_id),
                format!(
                    "service-port {} vport {} user-vlan {} vlan {}",
                    req.gem_port_id, req.gem_port_id, req.vlan_id, req.vlan_id
                ),
                format!("pon-onu-mng service-profile {}", sp),
                "end".to_string(),
            ],
        })
    }

    fn parse_unconfigured_onts(
        &self,
        raw_output: &str,
        now: DateTime<Utc>,
    ) -> Result<Vec<UnconfiguredOnt>, OltError> {
        let mut out = Vec::new();
        for line in raw_output.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || !trimmed.starts_with("gpon-onu_") {
                continue;
            }
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            if parts.len() < 2 {
                continue;
            }
            let iface = parts[0]
                .strip_prefix("gpon-onu_")
                .unwrap_or_default()
                .split(':')
                .next()
                .unwrap_or_default();
            let segs: Vec<&str> = iface.split('/').collect();
            if segs.len() == 3 {
                let slot = segs[1]
                    .parse::<i16>()
                    .map_err(|e| OltError::ParseError(e.to_string()))?;
                let port = segs[2]
                    .parse::<i16>()
                    .map_err(|e| OltError::ParseError(e.to_string()))?;
                out.push(UnconfiguredOnt {
                    pon_slot: slot,
                    pon_port: port,
                    onu_serial: parts[1].trim().to_ascii_uppercase(),
                    vendor_model: parts.get(2).map(|s| (*s).to_string()),
                    discovered_at: now,
                });
            }
        }
        Ok(out)
    }

    fn parse_optical_status(
        &self,
        onu_serial: &str,
        raw_output: &str,
        now: DateTime<Utc>,
    ) -> Result<OntOpticalStatus, OltError> {
        parse_kv_optical_status(onu_serial, raw_output, now)
    }
}

impl OltVendorAdapter for CDataOltAdapter {
    fn vendor(&self) -> OltVendor {
        OltVendor::CData
    }

    fn build_provision_commands(
        &self,
        req: &OntProvisionRequest,
    ) -> Result<OntProvisionCommandPlan, OltError> {
        req.validate()?;
        let sn = req.onu_serial.trim().to_ascii_uppercase();
        let desc = req.description.trim();
        let lp = req.line_profile.trim();
        let sp = req.service_profile.trim();
        Ok(OntProvisionCommandPlan {
            vendor: OltVendor::CData,
            commands: vec![
                "config".to_string(),
                format!("interface gpon 0/{}", req.pon_slot),
                format!(
                    "ont add {} {} sn-auth {} ont-lineprofile-name {} ont-srvprofile-name {} desc {}",
                    req.pon_port, req.onu_id, sn, lp, sp, desc
                ),
                format!(
                    "ont tcont {} {} tcont-id {} gemport-id {}",
                    req.pon_port, req.onu_id, req.tcont_id, req.gem_port_id
                ),
                "quit".to_string(),
                format!(
                    "service-port vlan {} gpon 0/{}/{} ont {} gemport {} multi-service user-vlan {}",
                    req.vlan_id,
                    req.pon_slot,
                    req.pon_port,
                    req.onu_id,
                    req.gem_port_id,
                    req.vlan_id
                ),
            ],
        })
    }

    fn parse_unconfigured_onts(
        &self,
        raw_output: &str,
        now: DateTime<Utc>,
    ) -> Result<Vec<UnconfiguredOnt>, OltError> {
        let mut out = Vec::new();
        for line in raw_output.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            if parts.len() < 2 {
                continue;
            }
            let segs: Vec<&str> = parts[0].split('/').collect();
            if segs.len() == 3 {
                let slot = segs[1]
                    .parse::<i16>()
                    .map_err(|e| OltError::ParseError(e.to_string()))?;
                let port = segs[2]
                    .parse::<i16>()
                    .map_err(|e| OltError::ParseError(e.to_string()))?;
                out.push(UnconfiguredOnt {
                    pon_slot: slot,
                    pon_port: port,
                    onu_serial: parts[1].trim().to_ascii_uppercase(),
                    vendor_model: parts.get(2).map(|s| (*s).to_string()),
                    discovered_at: now,
                });
            }
        }
        Ok(out)
    }

    fn parse_optical_status(
        &self,
        onu_serial: &str,
        raw_output: &str,
        now: DateTime<Utc>,
    ) -> Result<OntOpticalStatus, OltError> {
        parse_kv_optical_status(onu_serial, raw_output, now)
    }
}

impl OltVendorAdapter for HuaweiOltAdapter {
    fn vendor(&self) -> OltVendor {
        OltVendor::Huawei
    }

    fn build_provision_commands(
        &self,
        req: &OntProvisionRequest,
    ) -> Result<OntProvisionCommandPlan, OltError> {
        req.validate()?;
        let sn = req.onu_serial.trim().to_ascii_uppercase();
        let desc = req.description.trim();
        let lp = req.line_profile.trim();
        let sp = req.service_profile.trim();
        Ok(OntProvisionCommandPlan {
            vendor: OltVendor::Huawei,
            commands: vec![
                "config".to_string(),
                format!("interface gpon 0/{}", req.pon_slot),
                format!(
                    "ont add {} {} sn-auth {} omci ont-lineprofile-name {} ont-srvprofile-name {} desc {}",
                    req.pon_port, req.onu_id, sn, lp, sp, desc
                ),
                format!(
                    "ont port native-vlan {} {} eth 1 vlan {}",
                    req.pon_port, req.onu_id, req.vlan_id
                ),
                "quit".to_string(),
                format!(
                    "service-port vlan {} gpon 0/{}/{} ont {} gemport {} multi-service user-vlan {} tag-transform translate",
                    req.vlan_id,
                    req.pon_slot,
                    req.pon_port,
                    req.onu_id,
                    req.gem_port_id,
                    req.vlan_id
                ),
            ],
        })
    }

    fn parse_unconfigured_onts(
        &self,
        raw_output: &str,
        now: DateTime<Utc>,
    ) -> Result<Vec<UnconfiguredOnt>, OltError> {
        let mut out = Vec::new();
        for line in raw_output.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || !trimmed.contains("F/S/P:") {
                continue;
            }
            let mut fsp: Option<&str> = None;
            let mut sn: Option<&str> = None;
            let mut model: Option<String> = None;
            let tokens: Vec<&str> = trimmed.split_whitespace().collect();
            let mut i = 0;
            while i < tokens.len() {
                match tokens[i] {
                    "F/S/P:" if i + 1 < tokens.len() => {
                        fsp = Some(tokens[i + 1]);
                        i += 2;
                    }
                    "ONT-SN:" if i + 1 < tokens.len() => {
                        sn = Some(tokens[i + 1]);
                        i += 2;
                    }
                    "Model:" if i + 1 < tokens.len() => {
                        model = Some(tokens[i + 1].to_string());
                        i += 2;
                    }
                    _ => i += 1,
                }
            }
            if let (Some(fsp_str), Some(sn_str)) = (fsp, sn) {
                let segs: Vec<&str> = fsp_str.split('/').collect();
                if segs.len() == 3 {
                    let slot = segs[1]
                        .parse::<i16>()
                        .map_err(|e| OltError::ParseError(e.to_string()))?;
                    let port = segs[2]
                        .parse::<i16>()
                        .map_err(|e| OltError::ParseError(e.to_string()))?;
                    out.push(UnconfiguredOnt {
                        pon_slot: slot,
                        pon_port: port,
                        onu_serial: sn_str.trim().to_ascii_uppercase(),
                        vendor_model: model,
                        discovered_at: now,
                    });
                }
            }
        }
        Ok(out)
    }

    fn parse_optical_status(
        &self,
        onu_serial: &str,
        raw_output: &str,
        now: DateTime<Utc>,
    ) -> Result<OntOpticalStatus, OltError> {
        parse_kv_optical_status(onu_serial, raw_output, now)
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
            (
                OltVendor::Huawei,
                "service-port vlan 210 gpon 0/1/3 ont 12 gemport 1",
            ),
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

        let zte_raw =
            "gpon-onu_1/2/5:1   ZTEGC1112223   F670L\ngpon-onu_1/2/6:2   ZTEGC4445556   F609";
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
        assert_eq!(st.rx_power_dbm, Some(Decimal::new(-1945, 2)));
        assert_eq!(st.tx_power_dbm, Some(Decimal::new(215, 2)));
        assert_eq!(st.health, OntOpticalHealth::Optimal);

        assert_eq!(
            classify_optical_health(OntOperStatus::Online, Some(Decimal::new(-2650, 2))),
            OntOpticalHealth::Warning
        );
        assert_eq!(
            classify_optical_health(OntOperStatus::Online, Some(Decimal::new(-3010, 2))),
            OntOpticalHealth::Critical
        );
        assert_eq!(
            classify_optical_health(OntOperStatus::Los, None),
            OntOpticalHealth::Los
        );
    }
}
