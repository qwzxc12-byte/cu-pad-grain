//! 세션 안쪽 규칙 시험(공개하지 않는 함수를 본다). 흐름 시험은 `tests/flow.rs`.

use std::sync::Arc;

use crate::example::{SynthTiffSpec, synthetic_tiff};
use crate::model::{Analysis, FlagCode, Stage};
use crate::{FixedClock, Session, SessionConfig};

fn session() -> Session {
    let mut cfg = SessionConfig::new("0.0.0-test");
    cfg.clock = Arc::new(FixedClock::stepping(1_795_742_130_000, 1000));
    cfg.threads = 2;
    Session::new(cfg)
}

fn small(seed: u64, bonded: bool, case2: bool) -> Vec<u8> {
    synthetic_tiff(&SynthTiffSpec {
        seed,
        bonded,
        case2,
        width: 384,
        total_height: 300,
        ..SynthTiffSpec::default()
    })
    .expect("합성 TIFF")
    .bytes
}

#[test]
fn folder_less_images_go_to_the_default_condition_and_case_follows_metadata() {
    let mut s = session();
    let a = s.upload(&small(1, true, false), "a.tif", "").unwrap();
    let b = s.upload(&small(2, false, true), "b.tif", "").unwrap();
    assert_eq!(s.conditions.len(), 1);
    assert_eq!(s.conditions[0].name, crate::model::DEFAULT_CONDITION);
    // CASE 1은 기본이 분석 2, CASE 2는 결정 size.
    assert_eq!(s.images[&a].analysis_kind, Analysis::Joint);
    assert_eq!(s.images[&b].analysis_kind, Analysis::Grain);
    // 사용자가 CASE를 고르면 자동 판별과 다른 이미지만 사용자 입력으로 둔다.
    s.set_setup(None, Some(Some(pg_input::Case::Case2)), None)
        .unwrap();
    assert_eq!(s.images[&a].overrides.case, Some(pg_input::Case::Case2));
    assert_eq!(s.images[&b].overrides.case, None);
    assert_eq!(s.images[&a].analysis_kind, Analysis::Grain);
    // 되돌리기.
    s.set_setup(None, Some(None), Some(Analysis::Grain))
        .unwrap();
    assert_eq!(s.images[&a].overrides.case, None);
    assert_eq!(s.images[&a].analysis_kind, Analysis::Grain);
}

#[test]
fn pixel_size_and_unknown_case_are_independent_questions() {
    use crate::example::MetaMode;

    let mut s = session();
    for (seed, meta, name) in [
        (17, MetaMode::NoTilt, "기울기 없음.tif"),
        (18, MetaMode::None, "장비 정보 없음.tif"),
    ] {
        let image = synthetic_tiff(&SynthTiffSpec {
            seed,
            meta,
            width: 384,
            total_height: 300,
            ..SynthTiffSpec::default()
        })
        .unwrap();
        s.upload(&image.bytes, name, "").unwrap();
    }
    assert_eq!(
        s.roi_blockers(),
        ["픽셀 크기를 넣어 주세요(1장).", "시편을 골라 주세요(2장)."]
    );
    assert_eq!(s.set_pixel_size(Some(8.0)).unwrap(), 1);
    assert_eq!(s.roi_blockers(), ["시편을 골라 주세요(2장)."]);
    assert!(s.start_roi().is_err());
    s.set_missing_case(None, Some(pg_input::Case::Case1)).unwrap();
    assert!(s.roi_blockers().is_empty());
    for entry in s.images.values() {
        let (x, y) = entry.px().unwrap();
        assert_eq!(x, y);
        assert_eq!(x, entry.decision.scale.base_nm.unwrap());
    }
}

