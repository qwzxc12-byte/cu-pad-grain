//! [`ReportInput`]의 JSON 읽기·쓰기. pg_session이 보고서 자료를 JSON으로 넘길 때 쓴다.
//!
//! # 모양 (`schema_version` 1)
//! ```text
//! {
//!   "schema_version": 1,
//!   "header": {"title", "author", "memo", "created_at", "program_version"},
//!   "confirmed_at": "2026-11-27 14:05",
//!   "compare": {"condition_order": ["A","B"], "reference": "A" | null,
//!               "group_references": [{"case": "case1", "position": "upper", "condition": "B"}],
//!               "bond_references": [{"case": "case1", "condition": "B"}], "pixel_tolerance": 0.05},
//!   "case_settings": [{"case": "case1", "settings": <pg_pipeline Settings JSON>, "version_label": "기본 설정"}],
//!   "images": [{
//!     "id", "file_name", "folder", "condition", "case": "case1" | "case2" | null, "case_source": "auto" | "user",
//!     "analysis": "grain" | "joint" (없으면 pad_kind에 따라: pair면 joint),
//!     "tilt_correction": {"kind": "not_applied" | "applied" | "unknown", "angle_deg": 0},
//!     "view_angle_deg", "view_angle_source", "vertical_target", "vertical_device", "vertical_scale",
//!     "pixel_w_nm", "pixel_h_nm", "pixel_source": {"kind": "metadata" | "user", "note": ""},
//!     (metadata의 note는 장비 정보 원문과 단위 해석 '잠정'. 분석하지 않은 이미지는 pixel 값이 0이면 '-'로 적는다)
//!     "capture": {"acquired_at", "instrument", "beam", "voltage_v", "current_a", "stage_tilt_deg", "stage_tilt_raw",
//!                 "scan_rotation_deg"},
//!     "source": {"format": "TIFF" | "PNG" | "JPEG"(없으면 TIFF), "width", "height", "bits", "converted_window": [0.1, 99.9] | null,
//!                "pages", "databar_px", "duplicate_of"},
//!     "analysis_width", "analysis_height", "pad_kind": "single" | "pair", "review_note", "pad_edited",
//!     "region_source": "cu_roi_auto" | "cu_roi_edited" | "pad_auto" | "pad_edited" | "full_image"
//!                      (없으면 pad_edited에 따라 cu_roi_auto·cu_roi_edited),
//!     "outline_auto": [[x, y], ...], "outline_used": [[x, y], ...],
//!     "bond_line": "auto" | "confirmed" | "manual" | "candidate"(후보만 있고 확인 안 함) | null, "bond_line_auto": [[x, y], [x, y]] | null, "bond_line_used": ...,
//!     "exclusion": null | {"kind": "user" | "unsupported", "reason_code", "reason", "note", "at"},
//!     "parts": [{"position": "single" | "upper" | "lower", "combined_nm", "horizontal_nm", "vertical_nm",
//!                "h_intercepts", "v_intercepts", "h_length_nm", "v_length_nm", "mean_ecd_nm", "area_weighted_ecd_nm", "grain_count",
//!                "grains": {"label": [...], "area_nm2": [...], "ecd_nm": [...], "cut": [...]},
//!                "intercepts": {"direction": ["h" | "v", ...], "line": [...], "length_nm": [...], "weight": [...]}}],
//!     "bond": null | {"bridge_length_nm", "overlap_length_nm", "depth_sum_nm", "depth_count", "upper_ecd_sum_nm",
//!                     "upper_ecd_count", "lower_ecd_sum_nm", "lower_ecd_count", "min_bridge_nm",
//!                     "void_count": 3 | null(확정 계면 void 수), "pore_count": 2 | null(확정 주변 pore 수),
//!                     "void_coverage": 1.0 | null(void 검토 범위),
//!                     "void_length_nm": 120 | null, "void_length_with_suspected_nm": 160 | null(IVL 분자),
//!                     "voids": [{"grade": "confirmed" | "suspected", "x_center_nm", "width_nm", "thickness_nm",
//!                                "area_nm2", "interface": true | false | null(계면 void인지)}]},
//!     "figure": null | {"width", "height", "gray_b64": "<base64>",
//!                       "boundary_b64": "<base64, 화소마다 1바이트>" 또는 "boundary_runs": [0의 개수, 1의 개수, 0의 개수, ...]}
//!   }]
//! }
//! ```
//! - 모르는 키는 읽지 않고 넘어간다(없어진 절차의 키 `result_version`, `blind_events`, `changes`,
//!   `previous_versions`, `manual_records`, `case_settings[].accepted`, `cd_nm` 등이 남아 있어도 된다).
//! - 없는 키는 기본값(빈 글자, 0, false, null)으로 읽는다. 다만 `images[].id`·`condition`처럼 꼭 필요한 값과
//!   종류가 틀린 값(수 칸의 글자 등)은 [`ReportError::Json`]으로 돌려준다(위치를 `images[3].parts[0]` 꼴로 적는다).
//! - 미산출 값은 `null`로 쓴다. 그림의 바이트 길이는 `width × height`와 같아야 한다.
//! - [`ReportInput::to_json`]으로 쓴 값을 [`ReportInput::from_json`]으로 읽으면 같은 자료가 된다.

use pg_base::encode::{base64_decode, base64_encode};
use pg_base::{Obj, Value};
use pg_compare::{BondLineSource, Case, Position};
use pg_pipeline::Settings;

use crate::model::*;
use crate::{MAX_FIGURE_PIXELS, ReportError};

/// 이 모듈이 쓰는 스키마 버전.
pub const SCHEMA_VERSION: u64 = 1;

