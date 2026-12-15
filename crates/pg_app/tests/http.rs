//! 실제 서버를 포트 0으로 띄워 HTTP로 사용 순서 전체를 따라간다:
//! 1 입력(올리기·픽셀 크기·시편·분석) → 2 ROI 확인(고치기·빼기·맞음) → 3 결과 → 4 보고서.
//! 토큰 없는 요청 거부, 단계 밖 요청 거부를 HTTP 수준에서 본다.
//! 받은 응답은 API.md의 예시 JSON과 꼴을 대조한다(`api_doc` 모듈).

mod api_doc;
mod common;

use std::collections::BTreeMap;

use common::*;
use pg_base::{Obj, Value};
use pg_session::example::{MetaMode, SynthTiff, SynthTiffSpec, synthetic_tiff};

fn tiff(seed: u64, grain: f64, meta: MetaMode) -> SynthTiff {
    synthetic_tiff(&SynthTiffSpec {
        seed,
        grain_nm: grain,
        width: 384,
        total_height: 300,
        meta,
        ..SynthTiffSpec::default()
    })
    .unwrap()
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

/// 확인이 필요한 이미지를 모두 처리한다: [맞음]이 되면 [완료](모두 맞음), 분석 2인데 접합선이 없으면 영상 가운데에
/// 선을 긋는다. 자동으로 빠진 이미지(구조물 여럿)는 다시 넣는다(자동 ROI 결과에 기대지 않게).
fn settle(srv: &TestServer) {
    for im in images(&srv.wait_idle()) {
        let can = im
            .get("excluded")
            .and_then(|x| x.get("can_restore"))
            .and_then(Value::as_bool);
        if can == Some(true) {
            ok(&srv.post_json(
                "/api/restore",
                &Obj::new().put("ref", s(&im, "ref")).build(),
            ));
        }
    }
    for _ in 0..4 {
        let v = srv.wait_idle();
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
                ok(&srv.post_json(
                    "/api/bond",
                    &Obj::new()
                        .put("ref", rf.as_str())
                        .put("y0", h / 2.0)
                        .put("slope", 0.0)
                        .build(),
                ));
            }
            ok(&srv.post_json(
                "/api/flag/accept-all",
                &Obj::new().put("ref", rf.as_str()).build(),
            ));
            changed = true;
        }
        if !changed {
            return;
        }
    }
}

#[test]
fn security_checks_reject_bad_requests() {
    let srv = TestServer::start();
    let host = format!("127.0.0.1:{}", srv.addr.port());
    // 토큰이 없거나 틀리면 403(pg_httpd의 거절).
    let r = srv.raw("GET", "/api/view", &[("Host", &host)], &[]);
    assert_eq!(r.status, 403);
    let r = srv.raw(
        "GET",
        "/api/view",
        &[("Host", &host), ("X-Session-Token", "틀린토큰")],
        &[],
    );
    assert_eq!(r.status, 403);
    // 다른 Host는 403.
    let r = srv.raw(
        "GET",
        "/api/view",
        &[("Host", "evil.example:80"), ("X-Session-Token", &srv.token)],
        &[],
    );
    assert_eq!(r.status, 403);
    // Origin 없는 POST는 403.
    let r = srv.raw(
        "POST",
        "/api/setup",
        &[("Host", &host), ("X-Session-Token", &srv.token)],
        b"{}",
    );
    assert_eq!(r.status, 403);
    // 화면 파일에는 CSP와 캐시 금지 머리가 붙고 토큰이 심겨 있다.
    let r = srv.raw("GET", "/dev.html", &[("Host", &host)], &[]);
    assert_eq!(r.status, 200);
    assert!(r.text().contains(&srv.token));
    assert!(
        r.header("Content-Security-Policy")
            .unwrap()
            .contains("script-src 'self'")
    );
    assert_eq!(r.header("Cache-Control"), Some("no-store"));
    let r = srv.raw("GET", "/", &[("Host", &host)], &[]);
    assert_eq!(r.status, 200);
    let r = srv.raw("GET", "/../Cargo.toml", &[("Host", &host)], &[]);
    assert!(r.status == 400 || r.status == 404, "{}", r.status);
    // 잘못된 JSON·없는 경로·잘못된 % 표기는 한국어 오류.
    let r = srv.post("/api/setup", "{깨짐");
    assert_eq!(r.status, 400);
    assert_eq!(error_code(&r), "bad_request");
    let r = srv.get("/api/없는주소");
    assert_eq!(r.status, 404);
    // 없어진 API(가림·확정·수동 세기·합격 설정)는 없다.
    for p in [
        "/api/confirm",
        "/api/names",
        "/api/stage/adjust",
        "/api/manual/plan",
        "/api/accepted/save",
        "/api/settings",
    ] {
        assert_eq!(srv.post(p, "{}").status, 404, "{p}");
    }
    for p in [
        "/api/manual",
        "/api/accepted",
        "/api/charts",
        "/api/meta-keys",
    ] {
        assert_eq!(srv.get(p).status, 404, "{p}");
    }
    let r = srv.raw(
        "POST",
        "/api/upload",
        &[
            ("Host", &host),
            ("Origin", &format!("http://{host}")),
            ("X-Session-Token", &srv.token),
            ("X-File-Name", "%E0%A4%A"),
        ],
        b"II*\0",
    );
    assert_eq!(r.status, 400);
    srv.close();
}