#[test]
fn images_with_several_structures_are_excluded_automatically() {
    let mut s = session();
    let bytes = small(5, true, false);
    let mut p =
        Session::prepare_upload(&bytes, "a.tif", "A/a.tif", &s.limits, &s.pad_params).unwrap();
    p.cu_roi.structure_count = 2;
    let id = s.add_prepared(p).unwrap();
    let e = &s.images[&id];
    assert_eq!(
        e.exclusion.as_ref().map(|x| x.reason),
        Some(crate::model::ExclusionReason::MultipleStructures)
    );
    assert!(!e.analyzable());
    assert!(e.flags.is_empty());
    // 자동으로 뺀 이미지만 있어도 2단계로 간다(사유를 보고 다시 넣을 수 있게). [분석 시작]은 막힌다.
    assert!(s.roi_blockers().is_empty());
    s.start_roi().unwrap();
    assert!(!s.analysis_blockers().is_empty());
    assert!(s.start_analysis().is_err());
    let next = s.view().get("next").cloned().unwrap();
    assert_eq!(
        next.get("can").and_then(pg_base::Value::as_bool),
        Some(false)
    );
    s.back_to_collect().unwrap();
    let other = s
        .upload(&small(6, true, false), "b.tif", "A/b.tif")
        .unwrap();
    s.start_roi().unwrap();
    // 2단계에서 다시 넣어 ROI를 그려 쓸 수 있다.
    s.restore(&id).unwrap();
    assert!(s.images[&id].analyzable());
    assert!(s.analysis_blockers().is_empty());
    s.exclude(&other).unwrap();
    let v = s.view();
    let imgs = v.get("images").and_then(pg_base::Value::as_array).unwrap();
    assert_eq!(
        imgs.last()
            .and_then(|i| i.get("ref"))
            .and_then(pg_base::Value::as_str),
        Some(other.as_str()),
        "뺀 이미지는 맨 뒤"
    );
}

#[test]
fn report_title_follows_condition_names() {
    let mut s = session();
    assert_eq!(s.report_title(), "Cu grain size 분석");
    s.upload(&small(7, false, true), "a.tif", "조건 가/a.tif")
        .unwrap();
    assert_eq!(s.report_title(), "조건 가 grain size 분석");
    s.upload(&small(8, false, true), "b.tif", "조건 나/b.tif")
        .unwrap();
    assert_eq!(s.report_title(), "조건 가 · 조건 나 grain size 비교");
    s.set_report_title("  내 제목 ").unwrap();
    assert_eq!(s.report_title(), "내 제목");
    s.set_report_title("").unwrap();
    assert_eq!(s.report_title(), "조건 가 · 조건 나 grain size 비교");
    assert!(s.set_report_title(&"가".repeat(201)).is_err());
}

#[test]
fn report_title_does_not_repeat_grain() {
    let mut s = session();
    s.upload(&small(7, false, true), "a.tif", "큰 grain/a.tif")
        .unwrap();
    assert_eq!(s.report_title(), "큰 grain 분석");
    s.upload(&small(8, false, true), "b.tif", "작은 Grain/b.tif")
        .unwrap();
    assert_eq!(s.report_title(), "작은 Grain · 큰 grain 비교");
}

fn line(y0: f64) -> pg_img::geom::LineY {
    pg_img::geom::LineY::new(y0, 0.0)
}

fn roi_det(status: pg_pad::OutlineStatus, y0: Option<f64>) -> pg_pad::RoiBondDetection {
    pg_pad::RoiBondDetection {
        line: y0.map(line),
        status,
        reasons: Vec::new(),
    }
}

fn pad_bond(status: pg_pad::BondStatus, y0: Option<f64>, weak: Option<f64>) -> pg_pad::BondLine {
    pg_pad::BondLine {
        status,
        line: y0.map(line),
        left_points: Vec::new(),
        right_points: Vec::new(),
        max_residual: 0.0,
        rms: 0.0,
        weak_candidate: weak.map(line),
        kink_y: None,
        reasons: Vec::new(),
    }
}