type R<T> = Result<T, ReportError>;

fn err(path: &str, reason: impl Into<String>) -> ReportError {
    ReportError::Json {
        path: path.to_string(),
        reason: reason.into(),
    }
}

fn sub(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_string()
    } else {
        format!("{path}.{key}")
    }
}

fn idx(path: &str, i: usize) -> String {
    format!("{path}[{i}]")
}

fn field<'v>(v: &'v Value, key: &str) -> Option<&'v Value> {
    v.get(key).filter(|x| !x.is_null())
}

fn obj<'v>(v: &'v Value, path: &str) -> R<&'v Value> {
    if v.as_object().is_some() {
        Ok(v)
    } else {
        Err(err(path, "객체가 아닙니다."))
    }
}

fn s(v: &Value, key: &str, path: &str) -> R<String> {
    match field(v, key) {
        None => Ok(String::new()),
        Some(x) => x
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| err(&sub(path, key), "글자가 아닙니다.")),
    }
}

fn req_s(v: &Value, key: &str, path: &str) -> R<String> {
    match field(v, key) {
        None => Err(err(&sub(path, key), "값이 없습니다.")),
        Some(x) => x
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| err(&sub(path, key), "글자가 아닙니다.")),
    }
}

fn os(v: &Value, key: &str, path: &str) -> R<Option<String>> {
    match field(v, key) {
        None => Ok(None),
        Some(x) => x
            .as_str()
            .map(|s| Some(s.to_string()))
            .ok_or_else(|| err(&sub(path, key), "글자가 아닙니다.")),
    }
}

fn of(v: &Value, key: &str, path: &str) -> R<Option<f64>> {
    match field(v, key) {
        None => Ok(None),
        Some(x) => x
            .as_f64()
            .map(Some)
            .ok_or_else(|| err(&sub(path, key), "수가 아닙니다.")),
    }
}

fn f(v: &Value, key: &str, path: &str, default: f64) -> R<f64> {
    Ok(of(v, key, path)?.unwrap_or(default))
}

fn ou(v: &Value, key: &str, path: &str) -> R<Option<u64>> {
    match field(v, key) {
        None => Ok(None),
        Some(x) => x
            .as_u64()
            .map(Some)
            .ok_or_else(|| err(&sub(path, key), "0 이상의 정수가 아닙니다.")),
    }
}

fn u(v: &Value, key: &str, path: &str) -> R<u64> {
    match field(v, key) {
        None => Ok(0),
        Some(x) => x
            .as_u64()
            .ok_or_else(|| err(&sub(path, key), "0 이상의 정수가 아닙니다.")),
    }
}

fn u32f(v: &Value, key: &str, path: &str) -> R<u32> {
    u32::try_from(u(v, key, path)?).map_err(|_| err(&sub(path, key), "수가 너무 큽니다."))
}

fn b(v: &Value, key: &str, path: &str) -> R<bool> {
    match field(v, key) {
        None => Ok(false),
        Some(x) => x
            .as_bool()
            .ok_or_else(|| err(&sub(path, key), "참/거짓이 아닙니다.")),
    }
}

fn arr<'v>(v: &'v Value, key: &str, path: &str) -> R<&'v [Value]> {
    match field(v, key) {
        None => Ok(&[]),
        Some(x) => x
            .as_array()
            .ok_or_else(|| err(&sub(path, key), "배열이 아닙니다.")),
    }
}

fn strs(v: &Value, key: &str, path: &str) -> R<Vec<String>> {
    let p = sub(path, key);
    arr(v, key, path)?
        .iter()
        .enumerate()
        .map(|(i, x)| {
            x.as_str()
                .map(str::to_string)
                .ok_or_else(|| err(&idx(&p, i), "글자가 아닙니다."))
        })
        .collect()
}

fn case_from(code: &str, path: &str) -> R<Case> {
    match code {
        "case1" | "CASE 1" | "1" => Ok(Case::One),
        "case2" | "CASE 2" | "2" => Ok(Case::Two),
        _ => Err(err(
            path,
            format!("모르는 CASE '{code}'입니다(case1 또는 case2)."),
        )),
    }
}

fn req_case(v: &Value, key: &str, path: &str) -> R<Case> {
    let c = req_s(v, key, path)?;
    case_from(&c, &sub(path, key))
}

fn opt_case(v: &Value, key: &str, path: &str) -> R<Option<Case>> {
    match os(v, key, path)? {
        None => Ok(None),
        Some(c) => case_from(&c, &sub(path, key)).map(Some),
    }
}

fn position_from(code: &str, path: &str) -> R<Position> {
    match code {
        "single" => Ok(Position::Single),
        "upper" => Ok(Position::Upper),
        "lower" => Ok(Position::Lower),
        _ => Err(err(
            path,
            format!("모르는 pad 위치 '{code}'입니다(single, upper, lower)."),
        )),
    }
}

fn bond_line_from(code: &str, path: &str) -> R<BondLineSource> {
    match code {
        "auto" => Ok(BondLineSource::Auto),
        "confirmed" => Ok(BondLineSource::Confirmed),
        "manual" => Ok(BondLineSource::Manual),
        _ => Err(err(
            path,
            format!("모르는 접합선 방법 '{code}'입니다(auto, confirmed, manual)."),
        )),
    }
}

fn settings_from(v: Option<&Value>, path: &str) -> R<Settings> {
    match v {
        None => Ok(Settings::default()),
        Some(x) => Settings::from_json(x).map_err(|e| err(path, e.to_string())),
    }
}

