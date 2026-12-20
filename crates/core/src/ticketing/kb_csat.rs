use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub use crate::oss::carrier::OpsAdvancedError;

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