#[test]
fn bond_line_priority_is_user_then_roi_then_pad() {
    use crate::image::{BondOrigin, choose_bond};
    use pg_pad::{BondStatus as B, OutlineStatus as O};
    let pad_auto = pad_bond(B::Auto, Some(30.0), None);
    let pad_weak = pad_bond(B::NotFound, None, Some(40.0));
    let pad_none = pad_bond(B::NotFound, None, None);
    let roi_auto = roi_det(O::Auto, Some(10.0));
    let roi_cand = roi_det(O::NeedsConfirm, Some(20.0));
    let roi_none = roi_det(O::NotFound, None);
    let pick = |u: Option<f64>, r: &pg_pad::RoiBondDetection, p: &pg_pad::BondLine| {
        choose_bond(u.map(line), r, p).map(|c| (c.line.y0, c.origin, c.sure()))
    };
    // (a) 사용자 선이 늘 먼저.
    assert_eq!(
        pick(Some(5.0), &roi_auto, &pad_auto),
        Some((5.0, BondOrigin::Manual, true))
    );
    // (b) ROI 안 선: 자신 있으면 확인 없음, 후보면 확인 필요. pad 선보다 먼저.
    assert_eq!(
        pick(None, &roi_auto, &pad_auto),
        Some((10.0, BondOrigin::RoiAuto, true))
    );
    assert_eq!(
        pick(None, &roi_cand, &pad_auto),
        Some((20.0, BondOrigin::RoiCandidate, false))
    );
    // (c) ROI에서 못 찾으면 pad 찾기의 선(자신 있음·약한 후보).
    assert_eq!(
        pick(None, &roi_none, &pad_auto),
        Some((30.0, BondOrigin::PadAuto, true))
    );
    assert_eq!(
        pick(None, &roi_none, &pad_weak),
        Some((40.0, BondOrigin::PadCandidate, false))
    );
    // (d) 모두 없음.
    assert_eq!(pick(None, &roi_none, &pad_none), None);
    // '찾지 못함'인데 선이 들어 있으면 쓰지 않는다.
    let odd = roi_det(O::NotFound, Some(12.0));
    assert_eq!(
        pick(None, &odd, &pad_none),
        None,
        "찾지 못함 상태의 선은 쓰지 않는다"
    );
}

/// 2단계에서 자동으로 뺀 이미지를 모두 다시 넣는다(시험이 자동 ROI 결과에 기대지 않게).
fn restore_all(s: &mut Session) {
    let ids: Vec<String> = s
        .images
        .values()
        .filter(|e| e.exclusion.is_some())
        .map(|e| e.id.clone())
        .collect();
    for id in ids {
        s.restore(&id).unwrap();
    }
}

/// 접합선을 모두 지운다(ROI 안 선·pad 찾기 선 모두 없음).
fn drop_auto_bond(e: &mut crate::image::ImageEntry) {
    e.roi_bond_auto = roi_det(pg_pad::OutlineStatus::NotFound, None);
    e.roi_bond_user = None;
    e.detection.bond = pad_bond(pg_pad::BondStatus::NotFound, None, None);
}

