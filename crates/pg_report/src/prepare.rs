//! 자료 검사와 HTML·Excel이 함께 쓰는 계산(조건 비교, 한눈 요약의 줄, 정렬)을 한 번에 해 둔다.

use std::collections::{BTreeMap, BTreeSet};

use pg_compare::{
    BondCondition, BondLineSource, Case, CompareOptions, CompareReport, DieMarks, DieResult,
    GroupKey, Intercepts, PairResult, Position, ReferenceState, compare,
};
use pg_pipeline::{SettingChange, Settings};

use crate::model::*;
use crate::{MAX_FIGURE_PIXELS, MAX_IMAGES, MAX_ROWS, MAX_TEXT_BYTES, ReportError};

/// CASE 하나의 설정 요약.
#[derive(Debug, Clone)]
pub(crate) struct CaseView<'a> {
    pub case: Case,
    pub settings: &'a CaseSettings,
    /// 처음 값과 다른 항목.
    pub vs_default: Vec<SettingChange>,
    /// 설정 이름표.
    pub version_label: String,
}

/// 한눈 요약의 한 줄: (CASE, 분석, 조건) 하나.
#[derive(Debug, Clone)]
pub(crate) struct ConditionView {
    pub case: Case,
    pub analysis: AnalysisKind,
    pub condition: String,
    /// 계산에 들어간 이미지 수.
    pub n_included: usize,
    /// 그 가운데 잰 값이 없는 이미지 수(분석 실패 등).
    pub n_unmeasured: usize,
    /// 계면 void 수 합(분석 2, void를 찾은 이미지가 하나도 없으면 `None`).
    pub void_total: Option<u64>,
    /// 주변 pore 수 합(분석 2, 센 이미지가 하나도 없으면 `None`).
    pub pore_total: Option<u64>,
    /// IVL을 낸 이미지의 확정 void 길이 합(nm).
    pub ivl_void_nm: f64,
    /// IVL을 낸 이미지의 확정·의심 void 길이 합(nm).
    pub ivl_any_nm: f64,
    /// IVL을 낸 이미지의 겹침 길이 합(nm).
    pub ivl_overlap_nm: f64,
    /// IVL이 잠정인지(void를 보지 못한 열이 있는 이미지나 IVL이 없는 이미지가 섞임).
    pub ivl_provisional: bool,
}

impl ConditionView {
    /// 조건 IVL(0~1): 확정 void 길이 합 / 겹침 길이 합(BIF와 같은 합의 비). 없으면 `None`.
    pub(crate) fn ivl(&self) -> Option<f64> {
        (self.ivl_overlap_nm > 0.0).then(|| self.ivl_void_nm / self.ivl_overlap_nm)
    }

    /// 의심 void까지 넣은 조건 IVL.
    pub(crate) fn ivl_with_suspected(&self) -> Option<f64> {
        (self.ivl_overlap_nm > 0.0).then(|| self.ivl_any_nm / self.ivl_overlap_nm)
    }

    /// 이 줄의 부위(분석 1은 전체, 분석 2는 위·아래).
    pub(crate) fn positions(&self) -> &'static [Position] {
        match self.analysis {
            AnalysisKind::Grain => &[Position::Single],
            AnalysisKind::Joint => &[Position::Upper, Position::Lower],
        }
    }
}

/// 보고서가 쓰는 계산 결과 전체.
pub(crate) struct Prepared<'a> {
    pub input: &'a ReportInput,
    pub compare: CompareReport,
    /// 분석에 들어간 이미지가 있는 CASE(순서대로).
    pub cases: Vec<CaseView<'a>>,
    /// 한눈 요약의 줄(CASE → 분석 → 조건 순서).
    pub conditions: Vec<ConditionView>,
    /// 분석에 들어간 이미지(뺀 이미지 포함, 정렬).
    pub analyzed: Vec<&'a ImageRecord>,
    /// 분석에 들어가지 않은 이미지(정렬).
    pub unanalyzed: Vec<&'a ImageRecord>,
    /// 이미지 id → 표시 이름.
    pub names: BTreeMap<&'a str, String>,
}

fn bad(item: impl Into<String>, reason: impl Into<String>) -> ReportError {
    ReportError::InvalidInput {
        item: item.into(),
        reason: reason.into(),
    }
}

