//! 완료 기준 시험(HTTP로): 폴더 이름이 조건이 되고, 모자란 정보는 한 번만 묻고, 같은 입력이면 순서·스레드 수와
//! 상관없이 같은 결과가 나온다.

mod common;

use std::collections::BTreeMap;

use common::*;
use pg_base::Value;
use pg_session::example::{MetaMode, SynthTiff, SynthTiffSpec, synthetic_tiff};

fn synth(seed: u64, grain: f64, case2: bool, bonded: bool, meta: MetaMode) -> SynthTiff {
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
    .unwrap()
}

#[test]
fn r3_is_the_initial_choice_for_both_cases_and_clear_resets_user_overrides() {
    let srv = TestServer::start();
    let a = synth(1, 300.0, false, true, MetaMode::Full);
    let b = synth(2, 300.0, true, false, MetaMode::Full);
    let upload = || {
        ok(&srv.upload(&a.bytes, "a.tif", "A/a.tif"));
        ok(&srv.upload(&b.bytes, "b.tif", "B/b.tif"));
        ok(&srv.post("/api/stage", r#"{"to":"roi"}"#));
        srv.wait_idle()
    };
    let check = |view: &Value, override_first: bool| {
        let plan = view.get("edge_sensitivity").unwrap();
        let methods = plan.get("methods").unwrap();
        let files = plan.get("checkpoints").unwrap();
        assert_eq!(s(methods, "case2"), "r3_ds_pair");
        assert_eq!(s(files, "case2"), "r3-ds384.pt");
        if override_first {
            assert_eq!(s(methods, "case1"), "canny");
            assert!(files.get("case1").is_none());
        } else {
            assert_eq!(s(methods, "case1"), "r3_ds_pair");
            assert_eq!(s(files, "case1"), "r3-ds384.pt");
        }
    };
    check(&upload(), false);
    ok(&srv.post(
        "/api/settings/edge-sensitivity",
        r#"{"case":"case1","value":40,"method":"canny"}"#,
    ));
    check(&srv.wait_idle(), true);
    ok(&srv.post("/api/stage", r#"{"to":"collect"}"#));
    ok(&srv.post("/api/stage", r#"{"to":"roi"}"#));
    check(&srv.wait_idle(), true);
    ok(&srv.post("/api/stage", r#"{"to":"collect"}"#));
    ok(&srv.post("/api/images/clear", "{}"));
    check(&upload(), false);
    srv.close();
}

fn images(v: &Value) -> Vec<Value> {
    v.get("images").and_then(Value::as_array).unwrap().to_vec()
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

fn ok(r: &Reply) -> Value {
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()
}

/// 확인이 필요한 이미지를 모두 [맞음]으로 처리하고, 접합선이 없으면 가운데에 긋는다.
fn settle(srv: &TestServer) {
    for _ in 0..4 {
        let v = srv.wait_idle();
        let mut changed = false;
        for im in images(&v) {
            if im.get("needs_check").and_then(Value::as_bool) != Some(true) {
                continue;
            }
            let rf = s(&im, "ref").to_string();
            let no_line = im
                .get("flags")
                .and_then(Value::as_array)
                .unwrap()
                .iter()
                .any(|f| {
                    s(f, "code") == "bond_check"
                        && f.get("can_accept").and_then(Value::as_bool) == Some(false)
                });
            if no_line {
                let h = im.get("height").and_then(Value::as_f64).unwrap();
                ok(&srv.post(
                    "/api/bond",
                    &format!(r#"{{"ref":"{rf}","y0":{},"slope":0}}"#, h / 2.0),
                ));
            }
            ok(&srv.post("/api/flag/accept-all", &format!(r#"{{"ref":"{rf}"}}"#)));
            changed = true;
        }
        if !changed {
            return;
        }
    }
}

#[test]
fn folders_become_conditions_and_missing_info_is_asked_once() {
    let srv = TestServer::start();
    // CASE 1 접합 쌍 묶음과 CASE 2 단독 묶음을 따로 올린다(첫 폴더마다 둘째 폴더가 조건).
    let mut n = 0;
    for (top, case2, bonded) in [("CASE1 접합 쌍", false, true), ("CASE2 단독", true, false)] {
        for cond in ["가", "나"] {
            n += 1;
            let t = synth(n, 300.0, case2, bonded, MetaMode::Full);
            ok(&srv.upload(&t.bytes, "d.tif", &format!("{top}/{top} {cond}/d.tif")));
        }
    }
    // 폴더 없이 올린 파일은 기본 조건에 든다. 장비 정보가 없는 파일 둘은 픽셀 크기를 한 번에 넣는다.
    for seed in [91, 92] {
        let t = synth(seed, 300.0, false, true, MetaMode::None);
        ok(&srv.upload(&t.bytes, &format!("없음 {seed}.tif"), ""));
    }
    let v = ok(&srv.get("/api/view"));
    let conds: BTreeMap<String, (String, String)> = v
        .get("conditions")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .map(|c| {
            (
                s(c, "name").to_string(),
                (s(c, "auto_case").to_string(), s(c, "analysis").to_string()),
            )
        })
        .collect();
    assert_eq!(
        conds.keys().cloned().collect::<Vec<_>>(),
        vec![
            "CASE1 접합 쌍 가",
            "CASE1 접합 쌍 나",
            "CASE2 단독 가",
            "CASE2 단독 나",
            "기본 조건"
        ]
    );
    // 자동 판별: CASE 1은 기본이 분석 2, CASE 2는 결정 size만.
    assert_eq!(conds["CASE1 접합 쌍 가"], ("case1".into(), "joint".into()));
    assert_eq!(conds["CASE2 단독 가"], ("case2".into(), "grain".into()));
    assert_eq!(
        v.get("pixel")
            .and_then(|p| p.get("needed"))
            .and_then(Value::as_u64),
        Some(2)
    );
    // CASE 2에는 분석 2를 골라도 결정 size로 분석한다.
    let id = v.get("conditions").and_then(Value::as_array).unwrap()[2]
        .get("id")
        .and_then(Value::as_str)
        .unwrap()
        .to_string();
    let r = ok(&srv.post(
        "/api/setup",
        &format!(r#"{{"condition":"{id}","analysis":"joint"}}"#),
    ));
    let c = r
        .get("view")
        .unwrap()
        .get("conditions")
        .and_then(Value::as_array)
        .unwrap()[2]
        .clone();
    assert_eq!(s(&c, "analysis"), "grain");
    // 픽셀 크기 한 번 + 기본 조건의 시편 한 번이면 다음으로 갈 수 있다.
    let r = ok(&srv.post("/api/pixel-size", r#"{"pixel_size_nm": 4.0}"#));
    assert_eq!(r.get("changed").and_then(Value::as_u64), Some(2));
    let blocked = r.get("view").unwrap().get("next").unwrap();
    assert_eq!(blocked.get("can").and_then(Value::as_bool), Some(false));
    let base = v.get("conditions").and_then(Value::as_array).unwrap()[4]
        .get("id")
        .and_then(Value::as_str)
        .unwrap()
        .to_string();
    let r = ok(&srv.post(
        "/api/setup",
        &format!(r#"{{"condition":"{base}","case":"case1"}}"#),
    ));
    let next = r.get("view").unwrap().get("next").unwrap();
    assert_eq!(
        next.get("can").and_then(Value::as_bool),
        Some(true),
        "{}",
        next.to_json()
    );
    // 조건 이름은 1단계에서 바꿀 수 있다.
    ok(&srv.post(
        "/api/condition/rename",
        &format!(r#"{{"id":"{base}","name":"폴더 밖"}}"#),
    ));
    let v = ok(&srv.get("/api/view"));
    assert!(
        v.get("conditions")
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .any(|c| s(c, "name") == "폴더 밖")
    );
    srv.close();
}

/// 숫자 비교에서 기록용 시각을 지운다.
fn strip(v: &Value) -> Value {
    const DROP: &[&str] = &["at", "created_at", "confirmed_at", "header"];
    match v {
        Value::Obj(p) => Value::Obj(
            p.iter()
                .filter(|(k, _)| !DROP.contains(&k.as_str()))
                .map(|(k, x)| (k.clone(), strip(x)))
                .collect(),
        ),
        Value::Arr(a) => Value::Arr(a.iter().map(strip).collect()),
        x => x.clone(),
    }
}

/// 한 번 돌린 결과: 보고서 숫자 자료와 결과 표, 이미지별 경계 지도, ROI 확인 단계의 표시.
fn run_once(
    order: &[usize],
    threads: usize,
    files: &[(String, Vec<u8>)],
) -> (String, BTreeMap<String, Vec<u8>>, String) {
    let srv = TestServer::start_with(threads);
    for &i in order {
        let (path, bytes) = &files[i];
        let name = path.rsplit('/').next().unwrap();
        ok(&srv.upload(bytes, name, path));
    }
    ok(&srv.post("/api/stage", r#"{"to":"roi"}"#));
    let view = srv.wait_idle();
    let flags = images(&view)
        .iter()
        .map(|i| {
            format!(
                "{} {}",
                s(i, "path"),
                i.get("flags").map(Value::to_json).unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    settle(&srv);
    srv.select_canny();
    ok(&srv.post("/api/stage", r#"{"to":"results"}"#));
    srv.wait_idle();
    let data = ok(&srv.get("/api/report/data?max=0"));
    let results = ok(&srv.get("/api/results"));
    let numbers = format!("{}\n{}", strip(&data).to_json(), results.to_json());
    let mut maps = BTreeMap::new();
    for im in images(&srv.get("/api/view").json()) {
        let rf = s(&im, "ref").to_string();
        let r = srv.get(&format!("/api/image?ref={rf}&kind=boundaries&max=8192"));
        if r.status == 200 {
            maps.insert(rf, r.body);
        }
    }
    srv.close();
    (numbers, maps, flags)
}

#[test]
fn same_input_same_results_regardless_of_order_and_threads() {
    let mut files = Vec::new();
    for (ci, cond) in ["조건 하나", "조건 둘"].iter().enumerate() {
        for k in 0..2u64 {
            let t = synth(
                300 + ci as u64 * 7 + k,
                260.0 + 60.0 * ci as f64,
                false,
                true,
                MetaMode::Full,
            );
            files.push((format!("결정성 로트/{cond}/die {k}.tif"), t.bytes));
        }
    }
    let a = run_once(&[0, 1, 2, 3], 1, &files);
    let b = run_once(&[3, 1, 0, 2], 2, &files);
    let c = run_once(&[2, 3, 1, 0], 4, &files);
    assert!(!a.1.is_empty(), "경계 지도가 없습니다");
    assert_eq!(a.2, b.2, "표시가 다릅니다");
    assert_eq!(a.2, c.2, "표시가 다릅니다");
    assert_eq!(a.1, b.1, "grain 지도가 다릅니다");
    assert_eq!(a.1, c.1, "grain 지도가 다릅니다");
    assert!(a.0 == b.0, "보고서 수치가 다릅니다(순서 바꿈)");
    assert!(a.0 == c.0, "보고서 수치가 다릅니다(스레드 바꿈)");
}