#[test]
fn joint_image_without_bond_line_gets_grain_size_only() {
    use pg_base::Value;
    let mut s = session();
    let id = s
        .upload(&small(31, true, false), "a.tif", "A/a.tif")
        .unwrap();
    let keep = s
        .upload(&small(32, true, false), "b.tif", "A/b.tif")
        .unwrap();
    drop_auto_bond(s.images.get_mut(&id).unwrap());
    // 다른 이미지는 사용자 선으로 고정해 자동 선 찾기 결과에 기대지 않는다.
    s.start_roi().unwrap();
    restore_all(&mut s);
    let h = s.images[&keep].gray.h as f64;
    s.set_bond(&keep, Some((h / 2.0, 0.0))).unwrap();
    s.run_pending_jobs();
    let e = &s.images[&id];
    assert_eq!(e.analysis_kind, Analysis::Joint);
    assert!(e.bond_missing());
    // 멈추지 않는다: 분석 입력이 있고, '접합선 확인' 표시는 남지만 [맞음]으로 넘길 수 있다.
    assert!(s.job_spec(e).is_ok());
    let f = e
        .flags
        .iter()
        .find(|f| f.code == FlagCode::BondCheck)
        .unwrap();
    assert!(f.can_accept);
    s.start_analysis().unwrap();
    s.run_pending_jobs();
    let a = s.current_analysis(&s.images[&id]).cloned().expect("분석됨");
    let parts: Vec<_> = a.measurements.parts.iter().map(|p| p.part).collect();
    assert_eq!(parts, vec![pg_pipeline::PadPart::Single]);
    assert!(a.measurements.bond.is_none());
    // 결과: 이미지에 짧은 글, 조건에는 위·아래 pad와 전체 줄이 함께 나온다.
    let r = s.results().unwrap();
    let imgs = r.get("images").and_then(Value::as_array).unwrap();
    let row = imgs
        .iter()
        .find(|i| i.get("ref").and_then(Value::as_str) == Some(id.as_str()))
        .unwrap();
    assert_eq!(
        row.get("bond_note").and_then(Value::as_str),
        Some(crate::results::BOND_MISSING_NOTE)
    );
    assert!(row.get("bond").is_some_and(Value::is_null));
    let other = imgs
        .iter()
        .find(|i| i.get("ref").and_then(Value::as_str) == Some(keep.as_str()))
        .unwrap();
    assert!(other.get("bond_note").is_some_and(Value::is_null));
    let cond = &r.get("conditions").and_then(Value::as_array).unwrap()[0];
    let positions: Vec<&str> = cond
        .get("parts")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .filter_map(|p| p.get("position").and_then(Value::as_str))
        .collect();
    assert_eq!(positions, vec!["upper", "lower", "single"]);
    // 보고서 자료: 그 이미지는 분석 1(전체)로 적고 확인 기록에 남긴다.
    let data = s.report_input(0).unwrap();
    let im = data
        .get("images")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .find(|i| i.get("id").and_then(Value::as_str) == Some(id.as_str()))
        .cloned()
        .unwrap();
    assert_eq!(im.get("analysis").and_then(Value::as_str), Some("grain"));
    assert_eq!(im.get("pad_kind").and_then(Value::as_str), Some("single"));
    assert!(
        im.get("review_note")
            .and_then(Value::as_str)
            .unwrap()
            .contains(crate::results::BOND_MISSING_NOTE)
    );
    // pg_report 검사(분석 종류·부위가 맞는지)를 지나 HTML·Excel이 만들어진다.
    let input = pg_report::ReportInput::from_json(&data).expect("보고서 자료");
    let html = pg_report::render_html(&input).expect("HTML");
    assert!(html.contains(crate::results::BOND_MISSING_NOTE));
    pg_report::render_xlsx(&input).expect("Excel");
    // 사용자가 선을 그으면 분석 2 전체로 다시 잰다.
    s.back_to_roi().unwrap();
    let h = s.images[&id].gray.h as f64;
    s.set_bond(&id, Some((h / 2.0, 0.0))).unwrap();
    assert!(!s.images[&id].bond_missing());
    s.start_analysis().unwrap();
    s.run_pending_jobs();
    let a = s
        .current_analysis(&s.images[&id])
        .cloned()
        .expect("다시 분석됨");
    let parts: Vec<_> = a.measurements.parts.iter().map(|p| p.part).collect();
    assert_eq!(
        parts,
        vec![pg_pipeline::PadPart::Upper, pg_pipeline::PadPart::Lower]
    );
    assert!(a.measurements.bond.is_some());
}

#[test]
fn editing_roi_reruns_roi_bond_detection_and_user_line_wins() {
    let mut s = session();
    let id = s
        .upload(&small(33, true, false), "a.tif", "A/a.tif")
        .unwrap();
    s.start_roi().unwrap();
    restore_all(&mut s);
    // 고친 ROI의 찾기 결과는 따로 들고, 자동 ROI로 되돌리면 버린다.
    let (w, h) = (s.images[&id].gray.w as f64, s.images[&id].gray.h as f64);
    s.set_roi(
        &id,
        &[
            (2.0, 2.0),
            (w - 2.0, 2.0),
            (w - 2.0, h - 2.0),
            (2.0, h - 2.0),
        ],
    )
    .unwrap();
    assert!(s.images[&id].roi_bond_user.is_some());
    // 자동 선이 있든 없든 사용자 선이 쓰인다.
    s.set_bond(&id, Some((h / 3.0, 0.0))).unwrap();
    let c = s.images[&id].bond_choice().unwrap();
    assert_eq!(c.origin, crate::image::BondOrigin::Manual);
    assert_eq!(c.line.y0, h / 3.0);
    assert!(
        !s.images[&id]
            .flags
            .iter()
            .any(|f| f.code == FlagCode::BondCheck)
    );
    s.reset_roi(&id).unwrap();
    assert!(s.images[&id].roi_bond_user.is_none());
    assert_eq!(
        s.images[&id].bond_choice().map(|c| c.origin),
        Some(crate::image::BondOrigin::Manual)
    );
}

