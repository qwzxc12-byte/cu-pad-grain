//! 묶음 검사: 내용이 같은 파일, 화소 크기 차이, CASE 섞임.
//!
//! 모든 결과는 입력 순서(번호)로 정렬해 돌려준다. 올린 순서가 바뀌면 번호도 바뀌지만, 같은 번호에 같은
//! 이미지가 있으면 결과는 같다. 묶음 단위 값(중앙값 등)은 입력 순서와 상관없다.

use std::collections::BTreeMap;

use pg_base::text::format_sig;

use crate::decide::Case;

/// 내용이 같은 파일들.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateGroup {
    /// 내용 지문(SHA-256 16진).
    pub fingerprint: String,
    /// 같은 내용인 항목의 번호(입력 순서, 오름차순). 둘 이상이다.
    pub indices: Vec<usize>,
    /// 화면에 보일 경고.
    pub message: String,
}

/// 내용 지문이 같은 항목을 찾는다. `items`는 (화면에 보일 이름, 지문)이다.
///
/// 결과는 각 무리의 첫 번호 순서다. 지문은 대소문자를 가리지 않는다.
pub fn find_duplicates(items: &[(&str, &str)]) -> Vec<DuplicateGroup> {
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, (_, fingerprint)) in items.iter().enumerate() {
        let key = fingerprint.trim().to_ascii_lowercase();
        if key.is_empty() {
            continue;
        }
        groups.entry(key).or_default().push(i);
    }
    let mut out: Vec<DuplicateGroup> = groups
        .into_iter()
        .filter(|(_, v)| v.len() > 1)
        .map(|(fingerprint, indices)| {
            let names: Vec<&str> = indices.iter().filter_map(|&i| items.get(i).map(|x| x.0)).collect();
            let message = format!(
                "내용이 같은 파일이 {}번 올라왔습니다: {}. 같은 die를 두 번 세지 않도록 하나만 남겨 주세요.",
                indices.len(),
                names.join(", ")
            );
            DuplicateGroup {
                fingerprint,
                indices,
                message,
            }
        })
        .collect();
    out.sort_by_key(|g| g.indices.first().copied().unwrap_or(usize::MAX));
    out
}

/// 화소 크기 비교의 한 항목.
#[derive(Debug, Clone, PartialEq)]
pub struct PixelSizeFlag {
    /// 항목 번호(입력 순서).
    pub index: usize,
    /// 화소 크기(nm/px). 없으면 `None`(비교하지 않음).
    pub px_nm: Option<f64>,
    /// 묶음 중앙값 대비 상대 차이(|값 − 중앙값| ÷ 중앙값).
    pub vs_median: Option<f64>,
    /// 합격 설정의 화소 크기 대비 상대 차이.
    pub vs_accepted: Option<f64>,
    /// 기준과 정한 비율 이상 다른지("배율 다름" 표시).
    pub flagged: bool,
    /// 표시 이유(표시되지 않았으면 `None`).
    pub message: Option<String>,
}

/// 화소 크기 비교 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct PixelSizeCheck {
    /// 값이 있는 항목의 화소 크기 중앙값(nm/px). 값이 하나도 없으면 `None`.
    pub median_nm: Option<f64>,
    /// 합격 설정의 화소 크기(nm/px).
    pub accepted_nm: Option<f64>,
    /// 쓴 비율.
    pub ratio: f64,
    /// 항목별 결과(입력 순서).
    pub items: Vec<PixelSizeFlag>,
    /// 표시된 항목 수.
    pub flagged_count: usize,
}