fn point(v: &Value, path: &str) -> R<[f64; 2]> {
    match v.as_array() {
        Some([x, y]) => match (x.as_f64(), y.as_f64()) {
            (Some(x), Some(y)) => Ok([x, y]),
            _ => Err(err(path, "점 좌표가 수가 아닙니다.")),
        },
        _ => Err(err(path, "점은 [x, y] 꼴이어야 합니다.")),
    }
}

fn points(v: &Value, key: &str, path: &str) -> R<Vec<[f64; 2]>> {
    let p = sub(path, key);
    arr(v, key, path)?
        .iter()
        .enumerate()
        .map(|(i, x)| point(x, &idx(&p, i)))
        .collect()
}

fn line(v: &Value, key: &str, path: &str) -> R<Option<[[f64; 2]; 2]>> {
    match field(v, key) {
        None => Ok(None),
        Some(_) => {
            let pts = points(v, key, path)?;
            match pts.as_slice() {
                [a, b] => Ok(Some([*a, *b])),
                _ => Err(err(
                    &sub(path, key),
                    "선은 두 끝점 [[x, y], [x, y]]이어야 합니다.",
                )),
            }
        }
    }
}

fn col_f(v: &Value, key: &str, path: &str) -> R<Vec<f64>> {
    let p = sub(path, key);
    arr(v, key, path)?
        .iter()
        .enumerate()
        .map(|(i, x)| x.as_f64().ok_or_else(|| err(&idx(&p, i), "수가 아닙니다.")))
        .collect()
}

fn col_u32(v: &Value, key: &str, path: &str) -> R<Vec<u32>> {
    let p = sub(path, key);
    arr(v, key, path)?
        .iter()
        .enumerate()
        .map(|(i, x)| {
            x.as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| err(&idx(&p, i), "0 이상의 정수가 아닙니다."))
        })
        .collect()
}

fn col_bool(v: &Value, key: &str, path: &str) -> R<Vec<bool>> {
    let p = sub(path, key);
    arr(v, key, path)?
        .iter()
        .enumerate()
        .map(|(i, x)| {
            x.as_bool()
                .ok_or_else(|| err(&idx(&p, i), "참/거짓이 아닙니다."))
        })
        .collect()
}

fn same_len(path: &str, lens: &[usize]) -> R<usize> {
    let n = lens.first().copied().unwrap_or(0);
    if lens.iter().any(|&l| l != n) {
        return Err(err(path, "열 배열의 길이가 서로 다릅니다."));
    }
    Ok(n)
}

fn grains_from(v: Option<&Value>, path: &str) -> R<Vec<GrainRecord>> {
    let Some(v) = v else { return Ok(Vec::new()) };
    obj(v, path)?;
    let label = col_u32(v, "label", path)?;
    let area = col_f(v, "area_nm2", path)?;
    let ecd = col_f(v, "ecd_nm", path)?;
    let cut = col_bool(v, "cut", path)?;
    let n = same_len(path, &[label.len(), area.len(), ecd.len(), cut.len()])?;
    Ok((0..n)
        .map(|i| GrainRecord {
            label: label[i],
            area_nm2: area[i],
            ecd_nm: ecd[i],
            cut: cut[i],
        })
        .collect())
}

fn intercepts_from(v: Option<&Value>, path: &str) -> R<Vec<InterceptRecord>> {
    let Some(v) = v else { return Ok(Vec::new()) };
    obj(v, path)?;
    let dp = sub(path, "direction");
    let dir: Vec<Direction> = arr(v, "direction", path)?
        .iter()
        .enumerate()
        .map(|(i, x)| match x.as_str() {
            Some("h") => Ok(Direction::Horizontal),
            Some("v") => Ok(Direction::Vertical),
            _ => Err(err(&idx(&dp, i), "방향은 \"h\" 또는 \"v\"여야 합니다.")),
        })
        .collect::<R<_>>()?;
    let line = col_u32(v, "line", path)?;
    let len = col_f(v, "length_nm", path)?;
    let w = col_f(v, "weight", path)?;
    let n = same_len(path, &[dir.len(), line.len(), len.len(), w.len()])?;
    Ok((0..n)
        .map(|i| InterceptRecord {
            direction: dir[i],
            line: line[i],
            length_nm: len[i],
            weight: w[i],
        })
        .collect())
}

fn part_from(v: &Value, path: &str) -> R<PartRecord> {
    obj(v, path)?;
    let position = position_from(&req_s(v, "position", path)?, &sub(path, "position"))?;
    Ok(PartRecord {
        position,
        combined_nm: of(v, "combined_nm", path)?,
        horizontal_nm: of(v, "horizontal_nm", path)?,
        vertical_nm: of(v, "vertical_nm", path)?,
        h_intercepts: f(v, "h_intercepts", path, 0.0)?,
        v_intercepts: f(v, "v_intercepts", path, 0.0)?,
        h_length_nm: f(v, "h_length_nm", path, 0.0)?,
        v_length_nm: f(v, "v_length_nm", path, 0.0)?,
        mean_ecd_nm: of(v, "mean_ecd_nm", path)?,
        area_weighted_ecd_nm: of(v, "area_weighted_ecd_nm", path)?,
        grain_count: u(v, "grain_count", path)?,
        grains: grains_from(field(v, "grains"), &sub(path, "grains"))?,
        intercepts: intercepts_from(field(v, "intercepts"), &sub(path, "intercepts"))?,
    })
}