#[test]
fn flags_only_cover_roi_bond_void_and_failure() {
    let mut s = session();
    for i in 0..3 {
        s.upload(
            &small(10 + i, true, false),
            &format!("{i}.tif"),
            &format!("A/{i}.tif"),
        )
        .unwrap();
    }
    s.start_roi().unwrap();
    s.run_pending_jobs();
    assert_eq!(s.stage, Stage::Roi);
    for e in s.images.values() {
        for f in &e.flags {
            assert!(FlagCode::ALL.contains(&f.code));
        }
        // void 검출은 2단계에서 돈다(접합선이 있는 분석 2 이미지).
        if e.analyzable() && e.bond_line().is_some() {
            assert!(e.current_voids().is_some(), "{}", e.path.display());
        }
        // 분석은 아직 돌지 않는다.
        assert!(matches!(e.analysis, crate::image::AnalysisSlot::None));
    }
}

#[test]
fn only_one_included_picture_per_source_or_explicit_die() {
    let mut s = session();
    let raw = small(2, false, true);
    let a = s.upload(&raw, "a.tif", "").unwrap();
    let copy = s.upload(&raw, "copy.tif", "").unwrap();
    assert!(s.roi_blockers().iter().any(|m| m.contains("같은 원본")));
    assert!(s.start_roi().is_err());
    s.remove_image(&copy).unwrap();
    let b = s.upload(&small(3, false, true), "b.tif", "").unwrap();
    s.assign_image(&a, Some("조건 A"), Some("D-1")).unwrap();
    s.assign_image(&b, Some("조건 B"), Some(" d-1 ")).unwrap();
    assert!(s.start_roi().is_err());
    assert!(s.roi_blockers().iter().any(|m| m.contains("같은 Die")));
    s.assign_image(&b, None, Some("D-2")).unwrap();
    assert_eq!(s.conditions.len(), 2);
    assert!(s.start_roi().is_ok());
    s.back_to_collect().unwrap();
    s.clear_images().unwrap();
    assert!(s.die_ids.is_empty());
    assert!(s.conditions.is_empty());
}

#[test]
fn auto_case2_accepts_an_optional_correction_but_does_not_require_one() {
    let mut s = session();
    let id = s.upload(&small(11, false, true), "a.tif", "").unwrap();
    let image = &s.images[&id];
    let (w, h) = image.px().unwrap();
    assert!(image.asks_device() && !image.device_unanswered());
    assert!(image.decision.vertical.unverified && h > w);
    assert!(s.collect_blockers().is_empty());
    s.set_device_answer(Some(&id), Some(pg_input::DeviceAnswer::Yes)).unwrap();
    assert_eq!(s.images[&id].px(), Some((w, w)));
    assert!(!s.images[&id].decision.vertical.unverified);
    s.set_device_answer(Some(&id), Some(pg_input::DeviceAnswer::Unknown)).unwrap();
    assert_eq!(s.images[&id].px(), Some((w, h)));
    assert!(s.images[&id].decision.vertical.unverified);
}

