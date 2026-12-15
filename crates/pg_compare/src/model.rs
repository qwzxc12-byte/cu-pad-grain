//! 입력 자료형(이미지별 결과, 접합 쌍 결과)과 비교 설정, 입력 검사.
//!
//! 이 crate는 영상 crate에 기대지 않는다. 분석 흐름이 이미지마다 낸 수치를 평범한 자료형으로 받는다.

use std::collections::BTreeMap;

use crate::error::CompareError;

/// 한 번에 받는 이미지별 결과(또는 접합 쌍 결과)의 최대 수.
pub const MAX_ITEMS: usize = 10_000;
/// 이미지 id의 최대 길이(바이트).
pub const MAX_ID_BYTES: usize = 512;
/// 조건 이름의 최대 길이(바이트).
pub const MAX_NAME_BYTES: usize = 256;
/// 제외 사유의 최대 길이(바이트).
pub const MAX_REASON_BYTES: usize = 1024;
/// grain 수·교차점 수 같은 개수의 상한. f64로 옮겨도 정확한 범위(2^53)보다 훨씬 작게 둔다.
pub const MAX_COUNT: u64 = 1 << 40;

/// 측정 CASE.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Case {
    /// CASE 1: 정면(90°) 관찰. 이온빔, 스테이지 기울기 52°. 길이를 그대로 쓴다.
    One,
    /// CASE 2. 이온빔, 스테이지 기울기 0°. 단면 관찰각(기본 52°)에 맞게 세로를 보정한다.
    Two,
}

impl Case {
    /// JSON에 쓰는 영문 코드("case1", "case2").
    pub fn code(self) -> &'static str {
        match self {
            Case::One => "case1",
            Case::Two => "case2",
        }
    }

    /// 화면·문장에 쓰는 이름("CASE 1", "CASE 2").
    pub fn label(self) -> &'static str {
        match self {
            Case::One => "CASE 1",
            Case::Two => "CASE 2",
        }
    }
}

/// pad 위치. 비교 묶음은 CASE와 pad 위치가 같은 결과끼리 만든다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Position {
    /// 단독 pad(접합 전).
    Single,
    /// 접합 쌍의 위 pad(이미지에서 위쪽).
    Upper,
    /// 접합 쌍의 아래 pad.
    Lower,
}

impl Position {
    /// JSON에 쓰는 영문 코드("single", "upper", "lower").
    pub fn code(self) -> &'static str {
        match self {
            Position::Single => "single",
            Position::Upper => "upper",
            Position::Lower => "lower",
        }
    }

    /// 화면·문장에 쓰는 이름("단독 pad", "위 pad", "아래 pad").
    pub fn label(self) -> &'static str {
        match self {
            Position::Single => "단독 pad",
            Position::Upper => "위 pad",
            Position::Lower => "아래 pad",
        }
    }
}

/// 비교 묶음의 열쇠: CASE와 pad 위치.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GroupKey {
    /// 측정 CASE.
    pub case: Case,
    /// pad 위치.
    pub position: Position,
}

impl GroupKey {
    /// 화면·문장에 쓰는 묶음 이름(예: "CASE 1 위 pad").
    pub fn label(self) -> String {
        format!("{} {}", self.case.label(), self.position.label())
    }
}

/// 접합선을 정한 방법.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum BondLineSource {
    /// 양쪽 절연막 접합선을 찾아 자동으로 정함.
    #[default]
    Auto,
    /// 자동 후보를 사용자가 확인해 수락함.
    Confirmed,
    /// 사용자가 선을 끌어 맞춤('접합선 수동 지정').
    Manual,
    /// 자동 후보로 쟀지만 아무도 확인하지 않음.
    Candidate,
}

