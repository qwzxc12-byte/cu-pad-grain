//! ROI 설정 파일: 다시 빌드하지 않고 ROI만 조절하는 길을 실제 서버로 확인한다.

mod common;

use common::TestServer;
use pg_base::Value;
use pg_session::example::{MetaMode, SynthTiffSpec, synthetic_tiff};

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// ROI 다각형의 넓이.
fn roi_area(v: &Value) -> f64 {
    let im = &v.get("images").and_then(Value::as_array).unwrap()[0];
    let pts: Vec<(f64, f64)> = im
        .get("shape")
        .and_then(|x| x.get("roi"))
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .map(|p| {
            let a = p.as_array().unwrap();
            (a[0].as_f64().unwrap(), a[1].as_f64().unwrap())
        })
        .collect();
    let n = pts.len();
    (0..n)
        .map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            a.0 * b.1 - b.0 * a.1
        })
        .sum::<f64>()
        .abs()
        / 2.0
}

/// 이미지를 올리고 2단계로 가서 ROI 넓이를 잰 뒤, 1단계로 돌아와 모두 지운다.
fn area_with_current_file(srv: &TestServer, bytes: &[u8]) -> (f64, Value) {
    let r = srv.upload(bytes, "a.tif", "A/a.tif");
    assert_eq!(r.status, 200, "{}", r.text());
    let collect = srv.get("/api/view").json();
    assert_eq!(srv.post("/api/stage", r#"{"to":"roi"}"#).status, 200);
    let v = srv.wait_idle();
    let area = roi_area(&v);
    assert_eq!(srv.post("/api/stage", r#"{"to":"collect"}"#).status, 200);
    assert_eq!(srv.post("/api/images/clear", "{}").status, 200);
    (area, collect)
}

/// 첫 이미지의 ROI 꼭짓점을 JSON 글로.
fn roi_points(im: &Value) -> String {
    im.get("shape").unwrap().get("roi").unwrap().to_json()
}

#[test]
fn tuner_finds_saves_and_applies_settings_from_hand_drawn_rois() {
    let dir = std::env::temp_dir().join(format!("pg_app_roi_tune_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("roi-settings.txt");
    let file = |seed| {
        synthetic_tiff(&SynthTiffSpec {
            seed,
            grain_nm: 300.0,
            case2: true,
            bonded: false,
            width: 384,
            total_height: 300,
            meta: MetaMode::Full,
            ..SynthTiffSpec::default()
        })
        .expect("합성 TIFF")
        .bytes
    };
    let srv = TestServer::start_with_roi(2, Some(path.clone()));
    let load = || {
        for seed in [7, 8, 9, 10] {
            let name = format!("{seed}.tif");
            let r = srv.upload(&file(seed), &name, &format!("A/{name}"));
            assert_eq!(r.status, 200, "{}", r.text());
        }
        assert_eq!(srv.post("/api/stage", r#"{"to":"roi"}"#).status, 200);
        srv.wait_idle()
    };
    let list = |v: &Value| -> Vec<(String, String, Value)> {
        let mut out: Vec<_> = v
            .get("images")
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .map(|im| {
                (
                    s(im, "file_name").to_string(),
                    s(im, "ref").to_string(),
                    im.clone(),
                )
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    };
    // 들이지 않은 ROI를 '사용자가 손으로 맞춘 ROI'로 쓴다.
    std::fs::write(&path, "inset_px = 0\n").unwrap();
    let drawn = list(&load());
    assert_eq!(srv.post("/api/stage", r#"{"to":"collect"}"#).status, 200);
    assert_eq!(srv.post("/api/images/clear", "{}").status, 200);
    std::fs::remove_file(&path).unwrap();
    let first = list(&load());
    assert_eq!(first.len(), 4);
    // 정답이 없거나 찾은 것이 없으면 거절한다.
    assert_eq!(srv.post("/api/roi/tune", "{}").status, 400);
    assert!(srv.post("/api/roi/tune/apply", "{}").status >= 400);
    assert_eq!(s(&srv.get("/api/roi/tune").json(), "state"), "idle");
    for k in 0..3 {
        let body = format!(
            r#"{{"ref":"{}","points":{}}}"#,
            first[k].1,
            roi_points(&drawn[k].2)
        );
        let r = srv.post("/api/roi", &body);
        assert_eq!(r.status, 200, "{}", r.text());
    }
    let r = srv.post("/api/roi/tune", "{}");
    assert_eq!(r.status, 200, "{}", r.text());
    let start = std::time::Instant::now();
    let done = loop {
        let v = srv.get("/api/roi/tune").json();
        if s(&v, "state") != "running" {
            break v;
        }
        assert!(start.elapsed().as_secs() < 300, "설정 찾기가 끝나지 않는다");
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    assert_eq!(s(&done, "state"), "done", "{}", done.to_json());
    let f = |k: &str| done.get(k).and_then(Value::as_f64).unwrap();
    assert!(f("mean_after") > f("mean_before"), "{}", done.to_json());
    assert!(f("held_out") > f("mean_before"), "{}", done.to_json());
    let steps = done.get("steps").and_then(Value::as_array).unwrap();
    assert!(
        steps
            .iter()
            .any(|x| s(x, "key") == "inset_px" && x.get("to").and_then(Value::as_f64) == Some(0.0)),
        "{}",
        done.to_json()
    );
    // 적용: 손대지 않은 넷째 이미지만 바뀌고, 맞춘 셋은 그대로다.
    let r = srv.post("/api/roi/tune/apply", "{}");
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json().get("changed").and_then(Value::as_i64), Some(1));
    assert!(r.json().get("kept").unwrap().is_null());
    let after = list(&srv.wait_idle());
    for k in 0..3 {
        assert_eq!(roi_points(&after[k].2), roi_points(&drawn[k].2));
    }
    assert_ne!(roi_points(&after[3].2), roi_points(&first[3].2));
    // 저장한 파일로 새로 넣어도 같은 ROI가 나온다(화면에 적용한 것과 파일이 어긋나지 않는다).
    assert_eq!(srv.post("/api/stage", r#"{"to":"collect"}"#).status, 200);
    assert_eq!(srv.post("/api/images/clear", "{}").status, 200);
    let again = list(&load());
    assert_eq!(roi_points(&again[3].2), roi_points(&after[3].2));
    // 다시 적용하면 옛 파일은 남는다.
    let r = srv.post("/api/roi/tune/apply", "{}").json();
    assert_eq!(s(&r, "kept"), "roi-settings-이전-1.txt");
    assert!(dir.join("roi-settings-이전-1.txt").exists());
    // 파일을 쓰지 못하면(폴더가 없어짐) 사유를 알리고 화면의 ROI는 그대로다.
    std::fs::remove_dir_all(&dir).unwrap();
    let before = srv.wait_idle().get("images").unwrap().to_json();
    let r = srv.post("/api/roi/tune/apply", "{}");
    assert!(r.status >= 400, "{}", r.text());
    assert!(s(r.json().get("error").unwrap(), "message").contains("만들지 못했습니다"));
    assert_eq!(srv.wait_idle().get("images").unwrap().to_json(), before);
    srv.close();
}

#[test]
fn roi_settings_file_changes_only_the_roi_and_bad_files_are_refused() {
    let dir = std::env::temp_dir().join(format!("pg_app_roi_http_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("roi-settings.txt");
    let bytes = synthetic_tiff(&SynthTiffSpec {
        seed: 7,
        grain_nm: 300.0,
        case2: true,
        bonded: false,
        width: 384,
        total_height: 300,
        meta: MetaMode::Full,
        ..SynthTiffSpec::default()
    })
    .expect("합성 TIFF")
    .bytes;
    let srv = TestServer::start_with_roi(1, Some(path.clone()));
    // 파일이 없으면 기본값이고 안내도 없다.
    let (base, view) = area_with_current_file(&srv, &bytes);
    assert!(
        view.get("warnings")
            .and_then(Value::as_array)
            .unwrap()
            .is_empty()
    );
    // 덜 들이면 ROI가 넓어지고, 화면에 바꾼 값을 알린다(프로그램을 다시 켜지 않아도 된다).
    std::fs::write(&path, "inset_px = 0\n").unwrap();
    let (wide, view) = area_with_current_file(&srv, &bytes);
    assert!(wide > base, "{wide} > {base}");
    let w = view.get("warnings").and_then(Value::as_array).unwrap();
    assert!(
        w.iter()
            .any(|x| x.as_str().unwrap().contains("ROI 설정을 바꿔 씁니다")),
        "{}",
        view.to_json()
    );
    // 틀린 줄이 있으면 이미지를 받지 않고 몇째 줄인지 알려 준다.
    std::fs::write(&path, "inset_px = 1\n모르는값 = 3\n").unwrap();
    let r = srv.upload(&bytes, "a.tif", "A/a.tif");
    assert_eq!(r.status, 400);
    let e = r.json();
    assert!(s(e.get("error").unwrap(), "message").contains("2번째 줄"));
    // 한 세션 안에서는 설정이 섞이지 않는다: 이미지가 있으면 파일을 고쳐도 그대로다.
    std::fs::write(&path, "inset_px = 0\n").unwrap();
    assert_eq!(srv.upload(&bytes, "a.tif", "A/a.tif").status, 200);
    std::fs::write(&path, "inset_px = 9\n").unwrap();
    // 같은 원본 두 장은 표본으로 세지 않는다. 두 번째 장은 독립적인 합성 영상이다.
    let second = synthetic_tiff(&SynthTiffSpec {
        seed: 8, grain_nm: 300.0, case2: true, bonded: false, width: 384, total_height: 300,
        meta: MetaMode::Full, ..SynthTiffSpec::default()
    }).expect("두 번째 합성 TIFF");
    assert_eq!(srv.upload(&second.bytes, "b.tif", "A/b.tif").status, 200);
    assert_eq!(srv.post("/api/stage", r#"{"to":"roi"}"#).status, 200);
    assert_eq!(roi_area(&srv.wait_idle()), wide);
    // 보고서 자료의 확인 기록에 남는다.
    let restored = srv.get("/api/view").json();
    for im in restored.get("images").and_then(Value::as_array).unwrap() {
        if im.get("excluded").is_some_and(|x| !x.is_null()) {
            let body = format!(r#"{{"ref":"{}"}}"#, s(im, "ref"));
            assert_eq!(srv.post("/api/restore", &body).status, 200);
        }
    }
    srv.select_canny();
    assert_eq!(srv.post("/api/stage", r#"{"to":"results"}"#).status, 200);
    srv.wait_idle();
    let data = srv.get("/api/report/data?max=0").json();
    for im in data.get("images").and_then(Value::as_array).unwrap() {
        assert!(
            s(im, "review_note").contains("ROI 설정: 안으로 들이는 거리(화소) 0(기본 3)"),
            "{}",
            s(im, "review_note")
        );
    }
    srv.close();
    std::fs::remove_dir_all(&dir).unwrap();
}
