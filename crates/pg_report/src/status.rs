//! 알림 문장. 결과를 읽을 때 알아야 할 것(한눈 요약)과 처리 기록(부록)을 나눈다. HTML과 Excel이 같은 문장을 쓴다.

use pg_compare::{Case, Level, Notice, Position};

use crate::model::*;
use crate::prepare::Prepared;

/// pg_compare 문장의 묶음 이름을 화면과 같은 말로 바꾼다("CASE 1 단독 pad 묶음" → "CASE 1 접합 pad · 전체").
/// 기준은 늘 묶음의 첫 조건이므로 "이 묶음에서 따로 고른"이라는 말도 뺀다.
pub(crate) fn screen_words(text: &str) -> String {
    let mut s = text.replace("이 묶음에서 따로 고른 ", "");
    for case in [Case::One, Case::Two] {
        for pos in [Position::Single, Position::Upper, Position::Lower] {
            let from = format!("{} {} 묶음", case.label(), pos.label());
            if s.contains(&from) {
                s = s.replace(
                    &from,
                    &format!("{} · {}", specimen_label(case), part_label(pos)),
                );
            }
        }
        for from in [
            format!("{} 접합 쌍 묶음", case.label()),
            format!("{} 접합 쌍", case.label()),
        ] {
            if s.contains(&from) {
                s = s.replace(&from, &format!("{} · 분석 2 접합면", specimen_label(case)));
            }
        }
    }
    s
}

/// 결과 알림 한 줄: `(주의인지, 문장, 관련 이미지 id)`.
pub(crate) type Line = (bool, String, Vec<String>);

/// 결과를 읽을 때 알아야 할 pg_compare 알림의 종류.
const RESULT_CODES: &[&str] = &[
    "single_image",
    "no_data",
    "low_precision",
    "missing_values",
    "pixel_vs_group",
    "gpd_not_computed",
    "bond_line_unreviewed",
];

/// 처리 기록으로 부록에 적는 pg_compare 알림의 종류.
const RECORD_CODES: &[&str] = &[
    "mixed_cases",
    "manual_edits",
    "bond_line_manual",
    "excluded_images",
];

fn lines_of(p: &Prepared<'_>, codes: &[&str]) -> Vec<Line> {
    let mut out = Vec::new();
    for level in [Level::Warning, Level::Info] {
        for n in p
            .compare
            .notices
            .iter()
            .filter(|n: &&Notice| n.level == level && codes.contains(&n.code))
        {
            out.push((
                level == Level::Warning,
                screen_words(&n.message),
                n.image_ids.clone(),
            ));
        }
    }
    out
}

/// 한눈 요약의 알림(결과 해석에 필요한 것만).
pub(crate) fn result_lines(p: &Prepared<'_>) -> Vec<Line> {
    let mut out = lines_of(p, RESULT_CODES);
    if !p.compare.bond.is_empty() {
        out.push((
            false,
            format!("접합면 지표 BIF·GPD는 {}", pg_compare::NOT_VERIFIED),
            Vec::new(),
        ));
    }
    out
}

/// 부록의 처리 기록(장비 정보 해석, 변환, 손으로 고친 것 등).
pub(crate) fn record_lines(p: &Prepared<'_>) -> Vec<Line> {
    let mut out = lines_of(p, RECORD_CODES);
    let mut note = |s: String| out.push((false, s, Vec::new()));
    let count = |f: &dyn Fn(&ImageRecord) -> bool| p.analyzed.iter().filter(|i| f(i)).count();
    let n = count(&|i| i.case_source == CaseSource::User);
    if n > 0 {
        note(format!(
            "CASE를 장비 정보가 아니라 사용자가 정한 이미지가 {n}장 있습니다."
        ));
    }
    let n = count(&|i| i.case == Some(Case::Two) && i.tilt_correction == TiltCorrection::Unknown);
    if n > 0 {
        note(format!(
            "CASE 2 이미지 가운데 장비가 높이를 보정했는지 알 수 없는 이미지가 {n}장 있습니다. 보정되지 않은 것으로 보고 세로를 1/sin 52°배 했습니다('장비 보정 여부 미확인')."
        ));
    }
    let n = count(&|i| i.tilt_correction == TiltCorrection::AppliedByUser);
    if n > 0 {
        note(format!(
            "장비가 높이를 이미 보정했다고 사용자가 답한 이미지가 {n}장 있습니다. 세로를 다시 늘리지 않았습니다."
        ));
    }
    let n = count(&|i| !i.cut_edges.is_empty());
    if n > 0 {
        note(format!(
            "'Cu 내부를 자른 변'을 사용자가 고른 이미지가 {n}장 있습니다. 그 변에서 끝난 절편은 ½로 세고, 그 변에 닿은 grain은 평균 ECD에서 뺐습니다."
        ));
    }
    let n = count(&|i| matches!(i.pixel_source, PixelSource::User { .. }));
    if n > 0 {
        note(format!(
            "픽셀 크기를 사용자가 직접 넣은 이미지가 {n}장 있습니다(아래 표에 입력값과 출처를 적었습니다)."
        ));
    }
    let n = count(&|i| i.source.converted_window.is_some());
    if n > 0 {
        note(format!(
            "16비트 TIFF {n}장은 백분위 창으로 8비트로 바꿔 분석했습니다."
        ));
    }
    let n = count(&|i| i.source.pages > 1);
    if n > 0 {
        note(format!(
            "여러 쪽 TIFF {n}장은 축소판이 아닌 첫 쪽만 분석했습니다."
        ));
    }
    let n = p
        .input
        .images
        .iter()
        .filter(|i| i.source.duplicate_of.is_some())
        .count();
    if n > 0 {
        note(format!(
            "내용까지 같은 파일이 있는 이미지가 {n}장 있습니다(아래 표의 '파일'에 적었습니다)."
        ));
    }
    out
}