impl BondLineSource {
    /// JSON에 쓰는 영문 코드("auto", "confirmed", "manual", "candidate").
    pub fn code(self) -> &'static str {
        match self {
            BondLineSource::Auto => "auto",
            BondLineSource::Confirmed => "confirmed",
            BondLineSource::Manual => "manual",
            BondLineSource::Candidate => "candidate",
        }
    }

    /// 화면·보고서에 쓰는 이름("자동", "자동 후보 확인", "직접 위치 수정", "후보(확인 안 함)").
    pub fn label(self) -> &'static str {
        match self {
            BondLineSource::Auto => "자동",
            BondLineSource::Confirmed => "자동 후보 확인",
            BondLineSource::Manual => "직접 위치 수정",
            BondLineSource::Candidate => "후보(확인 안 함)",
        }
    }

    /// 선을 찾은 쪽(검출 출처).
    pub fn detection_label(self) -> &'static str {
        match self {
            BondLineSource::Auto => "자동 검출",
            BondLineSource::Confirmed | BondLineSource::Candidate => "자동 검출(후보)",
            BondLineSource::Manual => "사용자",
        }
    }

    /// 사람이 본 결과(검토 상태).
    pub fn review_label(self) -> &'static str {
        match self {
            BondLineSource::Auto => "확인 필요 없음",
            BondLineSource::Confirmed => "확인함",
            BondLineSource::Manual => "직접 수정",
            BondLineSource::Candidate => "미확인",
        }
    }
}

/// 평균 절편 길이(nm). 낼 수 없었던 값은 `None`(미산출)이다.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Intercepts {
    /// 가로·세로를 합친 값(방향별 값의 산술평균). 주 결과.
    pub combined_nm: Option<f64>,
    /// 가로 시험선의 평균 절편 길이.
    pub horizontal_nm: Option<f64>,
    /// 세로 시험선의 평균 절편 길이(CASE 2는 높이 보정 뒤 값).
    pub vertical_nm: Option<f64>,
}

/// 이미지에 붙은 표시. 보고서와 Excel의 이미지별 표에 남는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DieMarks {
    /// 'pad 영역 수동 수정': 사용자가 pad 윤곽의 꼭짓점을 끌어 고쳤다.
    pub pad_edited: bool,
    /// '접합선 수동 지정': 사용자가 접합선을 끌어 맞췄다(위·아래 pad 결과에 붙인다).
    pub bond_line_manual: bool,
    /// CASE를 장비 정보가 아니라 사용자가 정했다.
    pub case_by_user: bool,
    /// 픽셀 크기를 사용자가 입력했다.
    pub pixel_by_user: bool,
}

impl DieMarks {
    /// 사람이 분석 영역이나 접합선을 고친 이미지인지(조건별 수동 수정 장수에 센다).
    pub fn is_manual_edit(&self) -> bool {
        self.pad_edited || self.bond_line_manual
    }
}

/// 이미지 한 장(die 하나)의 한 pad에서 잰 결과.
///
/// 접합 쌍 이미지는 위 pad와 아래 pad를 따로 재므로 같은 `image_id`로 두 개(위, 아래)를 넣는다.
#[derive(Debug, Clone, PartialEq)]
pub struct DieResult {
    /// 이미지 id(업로드 안에서 겹치지 않는 이름). 비어 있으면 안 된다.
    pub image_id: String,
    /// 공정 조건 이름. 비어 있으면 안 된다.
    pub condition: String,
    /// 측정 CASE.
    pub case: Case,
    /// pad 위치.
    pub position: Position,
    /// 평균 절편 길이(nm). 미산출이면 `None`.
    pub intercepts: Intercepts,
    /// 이 pad의 평균 ECD(nm, 잘리지 않은 grain만). 미산출이면 `None`.
    pub mean_ecd_nm: Option<f64>,
    /// 이 사진·부위의 면적 가중 평균 ECD(nm). 사진 간 가중치는 동일하다.
    pub area_weighted_ecd_nm: Option<f64>,
    /// 평균 ECD에 들어간 grain 수.
    pub grain_count: u64,
    /// 절편 수(가로·세로 시험선의 가중 절편 수 합. ½ 절편이 있어 실수다).
    pub intercept_count: f64,
    /// 원본 가로 픽셀 크기(nm/px). 0보다 커야 한다.
    pub pixel_size_nm: f64,
    /// 비교에서 뺐으면 `Some(사유)`. 뺀 이미지는 계산에서 빠지고 목록에는 남는다.
    pub exclusion: Option<String>,
    /// 수동 수정 등의 표시.
    pub marks: DieMarks,
}

impl DieResult {
    /// 수치가 비어 있는 결과를 만든다(필드를 채워 쓴다).
    pub fn new(
        image_id: impl Into<String>,
        condition: impl Into<String>,
        case: Case,
        position: Position,
        pixel_size_nm: f64,
    ) -> Self {
        DieResult {
            image_id: image_id.into(),
            condition: condition.into(),
            case,
            position,
            intercepts: Intercepts::default(),
            mean_ecd_nm: None,
            area_weighted_ecd_nm: None,
            grain_count: 0,
            intercept_count: 0.0,
            pixel_size_nm,
            exclusion: None,
            marks: DieMarks::default(),
        }
    }