fn check_text(item: &str, field: &str, s: &str) -> Result<(), ReportError> {
    if s.len() > MAX_TEXT_BYTES {
        return Err(bad(
            item,
            format!(
                "{field} 글자가 너무 깁니다({}바이트, 최대 {MAX_TEXT_BYTES}바이트).",
                s.len()
            ),
        ));
    }
    Ok(())
}

fn check_finite(item: &str, field: &str, v: f64) -> Result<(), ReportError> {
    if !v.is_finite() {
        return Err(bad(
            item,
            format!("{field} 값이 숫자가 아니거나 무한대입니다."),
        ));
    }
    Ok(())
}

fn check_opt_finite(item: &str, field: &str, v: Option<f64>) -> Result<(), ReportError> {
    match v {
        Some(v) => check_finite(item, field, v),
        None => Ok(()),
    }
}

fn check_points(item: &str, field: &str, pts: &[[f64; 2]]) -> Result<(), ReportError> {
    if pts.len() > 100_000 {
        return Err(bad(item, format!("{field} 점이 너무 많습니다.")));
    }
    for p in pts {
        check_finite(item, field, p[0])?;
        check_finite(item, field, p[1])?;
    }
    Ok(())
}

/// 이미지 하나를 검사한다.
fn check_image(im: &ImageRecord, rows: &mut (usize, usize, usize)) -> Result<(), ReportError> {
    let item = format!("이미지 '{}'", short_name(&im.file_name, &im.id));
    if im.id.trim().is_empty() || im.id.len() > pg_compare::MAX_ID_BYTES {
        return Err(bad(&item, "이미지 id가 비어 있거나 너무 깁니다."));
    }
    if im.condition.trim().is_empty() || im.condition.len() > pg_compare::MAX_NAME_BYTES {
        return Err(bad(&item, "조건 이름이 비어 있거나 너무 깁니다."));
    }
    for (f, s) in [
        ("파일 이름", im.file_name.as_str()),
        ("폴더", im.folder.as_str()),
        ("확인 기록", im.review_note.as_str()),
        ("장비 보정 출처", im.tilt_source.as_str()),
        ("세로 보정 근거", im.tilt_basis.as_str()),
        ("관찰각 출처", im.view_angle_source.as_str()),
    ] {
        check_text(&item, f, s)?;
    }
    let c = &im.capture;
    for s in [&c.acquired_at, &c.instrument, &c.beam]
        .into_iter()
        .flatten()
    {
        check_text(&item, "촬영 정보", s)?;
    }
    for (f, v) in [
        ("빔 전압", c.voltage_v),
        ("빔 전류", c.current_a),
        ("스테이지 기울기", c.stage_tilt_deg),
        ("스캔 회전", c.scan_rotation_deg),
    ] {
        check_opt_finite(&item, f, v)?;
    }
    if let Some(d) = &im.source.duplicate_of {
        check_text(&item, "같은 파일", d)?;
    }
    if let Some((lo, hi)) = im.source.converted_window {
        check_finite(&item, "백분위 창", lo)?;
        check_finite(&item, "백분위 창", hi)?;
    }
    if let TiltCorrection::Applied { angle_deg } = im.tilt_correction {
        check_finite(&item, "보정 각도", angle_deg)?;
    }
    if let PixelSource::User { note } = &im.pixel_source {
        check_text(&item, "픽셀 크기 출처", note)?;
    }
    check_finite(&item, "세로 보정 배율", im.vertical_scale)?;
    if im.view_angle_deg.is_some_and(|v| !(v > 0.0 && v <= 90.0)) {
        return Err(bad(&item, "관찰각은 0°보다 크고 90° 이하여야 합니다."));
    }
    for factor in [im.vertical_target, im.vertical_device].into_iter().flatten() {
        if !factor.is_finite() || factor <= 0.0 {
            return Err(bad(&item, "목표·장비 세로 배율은 양수여야 합니다."));
        }
    }
    for (f, v) in [
        ("보정 전 픽셀 크기", im.pixel_base_nm),
        ("장비 정보 픽셀 가로", im.pixel_recorded_w_nm),
        ("장비 정보 픽셀 세로", im.pixel_recorded_h_nm),
    ] {
        check_opt_finite(&item, f, v)?;
    }
    if let Some(e) = &im.exclusion {
        for (f, s) in [
            ("제외 사유 코드", e.reason_code.as_str()),
            ("제외 사유", e.reason.as_str()),
            ("제외 설명", e.note.as_str()),
            ("제외 시각", e.at.as_str()),
        ] {
            check_text(&item, f, s)?;
        }
        if e.reason.len() > pg_compare::MAX_REASON_BYTES {
            return Err(bad(&item, "제외 사유가 너무 깁니다."));
        }
    }
    check_points(&item, "자동 윤곽", &im.outline_auto)?;
    check_points(&item, "쓴 윤곽", &im.outline_used)?;
    if im.cut_edges.iter().any(|&i| i >= im.outline().len()) {
        return Err(bad(
            &item,
            "'Cu 내부를 자른 변'의 번호가 윤곽의 변 수를 넘습니다.",
        ));
    }
    for l in [im.bond_line_auto, im.bond_line_used].into_iter().flatten() {
        check_points(&item, "접합선", &l)?;
    }
    if !im.is_unanalyzed() {
        if !(im.pixel_w_nm.is_finite() && im.pixel_w_nm > 0.0) {
            return Err(bad(&item, "가로 픽셀 크기는 0보다 커야 합니다."));
        }
        if !(im.pixel_h_nm.is_finite() && im.pixel_h_nm > 0.0) {
            return Err(bad(&item, "세로 픽셀 크기는 0보다 커야 합니다."));
        }
    }
    let joint = im.analysis == AnalysisKind::Joint;
    if joint != (im.pad_kind == PadKind::Pair) {
        return Err(bad(
            &item,
            "분석 종류와 pad 유형이 맞지 않습니다(분석 2는 접합 쌍, 분석 1은 단독).",
        ));
    }
    // 부위.
    let mut seen = BTreeSet::new();
    for p in &im.parts {
        if !seen.insert(p.position) {
            return Err(bad(&item, "같은 부위가 두 번 들어 있습니다."));
        }
        let ok = match im.pad_kind {
            PadKind::Single => p.position == Position::Single,
            PadKind::Pair => p.position != Position::Single,
        };
        if !ok {
            return Err(bad(
                &item,
                "분석 종류와 부위가 맞지 않습니다(분석 1은 '전체', 분석 2는 '위 pad'·'아래 pad').",
            ));
        }
        for (f, v) in [
            ("합친 평균 절편", p.combined_nm),
            ("가로 평균 절편", p.horizontal_nm),
            ("세로 평균 절편", p.vertical_nm),
            ("평균 ECD", p.mean_ecd_nm),
            ("면적 가중 ECD", p.area_weighted_ecd_nm),
        ] {
            if let Some(v) = v
                && !(v.is_finite() && v > 0.0)
            {
                return Err(bad(&item, format!("{f}은 0보다 큰 수여야 합니다.")));
            }
        }
        for (f, v) in [
            ("가로 절편 수", p.h_intercepts),
            ("세로 절편 수", p.v_intercepts),
            ("가로 구간 길이", p.h_length_nm),
            ("세로 구간 길이", p.v_length_nm),
        ] {
            if !(v.is_finite() && v >= 0.0) {
                return Err(bad(&item, format!("{f}은 0 이상의 수여야 합니다.")));
            }
        }
        if p.h_intercepts + p.v_intercepts > pg_compare::MAX_COUNT as f64
            || p.grain_count > pg_compare::MAX_COUNT
        {
            return Err(bad(&item, "개수가 너무 큽니다."));
        }
        rows.0 = rows.0.saturating_add(p.grains.len());
        rows.1 = rows.1.saturating_add(p.intercepts.len());
        if rows.0 > MAX_ROWS || rows.1 > MAX_ROWS {
            return Err(bad(
                &item,
                format!("grain 기록이나 절편 기록이 너무 많습니다(각각 최대 {MAX_ROWS}개)."),
            ));
        }
        for g in &p.grains {
            if !(g.area_nm2.is_finite()
                && g.area_nm2 >= 0.0
                && g.ecd_nm.is_finite()
                && g.ecd_nm >= 0.0)
            {
                return Err(bad(&item, "grain 넓이와 ECD는 0 이상의 수여야 합니다."));
            }
        }
        for t in &p.intercepts {
            if !(t.length_nm.is_finite()
                && t.length_nm >= 0.0
                && t.weight.is_finite()
                && t.weight >= 0.0)
            {
                return Err(bad(&item, "절편 길이와 무게는 0 이상의 수여야 합니다."));
            }
        }
    }
    if let Some(b) = &im.bond {
        for v in [
            b.bridge_length_nm,
            b.overlap_length_nm,
            b.depth_sum_nm,
            b.upper_ecd_sum_nm,
            b.lower_ecd_sum_nm,
            b.min_bridge_nm,
        ] {
            if !(v.is_finite() && v >= 0.0) {
                return Err(bad(&item, "접합면 지표 재료는 0 이상의 수여야 합니다."));
            }
        }
        if let Some(c) = b.void_coverage
            && !(c.is_finite() && (0.0..=1.0).contains(&c))
        {
            return Err(bad(&item, "void 비율은 0 이상 1 이하여야 합니다."));
        }
        if b.void_count.is_some_and(|n| n > pg_compare::MAX_COUNT)
            || b.pore_count.is_some_and(|n| n > pg_compare::MAX_COUNT)
        {
            return Err(bad(&item, "void 수가 너무 큽니다."));
        }
        for v in [b.void_length_nm, b.void_length_with_suspected_nm]
            .into_iter()
            .flatten()
        {
            if !(v.is_finite() && v >= 0.0) {
                return Err(bad(
                    &item,
                    "void가 놓인 접합선 길이는 0 이상의 수여야 합니다.",
                ));
            }
        }
        rows.2 = rows.2.saturating_add(b.voids.len());
        if rows.2 > MAX_ROWS {
            return Err(bad(
                &item,
                format!("void 기록이 너무 많습니다(최대 {MAX_ROWS}개)."),
            ));
        }
        for v in &b.voids {
            if ![v.x_center_nm, v.width_nm, v.thickness_nm, v.area_nm2]
                .iter()
                .all(|x| x.is_finite())
                || v.width_nm < 0.0
                || v.thickness_nm < 0.0
                || v.area_nm2 < 0.0
            {
                return Err(bad(
                    &item,
                    "void 위치는 수, 폭·두께·넓이는 0 이상의 수여야 합니다.",
                ));
            }
        }
    }
    if let Some(f) = &im.figure {
        let n = u64::from(f.width) * u64::from(f.height);
        if f.width == 0 || f.height == 0 {
            return Err(bad(&item, "그림의 가로나 세로가 0입니다."));
        }
        if n > MAX_FIGURE_PIXELS {
            return Err(bad(&item, "그림이 너무 큽니다."));
        }
        if f.gray.len() as u64 != n {
            return Err(bad(&item, "그림의 회색 영상 길이가 가로×세로와 다릅니다."));
        }
        if !f.boundary.is_empty() && f.boundary.len() as u64 != n {
            return Err(bad(
                &item,
                "그림의 경계 마스크 길이가 가로×세로와 다릅니다.",
            ));
        }
    }
    Ok(())
}