fn figure_from(v: &Value, path: &str) -> R<Figure> {
    obj(v, path)?;
    let width = u32f(v, "width", path)?;
    let height = u32f(v, "height", path)?;
    let n = u64::from(width) * u64::from(height);
    if width == 0 || height == 0 || n > MAX_FIGURE_PIXELS {
        return Err(err(path, "그림 크기가 0이거나 너무 큽니다."));
    }
    let gray_text = req_s(v, "gray_b64", path)?;
    // base64 4글자 = 3바이트이므로 길이로 먼저 거른다.
    if (gray_text.len() as u64) / 4 * 3 > n + 3 {
        return Err(err(
            &sub(path, "gray_b64"),
            "회색 영상 길이가 그림 크기보다 깁니다.",
        ));
    }
    let gray = base64_decode(&gray_text).map_err(|e| err(&sub(path, "gray_b64"), e.to_string()))?;
    if gray.len() as u64 != n {
        return Err(err(
            &sub(path, "gray_b64"),
            "회색 영상 길이가 가로×세로와 다릅니다.",
        ));
    }
    let boundary = if let Some(t) = os(v, "boundary_b64", path)? {
        if (t.len() as u64) / 4 * 3 > n + 3 {
            return Err(err(
                &sub(path, "boundary_b64"),
                "경계 마스크 길이가 그림 크기보다 깁니다.",
            ));
        }
        let m = base64_decode(&t).map_err(|e| err(&sub(path, "boundary_b64"), e.to_string()))?;
        if m.len() as u64 != n {
            return Err(err(
                &sub(path, "boundary_b64"),
                "경계 마스크 길이가 가로×세로와 다릅니다.",
            ));
        }
        m
    } else if field(v, "boundary_runs").is_some() {
        let p = sub(path, "boundary_runs");
        let runs = arr(v, "boundary_runs", path)?;
        let mut total: u64 = 0;
        let mut lens = Vec::with_capacity(runs.len());
        for (i, r) in runs.iter().enumerate() {
            let l = r
                .as_u64()
                .ok_or_else(|| err(&idx(&p, i), "0 이상의 정수가 아닙니다."))?;
            total = total.saturating_add(l);
            if total > n {
                return Err(err(&p, "구간 길이의 합이 가로×세로보다 큽니다."));
            }
            lens.push(l);
        }
        if total != n {
            return Err(err(&p, "구간 길이의 합이 가로×세로와 다릅니다."));
        }
        let mut m = Vec::with_capacity(n as usize);
        for (i, l) in lens.iter().enumerate() {
            m.extend(std::iter::repeat_n(u8::from(i % 2 == 1), *l as usize));
        }
        m
    } else {
        Vec::new()
    };
    Ok(Figure {
        width,
        height,
        gray,
        boundary,
    })
}

fn exclusion_from(v: &Value, path: &str) -> R<Exclusion> {
    obj(v, path)?;
    let kind = match s(v, "kind", path)?.as_str() {
        "" | "user" => ExclusionKind::User,
        "unsupported" => ExclusionKind::Unsupported,
        k => {
            return Err(err(
                &sub(path, "kind"),
                format!("모르는 제외 종류 '{k}'입니다(user, unsupported)."),
            ));
        }
    };
    Ok(Exclusion {
        kind,
        reason_code: s(v, "reason_code", path)?,
        reason: s(v, "reason", path)?,
        note: s(v, "note", path)?,
        at: s(v, "at", path)?,
    })
}