    /// 비교 계산에 들어가는지(제외되지 않았는지).
    pub fn is_included(&self) -> bool {
        self.exclusion.is_none()
    }
}

/// 접합 쌍 이미지 한 장의 접합면 지표 재료(접합선으로 자르기 전 grain 지도에서 잰 값).
///
/// 조건값은 die별 값의 평균이 아니라 합의 비로 낸다(BIF = 다리 길이 합 / 겹침 길이 합).
#[derive(Debug, Clone, PartialEq)]
pub struct PairResult {
    /// 이미지 id. 위·아래 pad의 [`DieResult`]와 같은 id를 쓴다.
    pub image_id: String,
    /// 공정 조건 이름.
    pub condition: String,
    /// 측정 CASE.
    pub case: Case,
    /// BIF 분자: 다리(최소 폭 이상) 길이의 합(nm).
    pub bridge_length_nm: f64,
    /// BIF 분모: 겹침 길이(nm).
    pub overlap_length_nm: f64,
    /// 걸친 grain의 깊이 합(nm).
    pub depth_sum_nm: f64,
    /// 걸친 grain 수.
    pub depth_count: u64,
    /// 위 pad 평균 ECD에 들어간 grain의 ECD 합(nm).
    pub upper_ecd_sum_nm: f64,
    /// 위 pad 평균 ECD에 들어간 grain 수.
    pub upper_ecd_count: u64,
    /// 아래 pad 평균 ECD에 들어간 grain의 ECD 합(nm).
    pub lower_ecd_sum_nm: f64,
    /// 아래 pad 평균 ECD에 들어간 grain 수.
    pub lower_ecd_count: u64,
    /// 접합선을 정한 방법.
    pub bond_line: BondLineSource,
    /// 비교에서 뺐으면 `Some(사유)`.
    pub exclusion: Option<String>,
}

impl PairResult {
    /// 수치가 0인 결과를 만든다(필드를 채워 쓴다).
    pub fn new(image_id: impl Into<String>, condition: impl Into<String>, case: Case) -> Self {
        PairResult {
            image_id: image_id.into(),
            condition: condition.into(),
            case,
            bridge_length_nm: 0.0,
            overlap_length_nm: 0.0,
            depth_sum_nm: 0.0,
            depth_count: 0,
            upper_ecd_sum_nm: 0.0,
            upper_ecd_count: 0,
            lower_ecd_sum_nm: 0.0,
            lower_ecd_count: 0,
            bond_line: BondLineSource::Auto,
            exclusion: None,
        }
    }

    /// 비교 계산에 들어가는지(제외되지 않았는지).
    pub fn is_included(&self) -> bool {
        self.exclusion.is_none()
    }
}

/// 비교 설정.
#[derive(Debug, Clone, PartialEq)]
pub struct CompareOptions {
    /// 조건을 보일 순서. 여기 없는 조건은 뒤에 이름순으로 붙는다. 입력에 없는 이름은 무시한다.
    pub condition_order: Vec<String>,
    /// 전체 기준 조건(설정 확정 화면에서 고른 것). 없으면 `None`.
    pub reference: Option<String>,
    /// 묶음별 기준 조건. 전체 기준이 그 묶음에 없을 때 고른 것(있으면 전체 기준보다 앞선다).
    pub group_references: Vec<(GroupKey, String)>,
    /// 접합면 지표(CASE별)의 기준 조건. 있으면 전체 기준보다 앞선다.
    pub bond_references: Vec<(Case, String)>,
    /// 조건 평균과 기준 대비 차이의 신뢰수준(기본 0.95).
    pub conf: f64,
    /// 상대 정확도(반폭/평균) 한계. 넘으면 die를 더 넣으라고 알린다(기본 0.10).
    pub rel_precision_limit: f64,
    /// 픽셀 크기가 이 비율 이상 다르면 표시한다(기본 0.05 = 5%).
    pub pixel_tolerance: f64,
    /// CASE별 합격 설정의 픽셀 크기(nm/px). 합격 설정이 없는 CASE는 넣지 않는다.
    pub accepted_pixel_nm: Vec<(Case, f64)>,
}

