//! 세션 흐름 시험: 1 입력 → 2 ROI 확인 → 3 결과 → 4 보고서 자료. ROI·void의 구체 좌표에는 기대지 않고
//! 단계·표시·분석 상태의 규칙만 본다.

use std::sync::Arc;

use pg_base::Value;
use pg_session::example::{MetaMode, SynthTiffSpec, synthetic_tiff};
use pg_session::{Analysis, FixedClock, Session, SessionConfig, Stage};

fn session(threads: usize) -> Session {
    let mut cfg = SessionConfig::new("0.0.0-test");
    cfg.clock = Arc::new(FixedClock::stepping(1_795_742_130_000, 1000));
    cfg.threads = threads;
    Session::new(cfg)
}

fn tiff(seed: u64, grain: f64, case2: bool, bonded: bool, meta: MetaMode) -> Vec<u8> {
    synthetic_tiff(&SynthTiffSpec {
        seed,
        grain_nm: grain,
        case2,
        bonded,
        width: 384,
        total_height: 300,
        meta,
        ..SynthTiffSpec::default()
    })
    .expect("합성 TIFF")
    .bytes
}

fn images(v: &Value) -> Vec<Value> {
    v.get("images").and_then(Value::as_array).unwrap().to_vec()
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// 2단계에서 다시 넣을 수 있게 빠진 이미지(구조물 여럿 등)를 모두 다시 넣는다(자동 ROI 결과에 기대지 않게).
fn restore_auto_excluded(se: &mut Session) {
    for im in images(&se.view()) {
        let can = im
            .get("excluded")
            .and_then(|x| x.get("can_restore"))
            .and_then(Value::as_bool);
        if can == Some(true) {
            se.restore(s(&im, "ref")).unwrap();
        }
    }
}

/// 확인할 것을 모두 처리한다: 분석 2인데 접합선이 없으면 가운데에 긋고, 나머지는 [맞음].
fn settle(se: &mut Session) {
    for _ in 0..4 {
        se.run_pending_jobs();
        let v = se.view();
        let mut changed = false;
        for im in images(&v) {
            if im.get("needs_check").and_then(Value::as_bool) != Some(true) {
                continue;
            }
            let rf = s(&im, "ref").to_string();
            let no_line = s(&im, "analysis") == "joint"
                && im
                    .get("shape")
                    .and_then(|sh| sh.get("bond"))
                    .is_some_and(Value::is_null);
            if no_line {
                let h = im.get("height").and_then(Value::as_f64).unwrap();
                se.set_bond(&rf, Some((h / 2.0, 0.0))).unwrap();
            }
            se.accept_all(&rf).unwrap();
            changed = true;
        }
        if !changed {
            break;
        }
    }
    se.run_pending_jobs();
}

#[test]
fn grain_and_joint_flows_reach_results_and_report() {
    let mut se = session(2);
    for (i, cond) in ["조건 A", "조건 B"].iter().enumerate() {
        for k in 0..2u64 {
            let b = tiff(
                20 + i as u64 * 5 + k,
                260.0 + 80.0 * i as f64,
                false,
                true,
                MetaMode::Full,
            );
            se.upload(&b, "d.tif", &format!("{cond}/d{k}.tif")).unwrap();
        }
    }
    // 1 입력: 결과·보고서는 아직 없다.
    assert!(se.results().is_err());
    assert!(se.report_input(0).is_err());
    se.start_roi().unwrap();
    assert_eq!(se.stage(), Stage::Roi);
    restore_auto_excluded(&mut se);
    // 2단계에서는 분석하지 않는다(void 검출만 돈다).
    se.run_pending_jobs();
    let v = se.view();
    for im in images(&v) {
        assert_eq!(s(&im, "analysis"), "joint");
        let st = im.get("analysis_state").unwrap();
        assert!(
            matches!(s(st, "state"), "not_started" | "waiting"),
            "{}",
            st.to_json()
        );
    }
    settle(&mut se);
    se.start_analysis().unwrap();
    se.run_pending_jobs();
    let r = se.results().unwrap();
    assert_eq!(r.get("ready").and_then(Value::as_bool), Some(true));
    let conds = r.get("conditions").and_then(Value::as_array).unwrap();
    assert_eq!(conds.len(), 2);
    for c in conds {
        assert_eq!(s(c, "analysis"), "joint");
        let parts = c.get("parts").and_then(Value::as_array).unwrap();
        assert_eq!(parts.len(), 2);
        for p in parts {
            assert!(p.get("intercept").is_some_and(|x| !x.is_null()));
            assert!(p.get("astm").is_some_and(|x| !x.is_null()));
        }
    }
    // 보고서 자료: 없어진 절차 항목이 없다.
    let data = se.report_input(0).unwrap();
    for gone in [
        "blind_events",
        "changes",
        "previous_versions",
        "manual_records",
    ] {
        assert!(data.get(gone).is_none(), "{gone}");
    }
    assert_eq!(
        data.get("header")
            .and_then(|h| h.get("title"))
            .and_then(Value::as_str),
        Some("조건 A · 조건 B grain size 비교")
    );
    // 2단계로 돌아가 고치지 않으면 [결과 보기]이고, 다시 가도 분석은 그대로다.
    se.back_to_roi().unwrap();
    let v = se.view();
    assert_eq!(
        v.get("next")
            .and_then(|n| n.get("action"))
            .and_then(Value::as_str),
        Some("results")
    );
    se.start_analysis().unwrap();
    assert!(se.is_idle());
}

#[test]
fn case2_is_always_grain_and_pixel_size_is_asked_once() {
    let mut se = session(1);
    se.upload(
        &tiff(1, 300.0, true, false, MetaMode::Full),
        "a.tif",
        "C/a.tif",
    )
    .unwrap();
    se.upload(
        &tiff(2, 300.0, true, false, MetaMode::None),
        "b.tif",
        "C/b.tif",
    )
    .unwrap();
    se.upload(
        &tiff(3, 300.0, true, false, MetaMode::NoPixel),
        "c.tif",
        "C/c.tif",
    )
    .unwrap();
    let v = se.view();
    assert_eq!(
        v.get("pixel")
            .and_then(|p| p.get("needed"))
            .and_then(Value::as_u64),
        Some(2)
    );
    assert!(se.start_roi().is_err());
    assert_eq!(se.set_pixel_size(Some(4.2)).unwrap(), 2);
    assert!(se.set_pixel_size(Some(-1.0)).is_err());
    // 장비 정보가 없는 이미지는 시편을 골라야 한다(조건 하나에 한 번).
    se.set_setup(
        None,
        Some(Some(pg_input::Case::Case2)),
        Some(Analysis::Joint),
    )
    .unwrap();
    let v = se.view();
    let c = &v.get("conditions").and_then(Value::as_array).unwrap()[0];
    assert_eq!(s(c, "case"), "case2");
    assert_eq!(s(c, "analysis"), "grain");
    se.start_roi().unwrap();
    se.run_pending_jobs();
    for im in images(&se.view()) {
        assert_eq!(s(&im, "analysis"), "grain");
        assert!(im.get("shape").unwrap().get("bond").unwrap().is_null());
        let codes: Vec<&str> = im
            .get("flags")
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .map(|f| s(f, "code"))
            .collect();
        assert!(codes.iter().all(|c| *c == "roi_check"), "{codes:?}");
    }
    se.start_analysis().unwrap();
    se.run_pending_jobs();
    let r = se.results().unwrap();
    let c = &r.get("conditions").and_then(Value::as_array).unwrap()[0];
    let parts = c.get("parts").and_then(Value::as_array).unwrap();
    assert_eq!(parts.len(), 1);
    assert_eq!(s(&parts[0], "label"), "전체");
    assert!(c.get("bond").unwrap().is_null());
}

#[test]
fn edits_only_in_roi_stage_and_only_changed_images_rerun() {
    let mut se = session(2);
    let a = se
        .upload(
            &tiff(31, 300.0, true, false, MetaMode::Full),
            "a.tif",
            "C/a.tif",
        )
        .unwrap();
    let b = se
        .upload(
            &tiff(32, 300.0, true, false, MetaMode::Full),
            "b.tif",
            "C/b.tif",
        )
        .unwrap();
    // 1단계에서는 ROI를 고칠 수 없다.
    assert!(
        se.set_roi(&a, &[(10.0, 10.0), (300.0, 10.0), (300.0, 200.0)])
            .is_err()
    );
    se.start_roi().unwrap();
    // 분석 1에는 접합선이 없다.
    assert!(se.set_bond(&a, Some((100.0, 0.0))).is_err());
    se.start_analysis().unwrap();
    se.run_pending_jobs();
    assert!(
        se.set_roi(&a, &[(10.0, 10.0), (300.0, 10.0), (300.0, 200.0)])
            .is_err()
    );
    let before = se.results().unwrap();
    se.back_to_roi().unwrap();
    se.set_roi(
        &a,
        &[(20.0, 20.0), (340.0, 20.0), (340.0, 220.0), (20.0, 220.0)],
    )
    .unwrap();
    se.start_analysis().unwrap();
    // 고친 이미지 하나만 다시 분석한다.
    assert_eq!(se.pending_count(), 1);
    se.run_pending_jobs();
    let after = se.results().unwrap();
    let row = |r: &Value, id: &str| {
        images(r)
            .into_iter()
            .find(|i| s(i, "ref") == id)
            .unwrap()
            .get("parts")
            .unwrap()
            .to_json()
    };
    assert_eq!(row(&before, &b), row(&after, &b));
    // 되돌리면 측정값은 처음과 같아야 한다. 이전 화면이 새 결과를 덮어쓰지 않도록 번호는 갱신한다.
    se.back_to_roi().unwrap();
    se.reset_roi(&a).unwrap();
    se.start_analysis().unwrap();
    se.run_pending_jobs();
    let restored = se.results().unwrap();
    let version = |r: &Value| r.get("result_version").and_then(Value::as_i64).unwrap();
    assert!(version(&before) < version(&after));
    assert!(version(&after) < version(&restored));
    let content = |mut r: Value| {
        if let Value::Obj(fields) = &mut r {
            fields.retain(|(key, _)| key != "result_version");
        }
        r.to_json()
    };
    assert_eq!(content(restored), content(before));
}