/// 오류 문장용 짧은 이름.
pub(crate) fn short_name(name: &str, id: &str) -> String {
    let s = if name.is_empty() { id } else { name };
    let mut out: String = s.chars().take(60).collect();
    if s.chars().count() > 60 {
        out.push('…');
    }
    out
}

/// 비교 설정을 pg_compare 형태로.
pub(crate) fn compare_options(setup: &CompareSetup) -> CompareOptions {
    CompareOptions {
        condition_order: setup.condition_order.clone(),
        reference: setup.reference.clone(),
        group_references: setup
            .group_references
            .iter()
            .map(|(c, p, n)| {
                (
                    GroupKey {
                        case: *c,
                        position: *p,
                    },
                    n.clone(),
                )
            })
            .collect(),
        bond_references: setup.bond_references.clone(),
        pixel_tolerance: setup.pixel_tolerance,
        ..CompareOptions::default()
    }
}

/// 기준 조건을 정하지 않은 묶음은 첫 조건(조건 순서)을 기준으로 삼아 다시 계산한다(화면과 같다).
fn compare_with_auto_reference(
    dies: &[DieResult],
    pairs: &[PairResult],
    mut options: CompareOptions,
) -> Result<CompareReport, ReportError> {
    let run = |o: &CompareOptions| {
        compare(dies, pairs, o).map_err(|e| ReportError::Compare(e.to_string()))
    };
    let first = run(&options)?;
    let mut changed = false;
    for g in &first.groups {
        if g.reference.state == ReferenceState::NeedsChoice
            && let Some(c) = g.conditions.first()
        {
            options.group_references.retain(|(k, _)| *k != g.key);
            options.group_references.push((g.key, c.condition.clone()));
            changed = true;
        }
    }
    for b in &first.bond {
        if b.reference.state == ReferenceState::NeedsChoice
            && let Some(c) = b.conditions.first()
        {
            options.bond_references.retain(|(k, _)| *k != b.case);
            options.bond_references.push((b.case, c.condition.clone()));
            changed = true;
        }
    }
    if changed { run(&options) } else { Ok(first) }
}