fn image_from(v: &Value, path: &str) -> R<ImageRecord> {
    obj(v, path)?;
    let mut im = ImageRecord::new(
        req_s(v, "id", path)?,
        s(v, "file_name", path)?,
        req_s(v, "condition", path)?,
    );
    im.folder = s(v, "folder", path)?;
    im.case = opt_case(v, "case", path)?;
    im.case_source = match s(v, "case_source", path)?.as_str() {
        "" | "auto" => CaseSource::Auto,
        "user" => CaseSource::User,
        k => {
            return Err(err(
                &sub(path, "case_source"),
                format!("모르는 값 '{k}'입니다(auto, user)."),
            ));
        }
    };
    if let Some(tc) = field(v, "tilt_correction") {
        let p = sub(path, "tilt_correction");
        obj(tc, &p)?;
        im.tilt_correction = match s(tc, "kind", &p)?.as_str() {
            "" | "not_applied" => TiltCorrection::NotApplied,
            "applied" => TiltCorrection::Applied {
                angle_deg: f(tc, "angle_deg", &p, 0.0)?,
            },
            "applied_by_user" => TiltCorrection::AppliedByUser,
            "unknown" => TiltCorrection::Unknown,
            k => {
                return Err(err(
                    &sub(&p, "kind"),
                    format!(
                        "모르는 값 '{k}'입니다(not_applied, applied, applied_by_user, unknown)."
                    ),
                ));
            }
        };
    }
    im.tilt_source = s(v, "tilt_source", path)?;
    im.tilt_basis = s(v, "tilt_basis", path)?;
    im.view_angle_deg = of(v, "view_angle_deg", path)?;
    im.view_angle_source = s(v, "view_angle_source", path)?;
    im.vertical_target = of(v, "vertical_target", path)?;
    im.vertical_device = of(v, "vertical_device", path)?;
    im.pixel_base_nm = of(v, "pixel_base_nm", path)?;
    im.pixel_recorded_w_nm = of(v, "pixel_recorded_w_nm", path)?;
    im.pixel_recorded_h_nm = of(v, "pixel_recorded_h_nm", path)?;
    im.vertical_scale = f(v, "vertical_scale", path, 1.0)?;
    im.pixel_w_nm = f(v, "pixel_w_nm", path, 0.0)?;
    im.pixel_h_nm = f(v, "pixel_h_nm", path, im.pixel_w_nm)?;
    if let Some(ps) = field(v, "pixel_source") {
        let p = sub(path, "pixel_source");
        obj(ps, &p)?;
        im.pixel_source = match s(ps, "kind", &p)?.as_str() {
            "" | "metadata" => {
                im.pixel_note = s(ps, "note", &p)?;
                PixelSource::Metadata
            }
            "user" => PixelSource::User {
                note: s(ps, "note", &p)?,
            },
            k => {
                return Err(err(
                    &sub(&p, "kind"),
                    format!("모르는 값 '{k}'입니다(metadata, user)."),
                ));
            }
        };
    }
    if let Some(c) = field(v, "capture") {
        let p = sub(path, "capture");
        obj(c, &p)?;
        im.capture = CaptureInfo {
            acquired_at: os(c, "acquired_at", &p)?,
            instrument: os(c, "instrument", &p)?,
            beam: os(c, "beam", &p)?,
            voltage_v: of(c, "voltage_v", &p)?,
            current_a: of(c, "current_a", &p)?,
            stage_tilt_deg: of(c, "stage_tilt_deg", &p)?,
            stage_tilt_raw: os(c, "stage_tilt_raw", &p)?,
            scan_rotation_deg: of(c, "scan_rotation_deg", &p)?,
        };
    }
    if let Some(sr) = field(v, "source") {
        let p = sub(path, "source");
        obj(sr, &p)?;
        let window = match field(sr, "converted_window") {
            None => None,
            Some(_) => {
                let w = col_f(sr, "converted_window", &p)?;
                match w.as_slice() {
                    [a, b] => Some((*a, *b)),
                    _ => {
                        return Err(err(
                            &sub(&p, "converted_window"),
                            "[아래 %, 위 %] 꼴이어야 합니다.",
                        ));
                    }
                }
            }
        };
        im.source = SourceInfo {
            format: os(sr, "format", &p)?.unwrap_or_default(),
            width: u32f(sr, "width", &p)?,
            height: u32f(sr, "height", &p)?,
            bits: u16::try_from(u(sr, "bits", &p)?)
                .map_err(|_| err(&sub(&p, "bits"), "수가 너무 큽니다."))?,
            converted_window: window,
            pages: u32f(sr, "pages", &p)?,
            databar_px: u32f(sr, "databar_px", &p)?,
            duplicate_of: os(sr, "duplicate_of", &p)?,
        };
    }
    im.analysis_width = u32f(v, "analysis_width", path)?;
    im.analysis_height = u32f(v, "analysis_height", path)?;
    im.pad_kind = match s(v, "pad_kind", path)?.as_str() {
        "" | "single" => PadKind::Single,
        "pair" => PadKind::Pair,
        k => {
            return Err(err(
                &sub(path, "pad_kind"),
                format!("모르는 값 '{k}'입니다(single, pair)."),
            ));
        }
    };
    // 이 칸이 없으면 pad 유형으로 정한다(접합 쌍 = 분석 2).
    im.analysis = match os(v, "analysis", path)?.as_deref() {
        None | Some("") => match im.pad_kind {
            PadKind::Single => AnalysisKind::Grain,
            PadKind::Pair => AnalysisKind::Joint,
        },
        Some(c) => AnalysisKind::from_code(c).ok_or_else(|| {
            err(
                &sub(path, "analysis"),
                format!("모르는 값 '{c}'입니다(grain, joint)."),
            )
        })?,
    };
    im.review_note = s(v, "review_note", path)?;
    im.pad_edited = b(v, "pad_edited", path)?;
    // 이 칸이 없으면 Cu 자동 ROI로 본다(고쳤으면 'ROI 수동 수정').
    im.region_source = match os(v, "region_source", path)?.as_deref() {
        None | Some("") if im.pad_edited => RegionSource::CuRoiEdited,
        None | Some("") => RegionSource::CuRoiAuto,
        Some(c) => RegionSource::from_code(c).ok_or_else(|| {
            err(
                &sub(path, "region_source"),
                format!(
                    "모르는 값 '{c}'입니다(pad_auto, pad_edited, cu_roi_auto, cu_roi_edited, full_image)."
                ),
            )
        })?,
    };
    im.outline_auto = points(v, "outline_auto", path)?;
    im.outline_used = points(v, "outline_used", path)?;
    let cp = sub(path, "cut_edges");
    im.cut_edges = arr(v, "cut_edges", path)?
        .iter()
        .enumerate()
        .map(|(i, x)| {
            x.as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(|| err(&idx(&cp, i), "0 이상의 정수가 아닙니다."))
        })
        .collect::<R<_>>()?;
    im.bond_line = match os(v, "bond_line", path)?.as_deref() {
        None => None,
        Some("candidate") => {
            im.bond_line_candidate = true;
            None
        }
        Some(c) => Some(bond_line_from(c, &sub(path, "bond_line"))?),
    };
    im.bond_line_auto = line(v, "bond_line_auto", path)?;
    im.bond_line_used = line(v, "bond_line_used", path)?;
    im.exclusion = match field(v, "exclusion") {
        None => None,
        Some(x) => Some(exclusion_from(x, &sub(path, "exclusion"))?),
    };
    let pp = sub(path, "parts");
    im.parts = arr(v, "parts", path)?
        .iter()
        .enumerate()
        .map(|(i, x)| part_from(x, &idx(&pp, i)))
        .collect::<R<_>>()?;
    im.bond =
        match field(v, "bond") {
            None => None,
            Some(x) => {
                let p = sub(path, "bond");
                obj(x, &p)?;
                Some(BondRecord {
                    bridge_length_nm: f(x, "bridge_length_nm", &p, 0.0)?,
                    overlap_length_nm: f(x, "overlap_length_nm", &p, 0.0)?,
                    depth_sum_nm: f(x, "depth_sum_nm", &p, 0.0)?,
                    depth_count: u(x, "depth_count", &p)?,
                    upper_ecd_sum_nm: f(x, "upper_ecd_sum_nm", &p, 0.0)?,
                    upper_ecd_count: u(x, "upper_ecd_count", &p)?,
                    lower_ecd_sum_nm: f(x, "lower_ecd_sum_nm", &p, 0.0)?,
                    lower_ecd_count: u(x, "lower_ecd_count", &p)?,
                    min_bridge_nm: f(x, "min_bridge_nm", &p, 0.0)?,
                    void_count: ou(x, "void_count", &p)?,
                    pore_count: ou(x, "pore_count", &p)?,
                    void_coverage: of(x, "void_coverage", &p)?,
                    void_length_nm: of(x, "void_length_nm", &p)?,
                    void_length_with_suspected_nm: of(x, "void_length_with_suspected_nm", &p)?,
                    voids: list(x, "voids", &p, |y, q| {
                        obj(y, q)?;
                        let grade = match os(y, "grade", q)?.as_deref() {
                            None | Some("") => VoidKind::Confirmed,
                            Some(c) => VoidKind::from_code(c).ok_or_else(|| {
                                err(
                                    &sub(q, "grade"),
                                    format!("모르는 값 '{c}'입니다(confirmed, suspected)."),
                                )
                            })?,
                        };
                        Ok(VoidRecord {
                            grade,
                            x_center_nm: f(y, "x_center_nm", q, 0.0)?,
                            width_nm: f(y, "width_nm", q, 0.0)?,
                            thickness_nm: f(y, "thickness_nm", q, 0.0)?,
                            area_nm2: f(y, "area_nm2", q, 0.0)?,
                            interface: match field(y, "interface") {
                                None => None,
                                Some(z) => Some(z.as_bool().ok_or_else(|| {
                                    err(&sub(q, "interface"), "참/거짓이 아닙니다.")
                                })?),
                            },
                        })
                    })?,
                })
            }
        };
    im.figure = match field(v, "figure") {
        None => None,
        Some(x) => Some(figure_from(x, &sub(path, "figure"))?),
    };
    Ok(im)
}