impl Default for CompareOptions {
    fn default() -> Self {
        CompareOptions {
            condition_order: Vec::new(),
            reference: None,
            group_references: Vec::new(),
            bond_references: Vec::new(),
            conf: pg_stats::DEFAULT_CONF,
            rel_precision_limit: pg_stats::REL_PRECISION_LIMIT,
            pixel_tolerance: 0.05,
            accepted_pixel_nm: Vec::new(),
        }
    }
}

impl CompareOptions {
    /// 묶음별 기준 조건.
    pub(crate) fn group_reference(&self, key: GroupKey) -> Option<&str> {
        self.group_references
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, c)| c.as_str())
    }

    /// 접합면 지표의 CASE별 기준 조건.
    pub(crate) fn bond_reference(&self, case: Case) -> Option<&str> {
        self.bond_references
            .iter()
            .find(|(k, _)| *k == case)
            .map(|(_, c)| c.as_str())
    }

    /// CASE의 합격 설정 픽셀 크기.
    pub(crate) fn accepted_pixel(&self, case: Case) -> Option<f64> {
        self.accepted_pixel_nm
            .iter()
            .find(|(k, _)| *k == case)
            .map(|&(_, v)| v)
    }
}

// ---------------------------------------------------------------------------
// 입력 검사
// ---------------------------------------------------------------------------

fn item_name(kind: &str, id: &str) -> String {
    // 오류 문장이 너무 길어지지 않게 앞부분만 쓴다(글자 경계에서 자른다).
    let mut end = id.len().min(80);
    while end > 0 && !id.is_char_boundary(end) {
        end -= 1;
    }
    let cut = id.get(..end).unwrap_or("");
    if end < id.len() {
        format!("{kind} '{cut}…'")
    } else {
        format!("{kind} '{cut}'")
    }
}

fn bad(item: &str, field: &'static str, reason: &'static str) -> CompareError {
    CompareError::InvalidInput {
        item: item.to_string(),
        field,
        reason,
    }
}

fn check_text(
    item: &str,
    field: &'static str,
    text: &str,
    max: usize,
    allow_empty: bool,
) -> Result<(), CompareError> {
    if !allow_empty && text.trim().is_empty() {
        return Err(bad(item, field, "비어 있으면 안 됩니다."));
    }
    if text.len() > max {
        return Err(bad(item, field, "글자가 너무 깁니다."));
    }
    Ok(())
}

fn check_positive(item: &str, field: &'static str, v: f64) -> Result<(), CompareError> {
    if !v.is_finite() {
        return Err(bad(item, field, "숫자가 아니거나 무한대입니다."));
    }
    if v <= 0.0 {
        return Err(bad(item, field, "0보다 커야 합니다."));
    }
    Ok(())
}

fn check_non_negative(item: &str, field: &'static str, v: f64) -> Result<(), CompareError> {
    if !v.is_finite() {
        return Err(bad(item, field, "숫자가 아니거나 무한대입니다."));
    }
    if v < 0.0 {
        return Err(bad(item, field, "0 이상이어야 합니다."));
    }
    Ok(())
}

fn check_count(item: &str, field: &'static str, n: u64) -> Result<(), CompareError> {
    if n > MAX_COUNT {
        return Err(bad(item, field, "개수가 너무 큽니다."));
    }
    Ok(())
}

fn check_opt_positive(item: &str, field: &'static str, v: Option<f64>) -> Result<(), CompareError> {
    match v {
        Some(v) => check_positive(item, field, v),
        None => Ok(()),
    }
}

fn check_exclusion(item: &str, exclusion: &Option<String>) -> Result<(), CompareError> {
    match exclusion {
        Some(reason) => check_text(item, "exclusion", reason, MAX_REASON_BYTES, true),
        None => Ok(()),
    }
}