fn median(values: &mut [f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let n = values.len();
    let mid = n / 2;
    Some(if n % 2 == 1 {
        values[mid]
    } else {
        (values[mid - 1] + values[mid]) / 2.0
    })
}

/// 십진 표기(예: 5%)를 실수로 옮길 때의 오차를 흡수하는 여유.
const RATIO_SLACK: f64 = 1e-12;

fn relative(value: f64, reference: f64) -> f64 {
    (value - reference).abs() / reference
}

/// 같은 비교 묶음의 화소 크기를 견준다.
///
/// 기준은 묶음 화소 크기의 중앙값과, 주어졌다면 합격 설정의 화소 크기다. 어느 기준과든 상대 차이가
/// `ratio` 이상이면 표시한다. 보통 가로 화소 크기(`px_w_nm`, 세로 보정 전)를 넣는다.
/// 유한한 양수가 아닌 값은 비교하지 않는다. `ratio`가 유한한 양수가 아니면 0.05를 쓴다.
pub fn compare_pixel_sizes(
    values: &[Option<f64>],
    accepted_nm: Option<f64>,
    ratio: f64,
) -> PixelSizeCheck {
    let ratio = if ratio.is_finite() && ratio > 0.0 {
        ratio
    } else {
        0.05
    };
    let ok = |v: &f64| v.is_finite() && *v > 0.0;
    let mut present: Vec<f64> = values.iter().flatten().copied().filter(ok).collect();
    let median_nm = median(&mut present);
    let accepted_nm = accepted_nm.filter(ok);
    let mut flagged_count = 0;
    let items = values
        .iter()
        .enumerate()
        .map(|(index, v)| {
            let px = v.filter(ok);
            let vs_median = px.zip(median_nm).map(|(x, m)| relative(x, m));
            let vs_accepted = px.zip(accepted_nm).map(|(x, a)| relative(x, a));
            let mut reasons: Vec<String> = Vec::new();
            if let (Some(m), Some(d)) = (median_nm, vs_median)
                && d + RATIO_SLACK >= ratio
            {
                reasons.push(format!(
                    "묶음 중앙값 {} nm/px와 {:.1}% 다릅니다",
                    format_sig(m, 4),
                    d * 100.0
                ));
            }
            if let (Some(a), Some(d)) = (accepted_nm, vs_accepted)
                && d + RATIO_SLACK >= ratio
            {
                reasons.push(format!(
                    "합격 설정의 화소 크기 {} nm/px와 {:.1}% 다릅니다",
                    format_sig(a, 4),
                    d * 100.0
                ));
            }
            let flagged = !reasons.is_empty();
            if flagged {
                flagged_count += 1;
            }
            let message = flagged.then(|| {
                format!(
                    "배율 다름: 화소 크기 {} nm/px가 {}. 경계 찾기 설정은 화소 단위로 작동하므로 결과가 달라질 수 있습니다. 그대로 쓰거나 '배율 다름' 사유로 비교에서 뺄 수 있습니다.",
                    px.map_or_else(String::new, |x| format_sig(x, 4)),
                    reasons.join(", ")
                )
            });
            PixelSizeFlag {
                index,
                px_nm: px,
                vs_median,
                vs_accepted,
                flagged,
                message,
            }
        })
        .collect();
    PixelSizeCheck {
        median_nm,
        accepted_nm,
        ratio,
        items,
        flagged_count,
    }
}

/// CASE 섞임 검사 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseMix {
    /// CASE 1 장수.
    pub case1: usize,
    /// CASE 2 장수.
    pub case2: usize,
    /// CASE가 정해지지 않은(제외·입력 필요) 장수.
    pub undecided: usize,
    /// 두 CASE가 섞였는지.
    pub mixed: bool,
    /// 섞였을 때의 경고.
    pub message: Option<String>,
}

/// 올린 이미지에 두 CASE가 섞였는지 본다.
pub fn check_case_mix(cases: &[Option<Case>]) -> CaseMix {
    let case1 = cases.iter().filter(|c| **c == Some(Case::Case1)).count();
    let case2 = cases.iter().filter(|c| **c == Some(Case::Case2)).count();
    let undecided = cases.len() - case1 - case2;
    let mixed = case1 > 0 && case2 > 0;
    let message = mixed.then(|| {
        format!(
            "CASE 1 이미지 {case1}장과 CASE 2 이미지 {case2}장이 섞여 있습니다. 조건 비교는 같은 CASE끼리만 하며 보고서도 CASE별로 나뉩니다."
        )
    });
    CaseMix {
        case1,
        case2,
        undecided,
        mixed,
        message,
    }
}