#[test]
fn fib_angle_endpoint_validates_scope_and_revision() {
    let srv = TestServer::start();
    let f = synthetic_tiff(&SynthTiffSpec {
        seed: 75, case2: true, bonded: false, width: 384, total_height: 300,
        ..SynthTiffSpec::default()
    }).unwrap();
    ok(&srv.upload(&f.bytes, "fib.tif", "fib.tif"));
    let before = ok(&srv.get("/api/view"));
    let angle = "/api/fib-angle";
    for invalid in ["{}", r#"{"angle_deg":0}"#, r#"{"angle_deg":91}"#,
                    r#"{"angle_deg":"52"}"#, r#"{"angle_deg":false}"#] {
        assert_eq!(srv.post(angle, invalid).status, 400, "{invalid}");
    }
    let id = s(&images(&before)[0], "ref").to_owned();
    let body = Obj::new().put("input_key", s(&before, "input_key"))
        .put("ref", id.as_str()).put("angle_deg", 30.0).build();
    let saved = ok(&srv.post_json(angle, &body));
    assert_eq!(saved.get("changed").and_then(Value::as_u64), Some(1));
    let updated = images(saved.get("view").unwrap());
    let correction = updated[0].get("correction").unwrap();
    assert_eq!(correction.get("individual").and_then(Value::as_bool), Some(true));
    assert!((correction.get("factor").and_then(Value::as_f64).unwrap() - 2.0).abs() < 1e-12);
    assert_eq!(error_code(&srv.post_json(angle, &body)), "input_changed");
    ok(&srv.post("/api/stage", r#"{"to":"roi"}"#));
    assert_eq!(error_code(&srv.post(angle, r#"{"angle_deg":null}"#)), "wrong_stage");
}

#[test]
fn whole_flow_over_http() {
    let srv = TestServer::start();
    let mut seen: BTreeMap<String, Value> = BTreeMap::new();
    // 1 입력.
    let v = ok(&srv.get("/api/view"));
    assert_eq!(s(&v, "stage"), "collect");
    let mut files = Vec::new();
    for (ci, cond) in ["조건 A", "조건 B"].iter().enumerate() {
        for k in 0..2u64 {
            let t = tiff(
                40 + ci as u64 * 10 + k,
                260.0 + 80.0 * ci as f64,
                MetaMode::Full,
            );
            files.push((format!("로트/{cond}/die {k}.tif"), t.bytes));
        }
    }
    // 장비 정보가 없는 이미지 하나(픽셀 크기와 시편을 물어야 한다).
    files.push((
        "로트/조건 B/장비 정보 없음.tif".to_string(),
        tiff(77, 340.0, MetaMode::None).bytes,
    ));
    for (path, bytes) in &files {
        let name = path.rsplit('/').next().unwrap();
        let r = srv.upload(bytes, name, path);
        seen.insert("upload".into(), ok(&r));
    }
    let v = ok(&srv.get("/api/view"));
    let conds = v.get("conditions").and_then(Value::as_array).unwrap();
    let names: Vec<&str> = conds.iter().map(|c| s(c, "name")).collect();
    assert_eq!(names, vec!["조건 A", "조건 B"]);
    assert_eq!(
        v.get("pixel")
            .and_then(|p| p.get("needed"))
            .and_then(Value::as_u64),
        Some(1)
    );
    seen.insert("view_collect".into(), v.clone());
    // 픽셀 크기가 없으면 2단계로 갈 수 없다.
    let r = srv.post("/api/stage", r#"{"to":"roi"}"#);
    assert_eq!(r.status, 409);
    assert_eq!(error_code(&r), "not_ready");
    seen.insert("error".into(), r.json());
    // 이미지를 올리는 동안은 결과·보고서가 없다.
    assert_eq!(error_code(&srv.get("/api/results")), "wrong_stage");
    assert_eq!(error_code(&srv.get("/api/report.html")), "wrong_stage");
    // 픽셀 크기 한 번, 시편·분석 한 번.
    let r = ok(&srv.post("/api/pixel-size", r#"{"pixel_size_nm": 3.37}"#));
    assert_eq!(r.get("changed").and_then(Value::as_u64), Some(1));
    let stale_input = Obj::new().put("input_key", s(&v, "input_key")).build();
    for action in ["/api/images/clear", "/api/setup", "/api/pixel-size"] {
        let blocked = srv.post_json(action, &stale_input);
        assert_eq!(blocked.status, 409);
        assert_eq!(error_code(&blocked), "input_changed");
    }
    let fresh = ok(&srv.get("/api/view"));
    assert_eq!(fresh.get("images"), r.get("view").unwrap().get("images"));
    ok(&srv.post("/api/setup", r#"{"case":"case1","analysis":"joint"}"#));
    let v = ok(&srv.get("/api/view"));
    for c in v.get("conditions").and_then(Value::as_array).unwrap() {
        assert_eq!(s(c, "case"), "case1");
        assert_eq!(s(c, "analysis"), "joint");
    }
    assert!(
        v.get("next")
            .and_then(|n| n.get("can"))
            .and_then(Value::as_bool)
            .unwrap()
    );
    // 2 ROI 확인.
    ok(&srv.post("/api/stage", r#"{"to":"roi"}"#));
    let v = srv.wait_idle();
    assert_eq!(s(&v, "stage"), "roi");
    let list = images(&v);
    assert_eq!(list.len(), 5);
    // 확인이 필요한 이미지가 맨 앞에 모인다.
    let checks: Vec<bool> = list
        .iter()
        .map(|i| i.get("needs_check").and_then(Value::as_bool) == Some(true))
        .collect();
    let first_false = checks.iter().position(|c| !c).unwrap_or(checks.len());
    assert!(checks[first_false..].iter().all(|c| !c), "{checks:?}");
    // 수치는 아직 없다.
    for im in &list {
        assert_eq!(
            im.get("analysis_state")
                .and_then(|a| a.get("state"))
                .and_then(Value::as_str),
            Some("not_started")
        );
    }
    seen.insert("view_roi".into(), v.clone());
    // 그림: 바탕·작은 그림·void(분석 2, void를 찾은 이미지만).
    let rf0 = s(&list[0], "ref").to_string();
    let r = srv.get(&format!("/api/image?ref={rf0}&kind=thumb"));
    assert_eq!(r.status, 200);
    assert_eq!(r.header("Content-Type"), Some("image/png"));
    for im in &list {
        let rf = s(im, "ref");
        let voids = im.get("shape").and_then(|x| x.get("voids")).unwrap();
        let r = srv.get(&format!("/api/image?ref={rf}&kind=voids&max=256"));
        // 미판독은 결과가 없으므로 auto·needs_confirm 상태일 때만 void 그림이 있다.
        let expect = if voids.is_null() {
            409
        } else {
            match s(voids, "state") {
                "auto" | "needs_confirm" => 200,
                "computing" | "no_line" | "not_found" => 409,
                other => panic!("정의되지 않은 void 상태 {other}"),
            }
        };
        assert_eq!(r.status, expect, "{rf} {}", voids.to_json());
    }
    // 아직 분석 전이라 경계 그림이 없다.
    assert_eq!(
        error_code(&srv.get(&format!("/api/image?ref={rf0}&kind=boundaries"))),
        "not_ready"
    );
    // ROI 다시 그리기·되돌리기, 접합선 끌기·되돌리기.
    let target = list
        .iter()
        .find(|i| i.get("included").and_then(Value::as_bool) == Some(true))
        .unwrap();
    let tr = s(target, "ref").to_string();
    let w = target.get("width").and_then(Value::as_f64).unwrap();
    let h = target.get("height").and_then(Value::as_f64).unwrap();
    let poly = Value::Arr(
        [
            (w * 0.2, h * 0.15),
            (w * 0.8, h * 0.15),
            (w * 0.8, h * 0.85),
            (w * 0.2, h * 0.85),
        ]
        .iter()
        .map(|&(x, y)| Value::Arr(vec![x.into(), y.into()]))
        .collect(),
    );
    let r = ok(&srv.post_json(
        "/api/roi",
        &Obj::new()
            .put("ref", tr.as_str())
            .put("points", poly)
            .build(),
    ));
    let edited = images(r.get("view").unwrap())
        .into_iter()
        .find(|i| s(i, "ref") == tr)
        .unwrap();
    assert_eq!(
        edited
            .get("shape")
            .and_then(|x| x.get("roi_edited"))
            .and_then(Value::as_bool),
        Some(true)
    );
    // 너무 작은 ROI는 거절한다.
    let tiny = r#"[[1,1],[3,1],[3,3]]"#;
    let r = srv.post("/api/roi", &format!(r#"{{"ref":"{tr}","points":{tiny}}}"#));
    assert_eq!(error_code(&r), "bad_request");
    ok(&srv.post(
        "/api/bond",
        &format!(r#"{{"ref":"{tr}","y0":{},"slope":0.01}}"#, h / 2.0),
    ));
    ok(&srv.post("/api/bond", &format!(r#"{{"ref":"{tr}","reset":true}}"#)));
    ok(&srv.post("/api/roi/reset", &format!(r#"{{"ref":"{tr}"}}"#)));
    // 빼기·다시 넣기.
    ok(&srv.post("/api/exclude", &format!(r#"{{"ref":"{tr}"}}"#)));
    let v = ok(&srv.get("/api/view"));
    let last = images(&v).pop().unwrap();
    assert_eq!(s(&last, "ref"), tr, "뺀 이미지는 맨 뒤에 온다");
    assert_eq!(
        last.get("excluded")
            .and_then(|x| x.get("reason"))
            .and_then(Value::as_str),
        Some("사용자가 뺌")
    );
    assert_eq!(
        error_code(&srv.post("/api/exclude", &format!(r#"{{"ref":"{tr}"}}"#))),
        "bad_request"
    );
    ok(&srv.post("/api/restore", &format!(r#"{{"ref":"{tr}"}}"#)));
    // 2단계에서는 올릴 수 없다.
    let r = srv.upload(&files[0].1, "x.tif", "x.tif");
    assert_eq!(r.status, 409);
    settle(&srv);
    // 3 결과.
    let before_settings = ok(&srv.get("/api/view"));
    srv.select_canny();
    let stale = Obj::new().put("to", "results").put("roi_key", s(&before_settings, "roi_key")).build();
    assert_eq!(srv.post_json("/api/stage", &stale).status, 409);
    let ready = ok(&srv.get("/api/view"));
    let groups = ready.get("references").unwrap().as_array().unwrap();
    assert!(!groups.is_empty());
    let bad = r#"{"to":"results","references":[{"id":"case1-joint","condition":"없는 조건"}]}"#;
    assert_eq!(srv.post("/api/stage", bad).status, 400);
    let references: Vec<_> = groups.iter().map(|g| Obj::new()
        .put("id", s(g, "id")).put("condition","조건 B").build()).collect();
    ok(&srv.post_json("/api/stage", &Obj::new().put("to","results")
        .put("roi_key",s(&ready,"roi_key")).put("references", references).build()));
    let v = srv.wait_idle();
    assert_eq!(s(&v, "stage"), "results");
    assert_eq!(v.get("results_ready").and_then(Value::as_bool), Some(true));
    seen.insert("view_results".into(), v.clone());
    let res = ok(&srv.get("/api/results"));
    assert_eq!(res.get("ready").and_then(Value::as_bool), Some(true));
    let rows = res.get("conditions").and_then(Value::as_array).unwrap();
    assert_eq!(rows.len(), 2);
    for row in rows {
        let parts = row.get("parts").and_then(Value::as_array).unwrap();
        let labels: Vec<&str> = parts.iter().map(|p| s(p, "label")).collect();
        assert_eq!(labels, vec!["위 pad", "아래 pad"]);
        for part in parts {
            assert_eq!(part.get("is_reference").and_then(Value::as_bool), Some(s(row, "name") == "조건 B"));
        }
        assert!(row.get("bond").is_some_and(|b| !b.is_null()));
    }
    seen.insert("results".into(), res.clone());
    // 경계 그림은 분석 뒤에 나온다.
    let any = images(&v)
        .into_iter()
        .find(|i| {
            i.get("analysis_state")
                .and_then(|a| a.get("state"))
                .and_then(Value::as_str)
                == Some("done")
        })
        .unwrap();
    let r = srv.get(&format!(
        "/api/image?ref={}&kind=boundaries",
        s(&any, "ref")
    ));
    assert_eq!(r.status, 200);
    // 결과 단계에서는 ROI를 고칠 수 없다(2단계로 돌아가 고친다).
    assert_eq!(
        error_code(&srv.post("/api/exclude", &format!(r#"{{"ref":"{tr}"}}"#))),
        "wrong_stage"
    );
    // 돌아갔다 오면 다시 분석하지 않는다([결과 보기]).
    ok(&srv.post("/api/stage", r#"{"to":"roi"}"#));
    let v = ok(&srv.get("/api/view"));
    assert_eq!(
        v.get("next")
            .and_then(|n| n.get("action"))
            .and_then(Value::as_str),
        Some("results")
    );
    ok(&srv.post("/api/stage", r#"{"to":"results"}"#));
    srv.wait_idle();
    // 4 보고서.
    let v = ok(&srv.get("/api/view"));
    assert_eq!(s(&v, "report_title"), "조건 A · 조건 B grain size 비교");
    ok(&srv.post("/api/report/title", r#"{"title":"시험 보고서"}"#));
    // 제목 확인과 내려받기 사이에 다른 창에서 제목을 바꾼 경우 잘못된 파일을 주지 않는다.
    let host = srv.addr.to_string();
    // 같은 제목이라도 이전 분석 화면에서는 현재 결과를 저장할 수 없다.
    let reference = s(&any, "ref");
    let picture = format!("/api/image?ref={reference}&kind=boundaries");
    let sample = format!("/api/training/sample?ref={reference}&x=0&y=0&w=128&h=128");
    for path in [
        "/api/report.html", "/api/report.xlsx", "/api/results", "/api/intercept-review",
        "/api/report/data?max=0", &picture, &sample,
    ] {
        let stale = srv.raw("GET",path,&[("Host",&host), ("X-Session-Token",&srv.token), ("X-Result-Version","0")],&[]);
        assert_eq!(stale.status,409, "{path}");
    }
    let current = v.get("result_version").unwrap().as_u64().unwrap().to_string();
    for path in [&picture, &sample] {
        let valid = srv.raw("GET", path, &[
            ("Host", &host), ("X-Session-Token", &srv.token), ("X-Result-Version", &current)
        ], &[]);
        assert_eq!(valid.status, 200, "{path}");
    }
    let stale_plan = r#"{"case":"case1","method":"canny","value":62,"version":"0"}"#;
    assert_eq!(srv.post("/api/settings/edge-sensitivity", stale_plan).status, 409);
    let now = ok(&srv.get("/api/view"));
    assert_eq!(now.get("result_version"), v.get("result_version"));
    assert_eq!(srv.post("/api/report/title",r#"{"version":"0","title":"이전 창"}"#).status,409);
    let report = |path: &str, title: &str| {
        srv.raw(
            "GET",
            path,
            &[
                ("Host", &host),
                ("X-Session-Token", &srv.token),
                ("X-Report-Title", title),
            ],
            &[],
        )
    };
    for path in ["/api/report.html", "/api/report.xlsx"] {
        let wrong = report(path, "other");
        assert_eq!(wrong.status, 409);
        assert_eq!(error_code(&wrong), "not_ready");
        assert!(wrong.header("Content-Disposition").is_none());
        assert_eq!(report(path, "%ZZ").status, 400);
    }
    let r = report("/api/report.html?tz=540", &pg_httpd::percent_encode("시험 보고서"));
    assert_eq!(r.status, 200);
    let cd = r.header("Content-Disposition").unwrap();
    assert!(cd.contains("attachment"), "{cd}");
    let html = r.text();
    assert!(html.contains("시험 보고서"));
    assert!(html.contains("Canny 민감도 40"));
    assert!(html.contains(&format!("결과 기록 {current}")));
    assert!(html.contains("기준 조건: 조건 B"));
    for gone in ["가림 기록", "수동 비교", "확정 후 변경", "합격 설정"] {
        assert!(!html.contains(gone), "보고서에 '{gone}'이 남아 있습니다");
    }
    let r = srv.get("/api/report.xlsx");
    assert_eq!(r.status, 200);
    assert!(r.body.starts_with(b"PK"));
    let data = ok(&srv.get("/api/report/data?max=0"));
    assert_eq!(
        data.get("header")
            .and_then(|h| h.get("title"))
            .and_then(Value::as_str),
        Some("시험 보고서")
    );
    api_doc::check_examples(&seen);
    srv.close();
}

#[test]
fn example_data_and_stage_errors() {
    let srv = TestServer::start();
    let r = ok(&srv.post("/api/example", "{}"));
    assert_eq!(r.get("ids").and_then(Value::as_array).unwrap().len(), 6);
    let v = r.get("view").unwrap();
    assert_eq!(v.get("example_loaded").and_then(Value::as_bool), Some(true));
    // 단계를 건너뛸 수 없다.
    assert_eq!(
        error_code(&srv.post("/api/stage", r#"{"to":"results"}"#)),
        "wrong_stage"
    );
    assert_eq!(
        error_code(&srv.post("/api/stage", r#"{"to":"모름"}"#)),
        "bad_request"
    );
    // 2단계 동작은 1단계에서 하지 못한다.
    let rf = r.get("ids").and_then(Value::as_array).unwrap()[0]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        error_code(&srv.post("/api/exclude", &format!(r#"{{"ref":"{rf}"}}"#))),
        "wrong_stage"
    );
    // 모두 지우기.
    ok(&srv.post("/api/images/clear", "{}"));
    let v = ok(&srv.get("/api/view"));
    assert_eq!(v.get("image_count").and_then(Value::as_u64), Some(0));
    srv.close();
}