fn setup_from(v: Option<&Value>, path: &str) -> R<CompareSetup> {
    let Some(v) = v else {
        return Ok(CompareSetup::default());
    };
    obj(v, path)?;
    let gp = sub(path, "group_references");
    let group_references = arr(v, "group_references", path)?
        .iter()
        .enumerate()
        .map(|(i, x)| {
            let p = idx(&gp, i);
            Ok((
                req_case(x, "case", &p)?,
                position_from(&req_s(x, "position", &p)?, &sub(&p, "position"))?,
                req_s(x, "condition", &p)?,
            ))
        })
        .collect::<R<_>>()?;
    let bp = sub(path, "bond_references");
    let bond_references = arr(v, "bond_references", path)?
        .iter()
        .enumerate()
        .map(|(i, x)| {
            let p = idx(&bp, i);
            Ok((req_case(x, "case", &p)?, req_s(x, "condition", &p)?))
        })
        .collect::<R<_>>()?;
    Ok(CompareSetup {
        condition_order: strs(v, "condition_order", path)?,
        reference: os(v, "reference", path)?,
        group_references,
        bond_references,
        pixel_tolerance: f(v, "pixel_tolerance", path, 0.05)?,
    })
}

fn list<T>(v: &Value, key: &str, path: &str, fun: impl Fn(&Value, &str) -> R<T>) -> R<Vec<T>> {
    let p = sub(path, key);
    arr(v, key, path)?
        .iter()
        .enumerate()
        .map(|(i, x)| fun(x, &idx(&p, i)))
        .collect()
}

impl ReportInput {
    /// JSON 글자에서 읽는다.
    pub fn from_json_str(text: &str) -> Result<ReportInput, ReportError> {
        let v = Value::parse(text).map_err(|e| err("", e.to_string()))?;
        ReportInput::from_json(&v)
    }

    /// JSON 값에서 읽는다(모양은 [모듈 설명](crate::json)).
    pub fn from_json(v: &Value) -> Result<ReportInput, ReportError> {
        obj(v, "")?;
        if let Some(sv) = field(v, "schema_version") {
            let n = sv
                .as_u64()
                .ok_or_else(|| err("schema_version", "0 이상의 정수가 아닙니다."))?;
            if n > SCHEMA_VERSION {
                return Err(err(
                    "schema_version",
                    format!(
                        "이 프로그램이 읽을 수 있는 버전({SCHEMA_VERSION})보다 새 자료({n})입니다."
                    ),
                ));
            }
        }
        let header = match field(v, "header") {
            None => ReportHeader::default(),
            Some(h) => {
                obj(h, "header")?;
                ReportHeader {
                    title: s(h, "title", "header")?,
                    author: s(h, "author", "header")?,
                    memo: s(h, "memo", "header")?,
                    created_at: s(h, "created_at", "header")?,
                    program_version: s(h, "program_version", "header")?,
                }
            }
        };
        let case_settings = list(v, "case_settings", "", |x, p| {
            obj(x, p)?;
            Ok(CaseSettings {
                case: req_case(x, "case", p)?,
                settings: settings_from(field(x, "settings"), &sub(p, "settings"))?,
                version_label: s(x, "version_label", p)?,
            })
        })?;
        let images = list(v, "images", "", image_from)?;
        Ok(ReportInput {
            header,
            confirmed_at: s(v, "confirmed_at", "")?,
            compare: setup_from(field(v, "compare"), "compare")?,
            case_settings,
            images,
        })
    }