#[test]
fn fib_angles_apply_only_to_case2_and_keep_individual_choices() {
    let mut s = session();
    let a = s.upload(&small(11, false, true), "a.tif", "").unwrap();
    let b = s.upload(&small(12, false, true), "b.tif", "").unwrap();
    let front = s.upload(&small(13, true, false), "front.tif", "").unwrap();
    let base = s.images[&a].px().unwrap().0;
    let original = s.images[&front].px();
    let key = s.view().get("input_key").cloned();
    for bad in [0.0, -15.0, 90.001, f64::NAN, f64::INFINITY, 1e-14] {
        assert!(s.set_fib_angle(None, Some(bad)).is_err());
    }
    assert!(s.set_fib_angle(Some(&front), Some(45.0)).is_err());
    assert_eq!(s.view().get("input_key").cloned(), key);
    assert_eq!(s.set_fib_angle(None, Some(30.0)).unwrap(), 2);
    assert_ne!(s.view().get("input_key").cloned(), key);
    assert!((s.images[&a].px().unwrap().1 / base - 2.0).abs() < 1e-12);
    assert_eq!(s.images[&a].px().unwrap().0, base);
    assert_eq!(s.set_fib_angle(Some(&a), Some(90.0)).unwrap(), 1);
    assert_eq!(s.set_fib_angle(None, Some(45.5)).unwrap(), 1);
    assert_eq!(s.images[&a].px(), Some((base, base)));
    assert_eq!(s.images[&b].decision.vertical.view_angle_deg, Some(45.5));
    assert_eq!(s.images[&front].px(), original);
    let next = s.upload(&small(14, false, true), "added.tif", "").unwrap();
    assert_eq!(s.images[&next].decision.vertical.view_angle_deg, Some(45.5));
    s.set_device_answer(Some(&b), Some(pg_input::DeviceAnswer::Yes)).unwrap();
    s.set_fib_angle(Some(&a), None).unwrap();
    assert_eq!(s.images[&a].decision.vertical.view_angle_deg, Some(45.5));
    assert_eq!(s.set_fib_angle(None, None).unwrap(), 3);
    assert_eq!(s.images[&a].decision.vertical.view_angle_deg, Some(52.0));
    assert_eq!(s.images[&b].decision.vertical.factor, 1.0);
    assert!(s.images[&b].decision.vertical.target > 1.0);
    s.set_fib_angle(None, Some(70.0)).unwrap();
    s.clear_images().unwrap();
    assert_eq!(s.rules.fib_angle_deg, pg_input::CASE2_VIEW_DEG);
}

#[test]
fn fib_change_remeasures_only_the_image_with_a_new_scale() {
    let mut s = session();
    let a = s.upload(&small(11, false, true), "a.tif", "").unwrap();
    let b = s.upload(&small(12, false, true), "b.tif", "").unwrap();
    s.set_fib_angle(Some(&a), Some(90.0)).unwrap();
    s.start_roi().unwrap();
    assert!(s.set_fib_angle(None, Some(30.0)).is_err());
    s.start_analysis().unwrap();
    s.run_pending_jobs();
    s.note_result_request();
    assert_eq!(s.pending_count(), 0);
    assert!(s.set_fib_angle(Some(&b), Some(30.0)).is_err());
    let previous = s.desired_key(&s.images[&b]).unwrap();
    let locked = s.desired_key(&s.images[&a]).unwrap();
    s.back_to_collect().unwrap();
    s.set_fib_angle(None, Some(30.0)).unwrap();
    s.start_roi().unwrap();
    s.start_analysis().unwrap();
    assert_eq!(s.desired_key(&s.images[&a]).as_deref(), Some(locked.as_str()));
    assert_ne!(s.desired_key(&s.images[&b]).as_deref(), Some(previous.as_str()));
    assert_eq!(s.pending_count(), 1);
    s.run_pending_jobs();
    s.note_result_request();
    assert!(s.change_summary().contains("축척"));
    let raw = s.report_input(0).unwrap().to_json();
    assert!(raw.contains("area_weighted_ecd_nm"));
    assert!(raw.contains("관찰각 30°"));
    assert!(raw.contains("관찰각 90°"));
}

