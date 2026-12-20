use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub use crate::oss::carrier::OpsAdvancedError;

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