/// 이미지 기록에서 pg_compare 입력을 만든다.
pub(crate) fn compare_inputs(images: &[&ImageRecord]) -> (Vec<DieResult>, Vec<PairResult>) {
    let mut dies = Vec::new();
    let mut pairs = Vec::new();
    for im in images {
        let Some(case) = im.case else { continue };
        if im.is_unanalyzed() {
            continue;
        }
        let exclusion = im.exclusion.as_ref().map(|e| e.reason_text().to_string());
        let bond_manual = im.bond_line == Some(BondLineSource::Manual);
        for p in &im.parts {
            let mut d = DieResult::new(
                im.id.clone(),
                im.condition.clone(),
                case,
                p.position,
                im.pixel_w_nm,
            );
            d.intercepts = Intercepts {
                combined_nm: p.combined_nm,
                horizontal_nm: p.horizontal_nm,
                vertical_nm: p.vertical_nm,
            };
            d.mean_ecd_nm = p.mean_ecd_nm;
            d.area_weighted_ecd_nm = p.area_weighted_ecd_nm;
            d.grain_count = p.grain_count;
            d.intercept_count = p.h_intercepts + p.v_intercepts;
            d.exclusion = exclusion.clone();
            d.marks = DieMarks {
                pad_edited: im.region().is_edited(),
                bond_line_manual: bond_manual && p.position != Position::Single,
                case_by_user: im.case_source == CaseSource::User,
                pixel_by_user: matches!(im.pixel_source, PixelSource::User { .. }),
            };
            dies.push(d);
        }
        if im.pad_kind == PadKind::Pair
            && let Some(b) = &im.bond
        {
            let mut p = PairResult::new(im.id.clone(), im.condition.clone(), case);
            p.bridge_length_nm = b.bridge_length_nm;
            p.overlap_length_nm = b.overlap_length_nm;
            p.depth_sum_nm = b.depth_sum_nm;
            p.depth_count = b.depth_count;
            p.upper_ecd_sum_nm = b.upper_ecd_sum_nm;
            p.upper_ecd_count = b.upper_ecd_count;
            p.lower_ecd_sum_nm = b.lower_ecd_sum_nm;
            p.lower_ecd_count = b.lower_ecd_count;
            // 확인하지 않은 후보는 후보로 센다. 출처가 적혀 있지 않은 옛 자료는 예전처럼 자동으로 센다.
            p.bond_line = im.line_source().unwrap_or_default();
            p.exclusion = exclusion.clone();
            pairs.push(p);
        }
    }
    (dies, pairs)
}