/// 이미지별 결과를 검사한다.
pub(crate) fn validate_dies(dies: &[DieResult]) -> Result<(), CompareError> {
    if dies.len() > MAX_ITEMS {
        return Err(CompareError::TooMany {
            what: "이미지별 결과",
            count: dies.len(),
            limit: MAX_ITEMS,
        });
    }
    let mut seen: BTreeMap<(&str, Position), ()> = BTreeMap::new();
    for d in dies {
        let item = item_name("이미지", &d.image_id);
        check_text(&item, "image_id", &d.image_id, MAX_ID_BYTES, false)?;
        check_text(&item, "condition", &d.condition, MAX_NAME_BYTES, false)?;
        check_opt_positive(&item, "intercepts.combined_nm", d.intercepts.combined_nm)?;
        check_opt_positive(
            &item,
            "intercepts.horizontal_nm",
            d.intercepts.horizontal_nm,
        )?;
        check_opt_positive(&item, "intercepts.vertical_nm", d.intercepts.vertical_nm)?;
        check_opt_positive(&item, "mean_ecd_nm", d.mean_ecd_nm)?;
        check_opt_positive(&item, "area_weighted_ecd_nm", d.area_weighted_ecd_nm)?;
        check_count(&item, "grain_count", d.grain_count)?;
        check_non_negative(&item, "intercept_count", d.intercept_count)?;
        if d.intercept_count > MAX_COUNT as f64 {
            return Err(bad(&item, "intercept_count", "개수가 너무 큽니다."));
        }
        check_positive(&item, "pixel_size_nm", d.pixel_size_nm)?;
        check_exclusion(&item, &d.exclusion)?;
        if seen.insert((d.image_id.as_str(), d.position), ()).is_some() {
            return Err(CompareError::Duplicate {
                kind: "이미지별 결과(같은 pad 위치)",
                id: d.image_id.clone(),
            });
        }
    }
    Ok(())
}

/// 접합 쌍 결과를 검사한다.
pub(crate) fn validate_pairs(pairs: &[PairResult]) -> Result<(), CompareError> {
    if pairs.len() > MAX_ITEMS {
        return Err(CompareError::TooMany {
            what: "접합 쌍 결과",
            count: pairs.len(),
            limit: MAX_ITEMS,
        });
    }
    let mut seen: BTreeMap<&str, ()> = BTreeMap::new();
    for p in pairs {
        let item = item_name("접합 쌍", &p.image_id);
        check_text(&item, "image_id", &p.image_id, MAX_ID_BYTES, false)?;
        check_text(&item, "condition", &p.condition, MAX_NAME_BYTES, false)?;
        check_non_negative(&item, "bridge_length_nm", p.bridge_length_nm)?;
        check_non_negative(&item, "overlap_length_nm", p.overlap_length_nm)?;
        check_non_negative(&item, "depth_sum_nm", p.depth_sum_nm)?;
        check_non_negative(&item, "upper_ecd_sum_nm", p.upper_ecd_sum_nm)?;
        check_non_negative(&item, "lower_ecd_sum_nm", p.lower_ecd_sum_nm)?;
        check_count(&item, "depth_count", p.depth_count)?;
        check_count(&item, "upper_ecd_count", p.upper_ecd_count)?;
        check_count(&item, "lower_ecd_count", p.lower_ecd_count)?;
        if p.overlap_length_nm == 0.0 && p.bridge_length_nm > 0.0 {
            return Err(bad(
                &item,
                "bridge_length_nm",
                "겹침 길이가 0인데 다리 길이가 0보다 큽니다.",
            ));
        }
        if p.depth_count == 0 && p.depth_sum_nm > 0.0 {
            return Err(bad(
                &item,
                "depth_sum_nm",
                "걸친 grain 수가 0인데 깊이 합이 0보다 큽니다.",
            ));
        }
        if p.upper_ecd_count == 0 && p.upper_ecd_sum_nm > 0.0 {
            return Err(bad(
                &item,
                "upper_ecd_sum_nm",
                "grain 수가 0인데 ECD 합이 0보다 큽니다.",
            ));
        }
        if p.lower_ecd_count == 0 && p.lower_ecd_sum_nm > 0.0 {
            return Err(bad(
                &item,
                "lower_ecd_sum_nm",
                "grain 수가 0인데 ECD 합이 0보다 큽니다.",
            ));
        }
        check_exclusion(&item, &p.exclusion)?;
        if seen.insert(p.image_id.as_str(), ()).is_some() {
            return Err(CompareError::Duplicate {
                kind: "접합 쌍 결과",
                id: p.image_id.clone(),
            });
        }
    }
    Ok(())
}

