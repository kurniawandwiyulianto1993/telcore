use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum OpsAdvancedError {
    #[error("validation error: {0}")]
    Validation(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TechnicianCandidate {
    pub technician_id: Uuid,
    pub name: String,
    pub latitude: f64,
    pub longitude: f64,
    pub skills: Vec<String>,
    pub active_work_orders: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DispatchRecommendation {
    pub technician_id: Uuid,
    pub name: String,
    pub distance_km: f64,
    pub active_work_orders: i32,
    pub score: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KbArticleCandidate {
    pub id: Uuid,
    pub slug: String,
    pub title: String,
    pub category: String,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CsatNpsSample {
    pub csat_score: i32,
    pub nps_score: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CsatNpsAnalytics {
    pub total_responses: i64,
    pub avg_csat: Decimal,
    pub promoters: i64,
    pub passives: i64,
    pub detractors: i64,
    pub nps_score: Decimal,
}

pub fn validate_asn(_asn: u32) -> Result<u32, OpsAdvancedError> {
    Err(OpsAdvancedError::Validation("not implemented".into()))
}

pub fn validate_vlan_id(_vlan_id: i32) -> Result<i32, OpsAdvancedError> {
    Err(OpsAdvancedError::Validation("not implemented".into()))
}

pub fn rank_technicians_for_dispatch(
    _target_lat: f64,
    _target_lon: f64,
    _required_skill: &str,
    _candidates: &[TechnicianCandidate],
) -> Result<Vec<DispatchRecommendation>, OpsAdvancedError> {
    Err(OpsAdvancedError::Validation("not implemented".into()))
}

pub fn suggest_kb_articles(
    _category: &str,
    _query_text: &str,
    _articles: &[KbArticleCandidate],
    _limit: usize,
) -> Vec<KbArticleCandidate> {
    Vec::new()
}

pub fn aggregate_csat_nps(
    _samples: &[CsatNpsSample],
) -> Result<CsatNpsAnalytics, OpsAdvancedError> {
    Err(OpsAdvancedError::Validation("not implemented".into()))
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

    #[test]
    fn auto_dispatch_ranks_by_skillset_proximity_and_workload() {
        let t_near_busy = TechnicianCandidate {
            technician_id: Uuid::new_v4(),
            name: "Near Busy".into(),
            latitude: 3.5952,
            longitude: 98.6722,
            skills: vec!["ftth".into(), "splicing".into()],
            active_work_orders: 6,
        };
        let t_near_idle = TechnicianCandidate {
            technician_id: Uuid::new_v4(),
            name: "Near Idle".into(),
            latitude: 3.5960,
            longitude: 98.6730,
            skills: vec!["ftth".into(), "splicing".into()],
            active_work_orders: 1,
        };
        let t_wrong_skill = TechnicianCandidate {
            technician_id: Uuid::new_v4(),
            name: "Wrong Skill".into(),
            latitude: 3.5952,
            longitude: 98.6722,
            skills: vec!["billing".into()],
            active_work_orders: 0,
        };

        let ranked = rank_technicians_for_dispatch(
            3.5952,
            98.6722,
            "splicing",
            &[t_near_busy, t_near_idle.clone(), t_wrong_skill],
        )
        .expect("ranked");

        assert_eq!(ranked.len(), 2);
        assert_eq!(ranked[0].technician_id, t_near_idle.technician_id);
    }

    #[test]
    fn kb_suggestions_and_csat_nps_analytics() {
        let kb1 = KbArticleCandidate {
            id: Uuid::new_v4(),
            slug: "los-merah-ont".into(),
            title: "Runbook Penanganan LOS Merah ONT".into(),
            category: "incident".into(),
            tags: vec!["los".into(), "ont".into(), "fiber".into()],
        };
        let kb2 = KbArticleCandidate {
            id: Uuid::new_v4(),
            slug: "upgrade-paket".into(),
            title: "Panduan Upgrade Bandwidth".into(),
            category: "service_request".into(),
            tags: vec!["upgrade".into()],
        };

        let suggested = suggest_kb_articles("incident", "ONT pelanggan LOS merah", &[kb2, kb1.clone()], 3);
        assert_eq!(suggested.len(), 1);
        assert_eq!(suggested[0].id, kb1.id);

        let analytics = aggregate_csat_nps(&[
            CsatNpsSample { csat_score: 5, nps_score: 10 }, // promoter
            CsatNpsSample { csat_score: 4, nps_score: 9 },  // promoter
            CsatNpsSample { csat_score: 3, nps_score: 7 },  // passive
            CsatNpsSample { csat_score: 2, nps_score: 4 },  // detractor
        ])
        .expect("analytics");
        assert_eq!(analytics.total_responses, 4);
        assert_eq!(analytics.promoters, 2);
        assert_eq!(analytics.passives, 1);
        assert_eq!(analytics.detractors, 1);
        // (2 - 1) / 4 * 100 = 25.00
        assert_eq!(analytics.nps_score, Decimal::from(25));
        // (5 + 4 + 3 + 2) / 4 = 3.50
        assert_eq!(analytics.avg_csat, Decimal::new(350, 2));
    }
}