    /// JSON 값으로 쓴다([`ReportInput::from_json`]이 읽는 모양).
    pub fn to_json(&self) -> Value {
        let h = &self.header;
        Obj::new()
            .put("schema_version", SCHEMA_VERSION)
            .put(
                "header",
                Obj::new()
                    .put("title", h.title.as_str())
                    .put("author", h.author.as_str())
                    .put("memo", h.memo.as_str())
                    .put("created_at", h.created_at.as_str())
                    .put("program_version", h.program_version.as_str())
                    .build(),
            )
            .put("confirmed_at", self.confirmed_at.as_str())
            .put("compare", setup_json(&self.compare))
            .put(
                "case_settings",
                Value::Arr(
                    self.case_settings
                        .iter()
                        .map(|c| {
                            Obj::new()
                                .put("case", c.case.code())
                                .put("settings", c.settings.to_json())
                                .put("version_label", c.version_label.as_str())
                                .build()
                        })
                        .collect(),
                ),
            )
            .put(
                "images",
                Value::Arr(self.images.iter().map(image_json).collect()),
            )
            .build()
    }
}

fn setup_json(c: &CompareSetup) -> Value {
    Obj::new()
        .put(
            "condition_order",
            Value::Arr(c.condition_order.iter().map(Value::from).collect()),
        )
        .put("reference", c.reference.as_deref())
        .put(
            "group_references",
            Value::Arr(
                c.group_references
                    .iter()
                    .map(|(k, p, n)| {
                        Obj::new()
                            .put("case", k.code())
                            .put("position", p.code())
                            .put("condition", n.as_str())
                            .build()
                    })
                    .collect(),
            ),
        )
        .put(
            "bond_references",
            Value::Arr(
                c.bond_references
                    .iter()
                    .map(|(k, n)| {
                        Obj::new()
                            .put("case", k.code())
                            .put("condition", n.as_str())
                            .build()
                    })
                    .collect(),
            ),
        )
        .put("pixel_tolerance", c.pixel_tolerance)
        .build()
}

fn pts_json(p: &[[f64; 2]]) -> Value {
    Value::Arr(
        p.iter()
            .map(|q| Value::Arr(vec![Value::Num(q[0]), Value::Num(q[1])]))
            .collect(),
    )
}