#[test]
fn mixed_bond_availability_keeps_distinct_references_and_records_changes() {
    use pg_base::Value;
    let mut s = session();
    let mut bonded = Vec::new();
    for (i, name) in ["A", "B", "C"].iter().enumerate() {
        for joint in [false, true] {
            let seed = 31 + (i * 2 + usize::from(joint)) as u64;
            let file = format!("test-{seed}.tif");
            let id = s.upload(&small(seed, true, false), &file, &format!("{name}/{file}")).unwrap();
            if joint {
                bonded.push(id);
            } else {
                drop_auto_bond(s.images.get_mut(&id).unwrap());
            }
        }
    }
    s.start_roi().unwrap();
    restore_all(&mut s);
    for id in bonded {
        let mid = s.images[&id].gray.h as f64 / 2.0;
        s.set_bond(&id, Some((mid, 0.0))).unwrap();
    }
    s.run_pending_jobs();
    let first = Value::parse(r#"[{"id":"case1-grain","condition":"A"},{"id":"case1-joint","condition":"B"}]"#).unwrap();
    let repeated = Value::parse(r#"[{"id":"case1-grain","condition":"A"},{"id":"case1-grain","condition":"B"}]"#).unwrap();
    assert!(s.start_comparison(Some(&repeated)).is_err());
    assert_eq!(s.stage, Stage::Roi);
    s.start_comparison(Some(&first)).unwrap();
    s.run_pending_jobs();
    s.note_result_request();
    let r = s.results().unwrap();
    let rows = r.get("conditions").and_then(Value::as_array).unwrap();
    let c = rows.iter().find(|row| row.get("name").and_then(Value::as_str)==Some("C")).unwrap();
    let parts = c.get("parts").and_then(Value::as_array).unwrap();
    assert_eq!(parts.len(), 3);
    for p in parts {
        let expected = if p.get("position").and_then(Value::as_str)==Some("single") { "A" } else { "B" };
        let cmp = p.get("comparison").unwrap();
        assert_eq!(cmp.get("reference").and_then(Value::as_str), Some(expected));
    }
    let bond = c.get("bond").unwrap().get("comparison").unwrap();
    assert_eq!(bond.get("reference").and_then(Value::as_str), Some("B"));
    s.back_to_roi().unwrap();
    let next = Value::parse(r#"[{"id":"case1-grain","condition":"B"},{"id":"case1-joint","condition":"B"}]"#).unwrap();
    s.start_comparison(Some(&next)).unwrap();
    assert_eq!(s.pending_count(), 0, "기준만 바꾸면 다시 검출하지 않는다");
    s.note_result_request();
    let memo = s.change_summary();
    assert!(memo.contains("비교 기준"));
    assert!(!memo.contains("경계 검출 설정"));
    assert!(s.report_input(0).unwrap().to_json().contains("비교 기준"));
}

#[test]
fn unreadable_bond_is_not_reported_as_zero_voids() {
    let mut s = session();
    let id = s.upload(&small(10, true, false), "joint.tif", "").unwrap();
    s.start_roi().unwrap();
    let before = s.roi_key();
    s.run_pending_jobs();
    assert_eq!(s.roi_key(), before, "자동 검출의 완료는 사용자 설정을 바꾸지 않는다");
    let entry = s.images.get_mut(&id).unwrap();
    let det = Arc::make_mut(entry.voids.as_mut().unwrap().det.as_mut().unwrap());
    det.grades.data.fill(pg_pad::void_grade::UNREVIEWED);
    det.status = pg_pad::OutlineStatus::NotFound;
    det.void_count = 0;
    let shape = entry.shape_json();
    let vs = shape.get("voids").unwrap();
    assert_eq!(vs.get("state").unwrap().as_str(), Some("not_found"));
    assert!(vs.get("count").unwrap().is_null());
    s.start_analysis().unwrap();
    s.run_pending_jobs();
    let results = s.results().unwrap();
    for key in ["images", "conditions"] {
        let bond = results.get(key).unwrap().as_array().unwrap()[0].get("bond").unwrap();
        assert!(!bond.is_null());
        for field in ["void_count", "pore_count", "ivl"] {
            assert!(bond.get(field).unwrap().is_null(), "{key}.{field}");
        }
    }
    let report = s.report_input(0).unwrap();
    let record = &report.get("images").unwrap().as_array().unwrap()[0];
    assert!(record.get("bond").unwrap().get("void_count").unwrap().is_null());
    assert!(record.get("bond").unwrap().get("void_length_nm").unwrap().is_null());
    assert!(record.get("review_note").unwrap().as_str().unwrap().contains("void 미산출"));
}

#[test]
fn same_test_lines_are_validated_and_reported_by_case_and_position() {
    let mut s = session();
    let mut ids = Vec::new();
    for i in 0..4 {
        let name = format!("die-{i}.tif");
        let id = s.upload(&small(7+i, false, true), &name, "").unwrap();
        s.assign_image(&id, Some(if i < 2 { "A" } else { "B" }), None).unwrap();
        ids.push(id);
    }
    s.start_roi().unwrap();
    for id in &ids {
        if !s.images[id].included() { s.restore(id).unwrap(); }
    }
    s.start_analysis().unwrap();
    s.run_pending_jobs();
    s.note_result_request();
    for id in ids.iter().rev() {
        let version = s.result_version.to_string();
        let plan = s.review_plan(&version, id, "single", 5).unwrap();
        assert!(!plan.to_json().contains("auto"));
        assert!(s.review_plan(&version, id, "upper", 5).is_err());
        assert!(s.review_plan(&version, id, "single", 999).is_err());
        let a = s.current_analysis(&s.images[id]).unwrap();
        let mut counts = Vec::new();
        let mut remaining = [5,5];
        for line in &a.measurements.parts[0].intercepts.lines {
            let n = &mut remaining[usize::from(line.line.dir == pg_measure::Dir::Vertical)];
            if *n>0 && !line.runs.is_empty() {
                *n-=1;
                counts.push(pg_base::Value::Arr(line.runs.iter().map(|r|r.k.into()).collect()));
            }
        }
        let empty = pg_base::Value::Arr(Vec::new());
        assert!(s.review_counts(&version,id,"single",5,&empty).is_err());
        let counts=pg_base::Value::Arr(counts);
        s.review_counts(&version,id,"single",5,&counts).unwrap();
        assert!(s.review_counts(&version,id,"single",5,&counts).is_err());
        assert!(s.check_result_version(Some(&version)).is_err());
        if id == &ids[2] {
            let v = s.review_results(&s.result_version.to_string()).unwrap();
            assert!(v.get("pairs").unwrap().as_array().unwrap().is_empty());
            assert!(v.to_json().contains("기준 조건 A의 수동 대조가 필요합니다"));
        }
    }
    let v = s.review_results(&s.result_version.to_string()).unwrap();
    let rows=v.get("rows").unwrap().as_array().unwrap();
    assert_eq!(rows.len(),4);
    for r in rows {
        assert_eq!(r.get("ratio").and_then(pg_base::Value::as_f64),Some(1.0));
    }
    assert_eq!(v.get("pairs").unwrap().as_array().unwrap().len(), 1);
    let memo = v.get("memo").and_then(pg_base::Value::as_str).unwrap();
    assert!(memo.contains("조건당 5장 미만") && memo.contains("판단 보류"));
    assert!(memo.contains("평균 절편 길이 차이 자동"));
    assert!(memo.contains("공통 편향 +0.0%"));
    assert!(s.report_input(0).unwrap().to_json().contains("동일 시험선 대조"));
    s.note_result_request();
    assert!(s.change_summary().is_empty(), "수동 대조를 재분석으로 세지 않는다");
    s.back_to_roi().unwrap();
    s.set_edge_sensitivity(pg_input::Case::Case2, 50.0).unwrap();
    s.start_analysis().unwrap();
    s.run_pending_jobs();
    s.note_result_request();
    assert!(!s.report_input(0).unwrap().to_json().contains("동일 시험선 대조"));
    let after = s.review_results(&s.result_version.to_string()).unwrap();
    assert_eq!(after.get("inactive").unwrap().as_array().unwrap().len(), 4);
    assert!(after.get("rows").unwrap().as_array().unwrap().is_empty());
    assert!(s.change_summary().contains("경계 검출 설정"));
    assert!(s.report_input(0).unwrap().to_json().contains("결과 조회 후 변경 1건"));
    s.back_to_roi().unwrap();
    s.set_edge_sensitivity(pg_input::Case::Case2, 40.0).unwrap();
    s.start_analysis().unwrap();
    s.run_pending_jobs();
    let restored = s.review_results(&s.result_version.to_string()).unwrap();
    assert_eq!(restored.get("rows").unwrap().as_array().unwrap().len(), 4);
    assert!(restored.get("inactive").unwrap().as_array().unwrap().is_empty());
}