/// 같은 이미지 id의 자료끼리 조건과 CASE가 같은지 본다.
pub(crate) fn validate_consistency(
    dies: &[DieResult],
    pairs: &[PairResult],
) -> Result<(), CompareError> {
    let mut first: BTreeMap<&str, (&str, Case)> = BTreeMap::new();
    let all = dies
        .iter()
        .map(|d| (d.image_id.as_str(), d.condition.as_str(), d.case))
        .chain(
            pairs
                .iter()
                .map(|p| (p.image_id.as_str(), p.condition.as_str(), p.case)),
        );
    for (id, cond, case) in all {
        match first.get(id) {
            Some(&(c0, k0)) => {
                if c0 != cond {
                    return Err(CompareError::Inconsistent {
                        image_id: id.to_string(),
                        reason: "같은 이미지가 서로 다른 조건으로 들어왔습니다.",
                    });
                }
                if k0 != case {
                    return Err(CompareError::Inconsistent {
                        image_id: id.to_string(),
                        reason: "같은 이미지가 서로 다른 CASE로 들어왔습니다.",
                    });
                }
            }
            None => {
                first.insert(id, (cond, case));
            }
        }
    }
    Ok(())
}

/// 비교 설정을 검사한다.
pub(crate) fn validate_options(o: &CompareOptions) -> Result<(), CompareError> {
    let opt =
        |name: &'static str, reason: &'static str| CompareError::InvalidOption { name, reason };
    if !(o.conf > 0.0 && o.conf < 1.0) {
        return Err(opt("conf", "신뢰수준은 0과 1 사이여야 합니다(95%는 0.95)."));
    }
    if !(o.rel_precision_limit > 0.0 && o.rel_precision_limit.is_finite()) {
        return Err(opt(
            "rel_precision_limit",
            "상대 정확도 한계는 0보다 큰 유한한 수여야 합니다.",
        ));
    }
    if !(o.pixel_tolerance > 0.0 && o.pixel_tolerance.is_finite()) {
        return Err(opt(
            "pixel_tolerance",
            "픽셀 크기 허용 비율은 0보다 큰 유한한 수여야 합니다.",
        ));
    }
    if o.condition_order.len() > MAX_ITEMS {
        return Err(CompareError::TooMany {
            what: "조건 순서 목록",
            count: o.condition_order.len(),
            limit: MAX_ITEMS,
        });
    }
    if o.condition_order.iter().any(|c| c.len() > MAX_NAME_BYTES) {
        return Err(opt("condition_order", "조건 이름이 너무 깁니다."));
    }
    if let Some(r) = &o.reference
        && (r.trim().is_empty() || r.len() > MAX_NAME_BYTES)
    {
        return Err(opt(
            "reference",
            "기준 조건 이름이 비어 있거나 너무 깁니다.",
        ));
    }
    let mut keys: BTreeMap<GroupKey, ()> = BTreeMap::new();
    for (k, c) in &o.group_references {
        if c.trim().is_empty() || c.len() > MAX_NAME_BYTES {
            return Err(opt(
                "group_references",
                "묶음 기준 조건 이름이 비어 있거나 너무 깁니다.",
            ));
        }
        if keys.insert(*k, ()).is_some() {
            return Err(opt(
                "group_references",
                "같은 묶음의 기준이 두 번 주어졌습니다.",
            ));
        }
    }
    let mut cases: BTreeMap<Case, ()> = BTreeMap::new();
    for (k, c) in &o.bond_references {
        if c.trim().is_empty() || c.len() > MAX_NAME_BYTES {
            return Err(opt(
                "bond_references",
                "접합면 지표 기준 조건 이름이 비어 있거나 너무 깁니다.",
            ));
        }
        if cases.insert(*k, ()).is_some() {
            return Err(opt(
                "bond_references",
                "같은 CASE의 접합면 지표 기준이 두 번 주어졌습니다.",
            ));
        }
    }
    let mut acc: BTreeMap<Case, ()> = BTreeMap::new();
    for &(k, v) in &o.accepted_pixel_nm {
        if !(v > 0.0 && v.is_finite()) {
            return Err(opt(
                "accepted_pixel_nm",
                "합격 설정의 픽셀 크기는 0보다 큰 유한한 수여야 합니다.",
            ));
        }
        if acc.insert(k, ()).is_some() {
            return Err(opt(
                "accepted_pixel_nm",
                "같은 CASE의 합격 픽셀 크기가 두 번 주어졌습니다.",
            ));
        }
    }
    Ok(())
}