fn case_view(cs: &CaseSettings) -> CaseView<'_> {
    let version_label = if cs.version_label.trim().is_empty() {
        let fp = cs.settings.fingerprint();
        format!("{} 설정 {}", cs.case.label(), fp.get(..8).unwrap_or(&fp))
    } else {
        cs.version_label.clone()
    };
    CaseView {
        case: cs.case,
        settings: cs,
        vs_default: Settings::default().diff(&cs.settings),
        version_label,
    }
}

fn case_rank(c: Option<Case>) -> u8 {
    match c {
        Some(Case::One) => 1,
        Some(Case::Two) => 2,
        None => 9,
    }
}

impl<'a> Prepared<'a> {
    pub(crate) fn new(input: &'a ReportInput) -> Result<Prepared<'a>, ReportError> {
        if input.confirmed_at.trim().is_empty() {
            return Err(ReportError::NotConfirmed);
        }
        let h = &input.header;
        for (f, s) in [
            ("제목", &h.title),
            ("작성자", &h.author),
            ("메모", &h.memo),
            ("만든 시각", &h.created_at),
            ("프로그램 버전", &h.program_version),
            ("분석을 마친 시각", &input.confirmed_at),
        ] {
            check_text("보고서 머리", f, s)?;
        }
        if input.images.len() > MAX_IMAGES {
            return Err(bad(
                "이미지",
                format!(
                    "이미지가 너무 많습니다({}장, 최대 {MAX_IMAGES}장).",
                    input.images.len()
                ),
            ));
        }
        let setup = &input.compare;
        if !(setup.pixel_tolerance.is_finite() && setup.pixel_tolerance > 0.0) {
            return Err(bad("비교 설정", "픽셀 크기 허용 비율은 0보다 커야 합니다."));
        }
        let mut ids = BTreeSet::new();
        let mut rows = (0usize, 0usize, 0usize);
        for im in &input.images {
            if !ids.insert(im.id.as_str()) {
                return Err(bad(
                    format!("이미지 '{}'", short_name(&im.file_name, &im.id)),
                    "같은 이미지 id가 두 번 들어 있습니다.",
                ));
            }
            check_image(im, &mut rows)?;
        }
        // CASE별 설정.
        let mut case_seen = BTreeSet::new();
        for cs in &input.case_settings {
            if !case_seen.insert(cs.case) {
                return Err(bad(
                    "CASE별 설정",
                    format!("{} 설정이 두 번 들어 있습니다.", cs.case.label()),
                ));
            }
            check_text("CASE별 설정", "설정 이름표", &cs.version_label)?;
            cs.settings
                .validate()
                .map_err(|e| bad(format!("{} 설정", cs.case.label()), e.to_string()))?;
        }
        let mut analyzed: Vec<&ImageRecord> =
            input.images.iter().filter(|i| !i.is_unanalyzed()).collect();
        let mut unanalyzed: Vec<&ImageRecord> =
            input.images.iter().filter(|i| i.is_unanalyzed()).collect();
        for im in &analyzed {
            if let Some(c) = im.case
                && !case_seen.contains(&c)
            {
                return Err(bad(
                    "CASE별 설정",
                    format!("{} 이미지가 있는데 그 CASE의 설정이 없습니다.", c.label()),
                ));
            }
        }

        let (dies, pairs) = compare_inputs(&analyzed);
        let report = compare_with_auto_reference(&dies, &pairs, compare_options(setup))?;

        // 정렬: CASE, 조건 순서, 표시 이름, id.
        let rank: BTreeMap<&str, usize> = report
            .conditions
            .iter()
            .enumerate()
            .map(|(i, c)| (c.as_str(), i))
            .collect();
        let key = |im: &ImageRecord| {
            (
                case_rank(im.case),
                rank.get(im.condition.as_str())
                    .copied()
                    .unwrap_or(usize::MAX),
                im.condition.clone(),
                im.display_name(),
                im.id.clone(),
            )
        };
        analyzed.sort_by_cached_key(|im| key(im));
        unanalyzed.sort_by_cached_key(|im| key(im));

        let names: BTreeMap<&str, String> = input
            .images
            .iter()
            .map(|im| (im.id.as_str(), im.display_name()))
            .collect();

        let present: BTreeSet<Case> = analyzed.iter().filter_map(|im| im.case).collect();
        let mut cases: Vec<CaseView<'a>> = input
            .case_settings
            .iter()
            .filter(|cs| present.contains(&cs.case))
            .map(case_view)
            .collect();
        cases.sort_by_key(|c| c.case);

        // 한눈 요약의 줄: (CASE, 분석, 조건)마다 하나. 조건 순서는 pg_compare가 정한 순서.
        type Key = (u8, AnalysisKind, usize, String);
        let mut keyed: BTreeMap<Key, ConditionView> = BTreeMap::new();
        for im in &analyzed {
            let Some(case) = im.case else { continue };
            let k = (
                case_rank(Some(case)),
                im.analysis,
                rank.get(im.condition.as_str())
                    .copied()
                    .unwrap_or(usize::MAX),
                im.condition.clone(),
            );
            let v = keyed.entry(k).or_insert_with(|| ConditionView {
                case,
                analysis: im.analysis,
                condition: im.condition.clone(),
                n_included: 0,
                n_unmeasured: 0,
                void_total: None,
                pore_total: None,
                ivl_void_nm: 0.0,
                ivl_any_nm: 0.0,
                ivl_overlap_nm: 0.0,
                ivl_provisional: false,
            });
            if im.is_included() {
                v.n_included += 1;
                if im.parts.is_empty() {
                    v.n_unmeasured += 1;
                }
                if let Some(n) = im.bond.as_ref().and_then(|b| b.void_count) {
                    v.void_total = Some(v.void_total.unwrap_or(0).saturating_add(n));
                }
                if let Some(n) = im.bond.as_ref().and_then(|b| b.pore_count) {
                    v.pore_total = Some(v.pore_total.unwrap_or(0).saturating_add(n));
                }
                if im.analysis == AnalysisKind::Joint {
                    match im.bond.as_ref() {
                        Some(b) if b.ivl().is_some() => {
                            v.ivl_void_nm += b.void_length_nm.unwrap_or(0.0);
                            v.ivl_any_nm += b
                                .void_length_with_suspected_nm
                                .or(b.void_length_nm)
                                .unwrap_or(0.0);
                            v.ivl_overlap_nm += b.overlap_length_nm;
                            v.ivl_provisional |= b.ivl_provisional();
                        }
                        _ => v.ivl_provisional = true,
                    }
                }
            }
        }
        let conditions = keyed.into_values().collect();

        Ok(Prepared {
            input,
            compare: report,
            cases,
            conditions,
            analyzed,
            unanalyzed,
            names,
        })
    }

    /// 이미지 id의 표시 이름.
    pub(crate) fn name_of(&self, id: &str) -> String {
        self.names
            .get(id)
            .cloned()
            .unwrap_or_else(|| id.to_string())
    }

    /// 접합선을 확인하지 않은 이미지의 표시 이름(계산에 들어간 이미지만).
    pub(crate) fn unreviewed_lines(&self, c: &BondCondition) -> Vec<String> {
        c.unreviewed_ids()
            .into_iter()
            .map(|id| self.name_of(id))
            .collect()
    }

    /// 접합선 검토 글: "미확인 1/3장: B_2.tif". 확인하지 않은 이미지가 없으면 `None`.
    pub(crate) fn unreviewed_text(&self, c: &BondCondition) -> Option<String> {
        let names = self.unreviewed_lines(c);
        (!names.is_empty()).then(|| {
            format!(
                "미확인 {}/{}장: {}",
                names.len(),
                c.line_counts.total(),
                names.join(", ")
            )
        })
    }

    /// 계산에 들어갔지만 접합선 출처 기록이 없는 이미지 수(옛 자료. 장수는 자동에 들어 있다).
    pub(crate) fn unknown_lines(&self, c: &BondCondition) -> usize {
        c.images
            .iter()
            .filter(|r| r.included)
            .filter(|r| {
                self.analyzed
                    .iter()
                    .any(|im| im.id == r.image_id && im.line_source().is_none())
            })
            .count()
    }

    /// 보고서 제목.
    pub(crate) fn title(&self) -> String {
        let t = self.input.header.title.trim();
        if t.is_empty() {
            crate::texts::DEFAULT_TITLE.to_string()
        } else {
            t.to_string()
        }
    }

    /// CASE의 계산에 들어간 이미지(뺀 이미지 제외).
    pub(crate) fn included_of(&self, case: Case) -> Vec<&'a ImageRecord> {
        self.analyzed
            .iter()
            .copied()
            .filter(|im| im.case == Some(case) && im.is_included())
            .collect()
    }

    /// CASE의 분석된 이미지(뺀 이미지 포함).
    pub(crate) fn images_of(&self, case: Case) -> Vec<&'a ImageRecord> {
        self.analyzed
            .iter()
            .copied()
            .filter(|im| im.case == Some(case))
            .collect()
    }

    /// 계산에 들어간 이미지 수와 뺀 이미지 수(분석하지 않은 이미지 포함).
    pub(crate) fn counts(&self) -> (usize, usize) {
        let n = self.input.images.iter().filter(|i| i.is_included()).count();
        (n, self.input.images.len() - n)
    }

    /// 뺐거나 분석하지 않은 이미지(정렬).
    pub(crate) fn excluded(&self) -> Vec<&'a ImageRecord> {
        self.analyzed
            .iter()
            .chain(self.unanalyzed.iter())
            .copied()
            .filter(|i| !i.is_included())
            .collect()
    }
}