fn image_json(im: &ImageRecord) -> Value {
    let tilt = match im.tilt_correction {
        TiltCorrection::NotApplied => Obj::new().put("kind", "not_applied").build(),
        TiltCorrection::Applied { angle_deg } => Obj::new()
            .put("kind", "applied")
            .put("angle_deg", angle_deg)
            .build(),
        TiltCorrection::AppliedByUser => Obj::new().put("kind", "applied_by_user").build(),
        TiltCorrection::Unknown => Obj::new().put("kind", "unknown").build(),
    };
    let pixel_source = match &im.pixel_source {
        PixelSource::Metadata => Obj::new()
            .put("kind", "metadata")
            .put("note", im.pixel_note.as_str())
            .build(),
        PixelSource::User { note } => Obj::new()
            .put("kind", "user")
            .put("note", note.as_str())
            .build(),
    };
    let c = &im.capture;
    let sr = &im.source;
    Obj::new()
        .put("id", im.id.as_str())
        .put("file_name", im.file_name.as_str())
        .put("folder", im.folder.as_str())
        .put("condition", im.condition.as_str())
        .put("case", im.case.map(Case::code))
        .put(
            "case_source",
            match im.case_source {
                CaseSource::Auto => "auto",
                CaseSource::User => "user",
            },
        )
        .put("analysis", im.analysis.code())
        .put("tilt_correction", tilt)
        .put("tilt_source", im.tilt_source.as_str())
        .put("tilt_basis", im.tilt_basis.as_str())
        .put("view_angle_deg", im.view_angle_deg)
        .put("view_angle_source", im.view_angle_source.as_str())
        .put("vertical_target", im.vertical_target)
        .put("vertical_device", im.vertical_device)
        .put("pixel_base_nm", im.pixel_base_nm)
        .put("pixel_recorded_w_nm", im.pixel_recorded_w_nm)
        .put("pixel_recorded_h_nm", im.pixel_recorded_h_nm)
        .put("vertical_scale", im.vertical_scale)
        .put("pixel_w_nm", im.pixel_w_nm)
        .put("pixel_h_nm", im.pixel_h_nm)
        .put("pixel_source", pixel_source)
        .put(
            "capture",
            Obj::new()
                .put("acquired_at", c.acquired_at.as_deref())
                .put("instrument", c.instrument.as_deref())
                .put("beam", c.beam.as_deref())
                .put("voltage_v", c.voltage_v)
                .put("current_a", c.current_a)
                .put("stage_tilt_deg", c.stage_tilt_deg)
                .put("stage_tilt_raw", c.stage_tilt_raw.as_deref())
                .put("scan_rotation_deg", c.scan_rotation_deg)
                .build(),
        )
        .put(
            "source",
            Obj::new()
                .put("format", sr.format.as_str())
                .put("width", sr.width)
                .put("height", sr.height)
                .put("bits", sr.bits)
                .put(
                    "converted_window",
                    sr.converted_window
                        .map(|(a, b)| Value::Arr(vec![Value::Num(a), Value::Num(b)])),
                )
                .put("pages", sr.pages)
                .put("databar_px", sr.databar_px)
                .put("duplicate_of", sr.duplicate_of.as_deref())
                .build(),
        )
        .put("analysis_width", im.analysis_width)
        .put("analysis_height", im.analysis_height)
        .put(
            "pad_kind",
            match im.pad_kind {
                PadKind::Single => "single",
                PadKind::Pair => "pair",
            },
        )
        .put("review_note", im.review_note.as_str())
        .put("pad_edited", im.pad_edited)
        .put("region_source", im.region_source.code())
        .put("outline_auto", pts_json(&im.outline_auto))
        .put("outline_used", pts_json(&im.outline_used))
        .put("cut_edges", im.cut_edges.clone())
        .put(
            "bond_line",
            match im.bond_line {
                Some(b) => Some(b.code()),
                None if im.bond_line_candidate => Some("candidate"),
                None => None,
            },
        )
        .put("bond_line_auto", im.bond_line_auto.map(|l| pts_json(&l)))
        .put("bond_line_used", im.bond_line_used.map(|l| pts_json(&l)))
        .put(
            "exclusion",
            im.exclusion.as_ref().map(|x| {
                Obj::new()
                    .put(
                        "kind",
                        match x.kind {
                            ExclusionKind::User => "user",
                            ExclusionKind::Unsupported => "unsupported",
                        },
                    )
                    .put("reason_code", x.reason_code.as_str())
                    .put("reason", x.reason.as_str())
                    .put("note", x.note.as_str())
                    .put("at", x.at.as_str())
                    .build()
            }),
        )
        .put(
            "parts",
            Value::Arr(im.parts.iter().map(part_json).collect()),
        )
        .put(
            "bond",
            im.bond.as_ref().map(|b| {
                Obj::new()
                    .put("bridge_length_nm", b.bridge_length_nm)
                    .put("overlap_length_nm", b.overlap_length_nm)
                    .put("depth_sum_nm", b.depth_sum_nm)
                    .put("depth_count", b.depth_count)
                    .put("upper_ecd_sum_nm", b.upper_ecd_sum_nm)
                    .put("upper_ecd_count", b.upper_ecd_count)
                    .put("lower_ecd_sum_nm", b.lower_ecd_sum_nm)
                    .put("lower_ecd_count", b.lower_ecd_count)
                    .put("min_bridge_nm", b.min_bridge_nm)
                    .put("void_count", b.void_count)
                    .put("pore_count", b.pore_count)
                    .put("void_coverage", b.void_coverage)
                    .put("void_length_nm", b.void_length_nm)
                    .put(
                        "void_length_with_suspected_nm",
                        b.void_length_with_suspected_nm,
                    )
                    .put(
                        "voids",
                        Value::Arr(
                            b.voids
                                .iter()
                                .map(|v| {
                                    Obj::new()
                                        .put("grade", v.grade.code())
                                        .put("x_center_nm", v.x_center_nm)
                                        .put("width_nm", v.width_nm)
                                        .put("thickness_nm", v.thickness_nm)
                                        .put("area_nm2", v.area_nm2)
                                        .put("interface", v.interface)
                                        .build()
                                })
                                .collect(),
                        ),
                    )
                    .build()
            }),
        )
        .put(
            "figure",
            im.figure.as_ref().map(|fg| {
                let mut o = Obj::new()
                    .put("width", fg.width)
                    .put("height", fg.height)
                    .put("gray_b64", base64_encode(&fg.gray));
                if !fg.boundary.is_empty() {
                    o = o.put("boundary_b64", base64_encode(&fg.boundary));
                }
                o.build()
            }),
        )
        .build()
}

fn part_json(p: &PartRecord) -> Value {
    Obj::new()
        .put("position", p.position.code())
        .put("combined_nm", p.combined_nm)
        .put("horizontal_nm", p.horizontal_nm)
        .put("vertical_nm", p.vertical_nm)
        .put("h_intercepts", p.h_intercepts)
        .put("v_intercepts", p.v_intercepts)
        .put("h_length_nm", p.h_length_nm)
        .put("v_length_nm", p.v_length_nm)
        .put("mean_ecd_nm", p.mean_ecd_nm)
        .put("area_weighted_ecd_nm", p.area_weighted_ecd_nm)
        .put("grain_count", p.grain_count)
        .put(
            "grains",
            Obj::new()
                .put(
                    "label",
                    Value::Arr(p.grains.iter().map(|g| Value::from(g.label)).collect()),
                )
                .put(
                    "area_nm2",
                    Value::Arr(p.grains.iter().map(|g| Value::Num(g.area_nm2)).collect()),
                )
                .put(
                    "ecd_nm",
                    Value::Arr(p.grains.iter().map(|g| Value::Num(g.ecd_nm)).collect()),
                )
                .put(
                    "cut",
                    Value::Arr(p.grains.iter().map(|g| Value::Bool(g.cut)).collect()),
                )
                .build(),
        )
        .put(
            "intercepts",
            Obj::new()
                .put(
                    "direction",
                    Value::Arr(
                        p.intercepts
                            .iter()
                            .map(|t| Value::from(t.direction.code()))
                            .collect(),
                    ),
                )
                .put(
                    "line",
                    Value::Arr(p.intercepts.iter().map(|t| Value::from(t.line)).collect()),
                )
                .put(
                    "length_nm",
                    Value::Arr(
                        p.intercepts
                            .iter()
                            .map(|t| Value::Num(t.length_nm))
                            .collect(),
                    ),
                )
                .put(
                    "weight",
                    Value::Arr(p.intercepts.iter().map(|t| Value::Num(t.weight)).collect()),
                )
                .build(),
        )
        .build()
}
