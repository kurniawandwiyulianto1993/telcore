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

fn haversine_km(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let r = 6371.0_f64;
    let dlat = (lat2 - lat1).to_radians();
    let dlon = (lon2 - lon1).to_radians();
    let a = (dlat / 2.0).sin().powi(2)
        + lat1.to_radians().cos() * lat2.to_radians().cos() * (dlon / 2.0).sin().powi(2);
    let c = 2.0 * a.sqrt().atan2((1.0 - a).sqrt());
    r * c
}

pub fn rank_technicians_for_dispatch(
    target_lat: f64,
    target_lon: f64,
    required_skill: &str,
    candidates: &[TechnicianCandidate],
) -> Result<Vec<DispatchRecommendation>, OpsAdvancedError> {
    if !(-90.0..=90.0).contains(&target_lat) || !(-180.0..=180.0).contains(&target_lon) {
        return Err(OpsAdvancedError::Validation(
            "koordinat GPS target tidak valid".into(),
        ));
    }
    let skill_norm = required_skill.trim().to_ascii_lowercase();
    let mut ranked = Vec::new();
    for tech in candidates {
        if !skill_norm.is_empty()
            && !tech
                .skills
                .iter()
                .any(|s| s.trim().eq_ignore_ascii_case(&skill_norm))
        {
            continue;
        }
        let dist = haversine_km(target_lat, target_lon, tech.latitude, tech.longitude);
        // Higher score is better: start at 100, subtract distance penalty (2 pts/km) and workload penalty (8 pts/WO)
        let dist_tenths = (dist * 10.0).round() as i64;
        let dist_penalty = Decimal::new(dist_tenths, 1) * Decimal::from(2);
        let load_penalty = Decimal::from(tech.active_work_orders.max(0) * 8);
        let score = (Decimal::from(100) - dist_penalty - load_penalty)
            .max(Decimal::ZERO)
            .round_dp(2);

        ranked.push(DispatchRecommendation {
            technician_id: tech.technician_id,
            name: tech.name.clone(),
            distance_km: (dist * 100.0).round() / 100.0,
            active_work_orders: tech.active_work_orders,
            score,
        });
    }

    ranked.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.active_work_orders.cmp(&b.active_work_orders))
    });
    Ok(ranked)
}

pub fn suggest_kb_articles(
    category: &str,
    query_text: &str,
    articles: &[KbArticleCandidate],
    limit: usize,
) -> Vec<KbArticleCandidate> {
    let cat_norm = category.trim().to_ascii_lowercase();
    let tokens: Vec<String> = query_text
        .split(|c: char| !c.is_alphanumeric())
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| s.len() >= 2)
        .collect();

    let mut scored: Vec<(i32, &KbArticleCandidate)> = articles
        .iter()
        .filter_map(|art| {
            let mut score = 0;
            if !cat_norm.is_empty() && art.category.eq_ignore_ascii_case(&cat_norm) {
                score += 10;
            }
            let title_low = art.title.to_ascii_lowercase();
            for tok in &tokens {
                if art.tags.iter().any(|t| t.eq_ignore_ascii_case(tok)) {
                    score += 5;
                }
                if title_low.contains(tok) {
                    score += 3;
                }
            }
            if score > 0 {
                Some((score, art))
            } else {
                None
            }
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.slug.cmp(&b.1.slug)));
    scored
        .into_iter()
        .take(limit.max(1))
        .map(|(_, art)| art.clone())
        .collect()
}

pub fn aggregate_csat_nps(samples: &[CsatNpsSample]) -> Result<CsatNpsAnalytics, OpsAdvancedError> {
    if samples.is_empty() {
        return Ok(CsatNpsAnalytics {
            total_responses: 0,
            avg_csat: Decimal::ZERO,
            promoters: 0,
            passives: 0,
            detractors: 0,
            nps_score: Decimal::ZERO,
        });
    }

    let mut csat_sum: i64 = 0;
    let mut promoters: i64 = 0;
    let mut passives: i64 = 0;
    let mut detractors: i64 = 0;

    for s in samples {
        if !(1..=5).contains(&s.csat_score) {
            return Err(OpsAdvancedError::Validation(
                "csat_score harus berada dalam rentang 1..=5".into(),
            ));
        }
        if !(0..=10).contains(&s.nps_score) {
            return Err(OpsAdvancedError::Validation(
                "nps_score harus berada dalam rentang 0..=10".into(),
            ));
        }
        csat_sum += i64::from(s.csat_score);
        if s.nps_score >= 9 {
            promoters += 1;
        } else if s.nps_score >= 7 {
            passives += 1;
        } else {
            detractors += 1;
        }
    }

    let total = samples.len() as i64;
    let total_dec = Decimal::from(total);
    let avg_csat = (Decimal::from(csat_sum) / total_dec).round_dp(2);
    let nps_score =
        ((Decimal::from(promoters - detractors) * Decimal::from(100)) / total_dec).round_dp(2);

    Ok(CsatNpsAnalytics {
        total_responses: total,
        avg_csat,
        promoters,
        passives,
        detractors,
        nps_score,
    })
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

        let suggested = suggest_kb_articles(
            "incident",
            "ONT pelanggan LOS merah",
            &[kb2, kb1.clone()],
            3,
        );
        assert_eq!(suggested.len(), 1);
        assert_eq!(suggested[0].id, kb1.id);

        let analytics = aggregate_csat_nps(&[
            CsatNpsSample {
                csat_score: 5,
                nps_score: 10,
            },
            CsatNpsSample {
                csat_score: 4,
                nps_score: 9,
            },
            CsatNpsSample {
                csat_score: 3,
                nps_score: 7,
            },
            CsatNpsSample {
                csat_score: 2,
                nps_score: 4,
            },
        ])
        .expect("analytics");
        assert_eq!(analytics.total_responses, 4);
        assert_eq!(analytics.promoters, 2);
        assert_eq!(analytics.passives, 1);
        assert_eq!(analytics.detractors, 1);
        assert_eq!(analytics.nps_score, Decimal::from(25));
        assert_eq!(analytics.avg_csat, Decimal::new(350, 2));
    }
}
