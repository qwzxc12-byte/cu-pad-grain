//! HTTP 층: pg_httpd의 요청을 pg_session의 동작으로 옮기고, 결과를 JSON·바이트로 돌려준다.
//!
//! 이 층은 얇다. 상태·규칙은 모두 pg_session이 지킨다. 경로와 요청·응답의 꼴은 `API.md`에 있다.
//! 서버의 Host·Origin·세션 토큰 검사는 pg_httpd가 핸들러에 넘기기 전에 한다.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use pg_base::{Obj, Value};
use pg_httpd::{Handler, Method, Request, Response, ShutdownHandle, percent_decode};
use pg_input::{Case, DeviceAnswer};
use pg_session::{
    Analysis, Format, Picture, PictureKind, Session, SessionError, SessionHandle, SessionResult,
};

use crate::tune::Tuner;
use crate::ui::{UiSource, normalize};

/// `index.html` 등 HTML 화면 파일에서 세션 토큰으로 바꾸는 자리.
pub const TOKEN_PLACEHOLDER: &str = "__SESSION_TOKEN__";
/// HTML 화면 파일에서 프로그램 버전으로 바꾸는 자리.
pub const VERSION_PLACEHOLDER: &str = "__APP_VERSION__";
/// JSON 요청 본문의 최대 크기.
pub const MAX_JSON_BYTES: usize = 8 * 1024 * 1024;
/// 개발용 서버 확인 스크립트(`/dev/dev.js`).
const DEV_JS: &str = include_str!("dev.js");

/// 화면 파일(index.html)이 없을 때 보여 줄 안내.
const FALLBACK_HTML: &str = "<!doctype html><html lang=\"ko\"><head><meta charset=\"utf-8\"><title>Cu pad 분석</title></head><body><h1>Cu pad 분석</h1><p>화면 파일(index.html)이 아직 실행 파일에 들어 있지 않습니다. 프로그램 담당에게 알려 주세요.</p><p>서버 동작 확인 페이지: <a href=\"/dev.html\">/dev.html</a></p></body></html>";

/// 앱.
pub struct App {
    handle: SessionHandle,
    /// 세션 보기에 매기는 번호. 잠금을 쥔 채 매기므로 번호가 크면 더 새로운 상태다.
    seq: AtomicU64,
    token: String,
    shutdown: ShutdownHandle,
    ui: UiSource,
    version: String,
    /// ROI 설정 파일(없으면 기본값).
    roi_file: Option<std::path::PathBuf>,
    /// ROI 설정 찾기.
    tuner: Tuner,
    training: Arc<crate::gpu_training::GpuTraining>,
    original: std::sync::Mutex<Option<std::sync::Arc<pg_session::training::TrainingImage>>>,
}

fn err_resp(e: &SessionError) -> Response {
    let body = Obj::new()
        .put(
            "error",
            Obj::new()
                .put("code", e.code)
                .put("message", e.message.as_str())
                .build(),
        )
        .build();
    Response::json(e.status, body.to_json())
}

fn ok_json(v: Value) -> Response {
    Response::json(200, v.to_json())
}

fn bad(msg: impl Into<String>) -> SessionError {
    SessionError::bad_request(msg)
}

/// JSON 본문을 객체로 읽는다(빈 본문은 빈 객체).
fn body_json(req: &Request) -> SessionResult<Value> {
    if req.body.is_empty() {
        return Ok(Value::Obj(Vec::new()));
    }
    if req.body.len() > MAX_JSON_BYTES {
        return Err(SessionError::too_large(format!(
            "요청 본문이 너무 큽니다({}MiB까지).",
            MAX_JSON_BYTES / 1024 / 1024
        )));
    }
    let text =
        std::str::from_utf8(&req.body).map_err(|_| bad("요청 본문이 UTF-8 JSON이 아닙니다."))?;
    let v = Value::parse(text).map_err(|e| bad(format!("요청 JSON을 읽지 못했습니다: {e}")))?;
    if v.as_object().is_none() {
        return Err(bad("요청 JSON은 객체({ ... })여야 합니다."));
    }
    Ok(v)
}

fn opt_str(v: &Value, key: &str) -> SessionResult<Option<String>> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Str(s)) => Ok(Some(s.clone())),
        Some(_) => Err(bad(format!("'{key}' 값은 글자여야 합니다."))),
    }
}

fn req_str(v: &Value, key: &str) -> SessionResult<String> {
    opt_str(v, key)?.ok_or_else(|| bad(format!("'{key}' 값이 없습니다.")))
}

fn req_num(v: &Value, key: &str) -> SessionResult<f64> {
    v.get(key)
        .and_then(Value::as_f64)
        .filter(|x| x.is_finite())
        .ok_or_else(|| bad(format!("'{key}' 값은 수여야 합니다.")))
}

/// `[[x, y], ...]` 또는 `[{x, y}, ...]` 꼭짓점 목록.
fn points_of(v: &Value) -> SessionResult<Vec<(f64, f64)>> {
    let list = v
        .get("points")
        .and_then(Value::as_array)
        .ok_or_else(|| bad("'points'는 꼭짓점 배열이어야 합니다([[x, y], ...])."))?;
    if list.len() > 10_000 {
        return Err(bad("꼭짓점이 너무 많습니다(10000개까지)."));
    }
    list.iter()
        .map(|p| {
            let xy = match p {
                Value::Arr(a) if a.len() == 2 => (a[0].as_f64(), a[1].as_f64()),
                Value::Obj(_) => (
                    p.get("x").and_then(Value::as_f64),
                    p.get("y").and_then(Value::as_f64),
                ),
                _ => (None, None),
            };
            match xy {
                (Some(x), Some(y)) if x.is_finite() && y.is_finite() => Ok((x, y)),
                _ => Err(bad("꼭짓점은 [x, y] 수 두 개여야 합니다.")),
            }
        })
        .collect()
}

/// 'Cu 내부를 자른 변' 번호 배열(없으면 `None`).
fn cut_edges_of(v: &Value) -> SessionResult<Option<Vec<usize>>> {
    let list = match v.get("cut_edges") {
        None | Some(Value::Null) => return Ok(None),
        Some(x) => x
            .as_array()
            .ok_or_else(|| bad("'cut_edges'는 변 번호 배열이어야 합니다."))?,
    };
    if list.len() > 10_000 {
        return Err(bad("'cut_edges'가 너무 많습니다(10000개까지)."));
    }
    list.iter()
        .map(|x| {
            x.as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(|| bad("'cut_edges'의 번호는 0 이상의 정수여야 합니다."))
        })
        .collect::<SessionResult<Vec<usize>>>()
        .map(Some)
}

/// 화면이 보고 있던 표시 목록 `seen: [{flag, sig}, ...]`(없으면 `None`).
fn seen_of(v: &Value) -> SessionResult<Option<Vec<(String, String)>>> {
    let list = match v.get("seen") {
        None | Some(Value::Null) => return Ok(None),
        Some(x) => x
            .as_array()
            .ok_or_else(|| bad("'seen'은 [{flag, sig}, ...] 배열이어야 합니다."))?,
    };
    if list.len() > 100 {
        return Err(bad("'seen'이 너무 깁니다(100개까지)."));
    }
    list.iter()
        .map(|x| Ok((req_str(x, "flag")?, req_str(x, "sig")?)))
        .collect::<SessionResult<Vec<(String, String)>>>()
        .map(Some)
}

fn header_text(req: &Request, name: &str) -> SessionResult<String> {
    match req.header(name) {
        None => Ok(String::new()),
        Some(raw) => percent_decode(raw).ok_or_else(|| {
            bad(format!(
                "{name} 머리말의 % 표기가 잘못됐습니다. encodeURIComponent로 인코딩해 보내 주세요."
            ))
        }),
    }
}

/// 질의 인수 `tz`(UTC보다 앞선 분, 정수, -720~840. 한국 540). 없거나 틀리면 `None`(보고서 시각을 UTC로 쓴다).
fn tz_of(req: &Request) -> Option<i32> {
    let (lo, hi) = pg_session::TZ_OFFSET_RANGE_MIN;
    req.query_get("tz")
        .and_then(|t| t.trim().parse::<i32>().ok())
        .filter(|m| (lo..=hi).contains(m))
}

fn picture_response(p: &Picture) -> Response {
    Response::bytes(p.mime, p.bytes.clone())
        .with_header("X-Image-Scale", &p.scale.to_string())
        .with_header("X-Image-Width", &p.width.to_string())
        .with_header("X-Image-Height", &p.height.to_string())
}

impl App {
    /// 앱을 만든다.
    pub fn new(
        handle: SessionHandle,
        token: &str,
        shutdown: ShutdownHandle,
        ui: UiSource,
        version: &str,
    ) -> App {
        let training = Arc::new(crate::gpu_training::GpuTraining::default());
        training.configure_analysis(&mut handle.lock());
        let inference = Arc::clone(&training);
        handle.lock().set_ds_detector(Arc::new(move |method, image, roi, cutoff| {
            inference.boundaries(method, (image.w, image.h), &image.data, &roi.data, cutoff)
                .map_err(|err| err.message)
        }));
        App {
            handle,
            seq: AtomicU64::new(1),
            token: token.to_string(),
            shutdown,
            ui,
            version: version.to_string(),
            roi_file: None,
            tuner: Tuner::default(),
            training,
            original: Default::default(),
        }
    }

    /// ROI 설정 파일을 정한다.
    pub fn with_roi_file(mut self, path: Option<std::path::PathBuf>) -> App {
        self.roi_file = path;
        self
    }

    /// 이미지가 하나도 없을 때 ROI 설정 파일을 다시 읽는다(고친 뒤 [모두 지우기]하고 다시 올리면 적용된다).
    /// 파일에 틀린 줄이 있으면 이미지를 받지 않는다(모르고 다른 설정으로 재는 일이 없게).
    fn refresh_roi_settings(&self) -> SessionResult<()> {
        let Some(path) = &self.roi_file else {
            return Ok(());
        };
        if self.handle.lock().image_count() > 0 {
            return Ok(());
        }
        let params = crate::roi_file::read(path).map_err(SessionError::bad_request)?;
        self.handle.lock().set_roi_params(params);
        Ok(())
    }

    /// 세션 보기에 차례 번호(`seq`)를 붙인다. 화면은 이미 받은 것보다 번호가 작은(늦게 도착한 옛) 보기를 버린다.
    fn view(&self) -> Value {
        let s = self.handle.lock();
        let mut v = s.view();
        if let Value::Obj(pairs) = &mut v {
            let n = self.seq.fetch_add(1, Ordering::Relaxed);
            pairs.push(("seq".to_string(), Value::from(n)));
        }
        v
    }

    fn with_view(&self, extra: Obj) -> Value {
        let view = self.view();
        let mut o = extra;
        o.set("ok", true);
        o.set("view", view);
        o.build()
    }

    fn static_file(&self, path: &str) -> Response {
        if path == "/dev/dev.js" {
            return Response::javascript(DEV_JS);
        }
        let Some(rel) = normalize(path) else {
            return Response::not_found();
        };
        match self.ui.get(&rel) {
            Some((bytes, mime)) => {
                if mime.starts_with("text/html") {
                    let text = String::from_utf8_lossy(&bytes)
                        .replace(TOKEN_PLACEHOLDER, &self.token)
                        .replace(VERSION_PLACEHOLDER, &self.version);
                    Response::html(text)
                } else {
                    Response::bytes(mime, bytes.into_owned())
                }
            }
            None if rel == "index.html" => Response::html(FALLBACK_HTML),
            None => Response::not_found(),
        }
    }

    fn upload(&self, req: &mut Request) -> SessionResult<Value> {
        let name = header_text(req, "X-File-Name")?;
        let rel = header_text(req, "X-Rel-Path")?;
        if req.body.is_empty() {
            return Err(SessionError::unreadable(
                "파일이 비어 있습니다(0바이트). 올바른 TIFF·PNG·JPEG 파일인지 확인해 주세요.",
            ));
        }
        self.refresh_roi_settings()?;
        let (limits, params, roi) = {
            let s = self.handle.lock();
            if s.stage() != pg_session::Stage::Collect {
                return Err(SessionError::wrong_stage(
                    "이미지는 '1 입력' 단계에서만 올릴 수 있습니다.",
                ));
            }
            // 이미지 수 한도에 이미 닿았으면 파일을 읽지 않고 거절한다.
            s.check_room(0)?;
            (s.limits(), s.pad_params(), s.roi_params())
        };
        // 화소 합 한도에 걸릴 파일도 무거운 읽기 전에 거절한다(머리만 잠금 밖에서 읽는다).
        if let Some(px) = Session::header_pixels_lower_bound(&req.body, &limits) {
            self.handle.lock().check_room(px)?;
        }
        let body = std::mem::take(&mut req.body);
        // 무거운 읽기와 ROI·접합선 찾기는 세션 잠금 밖에서 한다.
        let prepared = Session::prepare_upload_with(&body, &name, &rel, &limits, (&params, &roi))?;
        drop(body);
        let mut s = self.handle.lock();
        let id = s.add_prepared(prepared)?;
        Ok(Obj::new()
            .put("ok", true)
            .put("id", id)
            .put("image_count", s.image_count())
            .build())
    }

    fn example(&self) -> SessionResult<Value> {
        self.refresh_roi_settings()?;
        let (limits, params, roi) = {
            let s = self.handle.lock();
            if s.stage() != pg_session::Stage::Collect {
                return Err(SessionError::wrong_stage(
                    "예시 이미지는 '1 입력' 단계에서만 넣을 수 있습니다.",
                ));
            }
            (s.limits(), s.pad_params(), s.roi_params())
        };
        let mut prepared = Vec::new();
        for (path, bytes) in pg_session::example::example_set()? {
            let file = path.rsplit('/').next().unwrap_or(&path).to_string();
            prepared.push(Session::prepare_upload_with(
                &bytes,
                &file,
                &path,
                &limits,
                (&params, &roi),
            )?);
        }
        let mut ids = Vec::new();
        {
            let mut s = self.handle.lock();
            for p in prepared {
                ids.push(s.add_prepared(p)?);
            }
            s.mark_example_loaded();
        }
        Ok(self.with_view(Obj::new().put("ids", ids)))
    }

    /// 손으로 맞춘 ROI를 정답으로 ROI 설정 찾기를 뒤에서 시작한다.
    fn tune_start(&self) -> SessionResult<Value> {
        let (truths, start, threads) = {
            let s = self.handle.lock();
            if s.stage() != pg_session::Stage::Roi {
                return Err(SessionError::wrong_stage(
                    "ROI 설정 찾기는 '2 ROI 확인' 단계에서 할 수 있습니다.",
                ));
            }
            (s.roi_truths(), s.roi_params(), s.threads())
        };
        self.tuner.start(truths, start, threads)?;
        Ok(self.tuner.to_json())
    }

    /// 찾은 설정을 파일로 저장하고, 손대지 않은 이미지의 자동 ROI를 새 설정으로 다시 찾는다.
    fn tune_apply(&self) -> SessionResult<Value> {
        let params = self.tuner.found().ok_or_else(|| {
            SessionError::not_ready("찾은 설정이 없습니다. 먼저 [설정 찾기]를 해 주세요.")
        })?;
        let path = self.roi_file.as_deref().ok_or_else(|| {
            SessionError::bad_request("설정 파일을 둘 폴더를 알 수 없어 저장하지 못했습니다.")
        })?;
        // 무거운 다시 찾기는 세션 잠금 밖에서 한다.
        let (images, threads) = {
            let s = self.handle.lock();
            (s.roi_images()?, s.threads())
        };
        let found = Session::redetect_rois(&images, &params, threads);
        drop(images);
        let (changed, kept) = {
            let mut s = self.handle.lock();
            // 파일을 먼저 쓴다: 쓰지 못하면 화면의 ROI도 바꾸지 않는다.
            s.check_roi_redetect(&found)?;
            let kept = crate::roi_file::save(path, &params).map_err(SessionError::storage)?;
            (s.apply_roi_params(params, found)?, kept)
        };
        self.handle.notify();
        let name = |p: &std::path::Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
        Ok(self.with_view(
            Obj::new()
                .put("changed", changed)
                .put("path", path.display().to_string())
                .put("kept", kept.as_deref().and_then(name)),
        ))
    }

    /// 보고서 자료를 세션에서 모아(잠금 안) pg_report 자료형으로 읽는다(잠금 밖).
    fn report_input(
        &self,
        max_side: usize,
        tz: Option<i32>,
        expected: Option<&str>,
    ) -> SessionResult<pg_report::ReportInput> {
        let json = {
            let mut session = self.handle.lock();
            session.check_result_version(expected)?;
            if session.stage() == pg_session::Stage::Results && session.is_idle() && !session.has_successful_results() {
                return Err(SessionError::not_ready("측정에 성공한 사진이 없습니다. 실패 원인을 확인한 뒤 다시 분석하세요."));
            }
            session.note_result_request();
            session.report_input_tz(max_side, tz)?
        };
        pg_report::ReportInput::from_json(&json).map_err(|e| {
            SessionError::internal(format!(
                "보고서 자료를 읽지 못했습니다(프로그램 결함입니다. 화면과 순서를 적어 알려 주세요): {e}"
            ))
        })
    }

    /// 보고서 HTML 한 파일이나 Excel 파일(분석을 마친 뒤에만).
    fn report_file(&self, req: &Request) -> SessionResult<Response> {
        let html = req.path == "/api/report.html";
        let expected = header_text(req, "X-Report-Title")?;
        let input = self.report_input(pg_report::figure::MAX_SIDE as usize, tz_of(req), req.header("X-Result-Version"))?;
        // 다른 창에서 제목을 바꿨을 수 있으므로 파일에 실제로 쓸 자료와 비교한다.
        if req.header("X-Report-Title").is_some() && input.header.title != expected {
            return Err(SessionError::not_ready(
                "보고서 제목이 바뀌었습니다. 제목을 확인하고 다시 저장하세요.",
            ));
        }
        let (html_name, xlsx_name) = pg_report::suggested_file_names(&input);
        let report_err = |e: pg_report::ReportError| SessionError::internal(e.to_string());
        let (mime, bytes, name) = if html {
            let text = pg_report::render_html(&input).map_err(report_err)?;
            ("text/html; charset=utf-8", text.into_bytes(), html_name)
        } else {
            let bytes = pg_report::render_xlsx(&input).map_err(report_err)?;
            (
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                bytes,
                xlsx_name,
            )
        };
        Ok(Response::bytes(mime, bytes)
            .with_header(
                "Content-Disposition",
                &format!(
                    "attachment; filename=\"report.{}\"; filename*=UTF-8''{}",
                    if html { "html" } else { "xlsx" },
                    pg_httpd::percent_encode(&name)
                ),
            )
            .with_header("X-File-Name", &pg_httpd::percent_encode(&name)))
    }

    fn original(&self, reference: &str) -> SessionResult<std::sync::Arc<pg_session::training::TrainingImage>> {
        self.original.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
            .filter(|image| image.reference() == reference).cloned()
            .ok_or_else(|| bad("다른 원본이 열렸습니다. 이 파일을 다시 선택하세요."))
    }

    fn training_sample(&self, req: &Request) -> SessionResult<Response> {
        let reference = req.query_get("ref").ok_or_else(|| bad("이미지를 선택하세요."))?;
        let coordinate = |name| req.query_get(name).and_then(|s| s.parse::<usize>().ok())
            .ok_or_else(|| bad("검토 범위의 좌표와 크기를 확인하세요."));
        let bounds = [coordinate("x")?, coordinate("y")?, coordinate("w")?, coordinate("h")?];
        let image = if reference.starts_with("raw-") {
            self.original(reference)?
        } else {
            // 조회와 ZIP 생성 모두 편집을 시작한 분석의 원본·경계만 사용한다.
            let session = self.handle.lock();
            session.check_result_version(req.header("X-Result-Version"))?;
            std::sync::Arc::new(session.training_image(reference)?)
        };
        if req.method == Method::Post {
            Ok(Response::bytes("application/zip", image.archive(bounds, &req.body)?))
        } else {
            Ok(Response::bytes("application/octet-stream", image.pixels(bounds)?))
        }
    }

    fn get_api(&self, req: &Request) -> SessionResult<Response> {
        let q = |k: &str| req.query_get(k).map(str::to_string);
        let s = || self.handle.lock();
        match req.path.as_str() {
            "/api/view" => Ok(ok_json(self.view())),
            "/api/learning/status" => self.training.status().map(ok_json),
            "/api/evaluation/status" => self.training.evaluation_status().map(ok_json),
            "/api/evaluation/report" => Ok(Response::bytes("application/zip",
                self.training.evaluation_file(req.query_get("id"), "report", None)?)
                .with_header("Content-Disposition","attachment; filename=\"cu-grain-evaluation.zip\"")),
            "/api/evaluation/preview" => {
                let kind = match req.query_get("view") {
                    Some("errors") => "errors",
                    Some("weak") => "weak",
                    Some("contours") => "overlays",
                    _ => return Err(bad("경계 또는 오류 위치를 선택하세요.")),
                };
                Ok(Response::bytes("image/png",
                    self.training.evaluation_file(req.query_get("id"), kind, req.query_get("index"))?))
            }
            "/api/evaluation/model" => {
                let side = req.query_get("side").filter(|s| matches!(*s, "before" | "after"))
                    .ok_or_else(|| bad("기준 또는 후보 가중치를 선택하세요."))?;
                Ok(Response::bytes("application/octet-stream",
                    self.training.evaluation_file(req.query_get("id"), side, None)?)
                    .with_header("Content-Disposition","attachment; filename=\"comparison-model.pt\""))
            }
            "/api/learning/diagnostics" => Ok(ok_json(self.training.diagnostic_status())),
            "/api/learning/checkpoints" => Ok(ok_json(Obj::new()
                .put("files", crate::gpu_training::checkpoint_files()).build())),
            "/api/learning/model" => Ok(Response::bytes("application/octet-stream",self.training.checkpoint(req.query_get("id"))?)
                .with_header("Content-Disposition","attachment; filename=\"unet.pt\"")),
            "/api/learning/overlay" => Ok(Response::bytes("image/png",self.training.overlay(req.query_get("id"))?)),
            "/api/roi/tune" => Ok(ok_json(self.tuner.to_json())),
            "/api/intercept-review" => {
                let version = req.header("X-Result-Version").ok_or_else(|| bad("결과 번호가 필요합니다."))?;
                if let Some(id) = req.query_get("ref") {
                    let position = req.query_get("position").ok_or_else(|| bad("부위를 선택하세요."))?;
                    let limit = req.query_get("lines").unwrap_or("5").parse::<usize>()
                        .map_err(|_| bad("시험선 수를 확인하세요."))?;
                    s().review_plan(version, id, position, limit).map(ok_json)
                } else {
                    s().review_results(version).map(ok_json)
                }
            }
            "/api/results" => {
                let mut session = s();
                session.check_result_version(req.header("X-Result-Version"))?;
                session.note_result_request();
                session.results().map(ok_json)
            }
            "/api/training/sample" => self.training_sample(req),
            "/api/annotation/overview" => Ok(picture_response(&self.original(req.query_get("ref").unwrap_or(""))?.overview()?)),
            "/api/image" => {
                let r = q("ref").ok_or_else(|| bad("'ref'를 주세요."))?;
                let kind = PictureKind::parse(&q("kind").unwrap_or_else(|| "base".into()))?;
                let max = q("max")
                    .map(|m| {
                        m.parse::<usize>()
                            .map_err(|_| bad("'max'는 16~8192 사이의 정수여야 합니다."))
                    })
                    .transpose()?
                    .unwrap_or(1600);
                let format = match q("format").as_deref() {
                    None | Some("png") => Format::Png,
                    Some("jpeg") | Some("jpg") => Format::Jpeg,
                    Some(_) => return Err(bad("'format'은 png 또는 jpeg여야 합니다.")),
                };
                let session = s();
                session.check_result_version(req.header("X-Result-Version"))?;
                let p = session.picture(&r, kind, max, format)?;
                Ok(picture_response(&p))
            }
            "/api/report/data" => {
                let max = q("max")
                    .map(|m| {
                        m.parse::<usize>()
                            .map_err(|_| bad("'max'는 0~4096 사이의 정수여야 합니다."))
                    })
                    .transpose()?
                    .unwrap_or(640)
                    .min(4096);
                let mut session = s();
                session.check_result_version(req.header("X-Result-Version"))?;
                session.note_result_request();
                session.report_input_tz(max, tz_of(req)).map(ok_json)
            }
            "/api/report.html" | "/api/report.xlsx" => self.report_file(req),
            _ => Err(SessionError::not_found("그런 API 주소가 없습니다.")),
        }
    }

    fn post_api(&self, req: &mut Request) -> SessionResult<Value> {
        let path = req.path.clone();
        match path.as_str() {
            "/api/annotation/original" | "/api/annotation/example" => {
                let (name,bytes) = if path == "/api/annotation/example" {
                    // Practice images 0..=2 differ in their original, so training and validation can use different ones.
                    let index = body_json(req)?.get("index").and_then(Value::as_u64).unwrap_or(0).min(2);
                    pg_session::example::example_tiff(0,index as usize)?
                } else { (header_text(req,"X-File-Name")?,std::mem::take(&mut req.body)) };
                let file = name.rsplit(['/', '\\']).next().unwrap_or("image.tif");
                let image = pg_session::training::TrainingImage::from_original(&bytes,file,&self.version)?;
                let descriptor = image.descriptor();
                *self.original.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::sync::Arc::new(image));
                return Ok(descriptor);
            }
            "/api/learning/diagnostics" => {
                let body = body_json(req)?;
                let refresh = match body.get("refresh") {
                    Some(value) => value.as_bool().ok_or_else(|| bad("refresh는 불리언이어야 합니다."))?,
                    None => false,
                };
                return self.training.start_diagnostic(refresh);
            }
            "/api/learning/start" => return self.training.start(&req.body),
            "/api/evaluation/start" => return self.training.start_evaluation(&req.body),
            "/api/upload" => return self.upload(req),
            "/api/example" => return self.example(),
            "/api/roi/tune" => return self.tune_start(),
            "/api/roi/tune/cancel" => {
                self.tuner.cancel();
                return Ok(self.tuner.to_json());
            }
            "/api/roi/tune/apply" => return self.tune_apply(),
            "/api/close" => {
                self.handle.stop();
                self.shutdown.request();
                return Ok(Obj::new()
                    .put("ok", true)
                    .put("message", "프로그램을 끝냈습니다. 이 창을 닫아도 됩니다.")
                    .build());
            }
            _ => {}
        }
        let importing = path == "/api/settings/edge-sensitivity/file";
        let v = if importing {
            Value::parse(&header_text(req, "X-Boundary-Plan")?)
                .map_err(|_| bad("파일에 적용할 분석 설정을 확인하세요."))?
        } else { body_json(req)? };
        let setting = importing || path == "/api/settings/edge-sensitivity";
        let version = if setting { opt_str(&v, "version")? } else { None };
        let roi_key = opt_str(&v, "roi_key")?;
        let checkpoint = if setting {
            // 오래된 창의 가중치 파일을 복사하기 전과 실제 반영 직전에 각각 확인한다.
            if version.is_some() || roi_key.is_some() {
                let session = self.handle.lock();
                session.check_result_version(version.as_deref())?;
                session.check_roi_key(roi_key.as_deref())?;
            }
            let method = opt_str(&v, "method")?;
            let pair = method.as_deref() == Some("r3_ds_pair");
            let uses_file = pair || method.as_deref() == Some("ds_checkpoint");
            if importing {
                if !uses_file { return Err(bad("가중치 파일을 사용하는 분석 방법을 선택하세요.")); }
                Some(self.training.import_checkpoint(&header_text(req, "X-File-Name")?, std::mem::take(&mut req.body), pair)?)
            } else if uses_file {
                let key = opt_str(&v, "checkpoint")?;
                key.map(|key| self.training.prepare_checkpoint(&key, pair)).transpose()?
            } else { None }
        } else { None };
        let mut extra = Obj::new();
        {
            let mut s = self.handle.lock();
            s.check_roi_key(roi_key.as_deref())?;
            // 확인 창을 띄운 뒤 다른 창에서 추가한 사진까지 지우거나 새 조건을 덮지 않는다.
            if let Some(expected) = opt_str(&v, "input_key")?
                && (s.stage() != pg_session::Stage::Collect
                    || s.view().get("input_key").and_then(Value::as_str) != Some(expected.as_str()))
            {
                return Err(SessionError {
                    code: "input_changed",
                    status: 409,
                    message: "다른 창에서 입력이 바뀌었습니다. 저장된 조건·Die와 축척을 확인한 뒤 다시 적용하세요.".to_owned(),
                });
            }
            match path.as_str() {
                "/api/intercept-review" => {
                    let limit = v.get("lines").and_then(Value::as_u64).and_then(|v| usize::try_from(v).ok())
                        .ok_or_else(|| bad("시험선 수를 확인하세요."))?;
                    s.review_counts(&req_str(&v, "version")?, &req_str(&v, "ref")?, &req_str(&v, "position")?,
                        limit, v.get("counts").ok_or_else(|| bad("구간별 개수가 필요합니다."))?)?;
                }
                "/api/images/clear" => {
                    s.clear_images()?;
                    self.training.configure_analysis(&mut s);
                }
                "/api/settings/edge-sensitivity" | "/api/settings/edge-sensitivity/file" => {
                    s.check_result_version(version.as_deref())?;
                    let case = Case::from_id(&req_str(&v, "case")?)
                        .ok_or_else(|| bad("'case'는 case1 또는 case2여야 합니다."))?;
                    let method = opt_str(&v, "method")?
                        .map(|id| pg_session::EdgeMethod::from_id(&id)
                            .ok_or_else(|| bad("지원하지 않는 경계 검출 방법입니다.")))
                        .transpose()?;
                    if let Some(method) = method {
                        crate::gpu_training::check_edge_method(method)?;
                    }
                    let contrast = opt_str(&v, "contrast")?
                        .map(|id| pg_session::ContrastProfile::from_id(&id)
                            .ok_or_else(|| bad("지원하지 않는 대비 보정 방법입니다.")))
                        .transpose()?;
                    let weak = v.get("weak_profile").map(|v| v.as_bool()
                        .ok_or_else(|| bad("약경계 설정은 true 또는 false여야 합니다."))).transpose()?;
                    if importing { s.set_checkpoint_choices(crate::gpu_training::checkpoint_files()); }
                    s.set_model_plan(case, req_num(&v, "value")?, method, contrast, checkpoint, weak)?;
                }
                "/api/image/assign" => {
                    s.assign_image(&req_str(&v, "ref")?, opt_str(&v, "condition")?.as_deref(), opt_str(&v, "die")?.as_deref())?;
                }
                "/api/image/remove" => s.remove_image(&req_str(&v, "ref")?)?,
                "/api/setup" => {
                    let cond = opt_str(&v, "condition")?;
                    let case = match opt_str(&v, "case")?.as_deref() {
                        None => None,
                        Some("auto") => Some(None),
                        Some(c) => Some(Some(Case::from_id(c).ok_or_else(|| {
                            bad("'case'는 case1, case2, auto 가운데 하나입니다.")
                        })?)),
                    };
                    let analysis = match opt_str(&v, "analysis")?.as_deref() {
                        None => None,
                        Some(a) => Some(
                            Analysis::from_code(a)
                                .ok_or_else(|| bad("'analysis'는 grain 또는 joint입니다."))?,
                        ),
                    };
                    let missing = match opt_str(&v, "missing_case")?.as_deref() {
                        None => None,
                        Some("auto") => Some(None),
                        Some(c) => Some(Some(Case::from_id(c).ok_or_else(|| {
                            bad("'missing_case'는 case1, case2, auto 가운데 하나입니다.")
                        })?)),
                    };
                    s.set_setup(cond.as_deref(), case, analysis)?;
                    if let Some(m) = missing {
                        s.set_missing_case(cond.as_deref(), m)?;
                    }
                }
                "/api/pixel-size" => {
                    let px = match v.get("pixel_size_nm") {
                        Some(Value::Null) | None => None,
                        Some(Value::Num(n)) => Some(*n),
                        Some(_) => return Err(bad("'pixel_size_nm'은 수나 null이어야 합니다.")),
                    };
                    let n = match opt_str(&v, "ref")? {
                        Some(r) => {
                            s.set_image_pixel_size(&r, px)?;
                            1
                        }
                        None => s.set_pixel_size(px)?,
                    };
                    extra.set("changed", n);
                }
                "/api/fib-angle" => {
                    let angle = match v.get("angle_deg") {
                        Some(Value::Null) => None,
                        _ => Some(req_num(&v, "angle_deg")?),
                    };
                    let image = opt_str(&v, "ref")?;
                    let changed = s.set_fib_angle(image.as_deref(), angle)?;
                    extra.set("changed", changed);
                }
                "/api/device-correction" => {
                    let answer = match opt_str(&v, "answer")? {
                        None => None,
                        Some(a) => Some(DeviceAnswer::from_id(&a).ok_or_else(|| {
                            bad("'answer'는 yes, no, unknown 가운데 하나입니다.")
                        })?),
                    };
                    let r = opt_str(&v, "ref")?;
                    let n = s.set_device_answer(r.as_deref(), answer)?;
                    extra.set("changed", n);
                }
                "/api/condition/rename" => {
                    s.rename_condition(&req_str(&v, "id")?, &req_str(&v, "name")?)?
                }
                "/api/stage" => match req_str(&v, "to")?.as_str() {
                    "collect" => s.back_to_collect()?,
                    "roi" => match s.stage() {
                        pg_session::Stage::Results => s.back_to_roi()?,
                        pg_session::Stage::Collect => {
                            let b = s.collect_blockers();
                            if !b.is_empty() {
                                return Err(SessionError::not_ready(b.join(" ")));
                            }
                            s.start_roi()?
                        }
                        _ => s.start_roi()?,
                    },
                    "results" => s.start_comparison(v.get("references"))?,
                    _ => return Err(bad("'to'는 collect, roi, results 가운데 하나입니다.")),
                },
                "/api/roi" => s.set_roi_with_cuts(
                    &req_str(&v, "ref")?,
                    &points_of(&v)?,
                    &cut_edges_of(&v)?.unwrap_or_default(),
                )?,
                "/api/roi/cuts" => {
                    let edges = cut_edges_of(&v)?
                        .ok_or_else(|| bad("'cut_edges'는 변 번호 배열이어야 합니다."))?;
                    s.set_cut_edges(&req_str(&v, "ref")?, &edges)?
                }
                "/api/roi/reset" => s.reset_roi(&req_str(&v, "ref")?)?,
                "/api/bond" => {
                    let r = req_str(&v, "ref")?;
                    let yes = |k: &str| v.get(k).and_then(Value::as_bool) == Some(true);
                    if yes("reset") && yes("keep_review") {
                        s.undo_bond(&r)?;
                    } else if yes("reset") {
                        s.set_bond(&r, None)?;
                    } else {
                        s.set_bond(&r, Some((req_num(&v, "y0")?, req_num(&v, "slope")?)))?;
                    }
                }
                "/api/bond/accept" => {
                    let changed =
                        s.accept_bond(&req_str(&v, "ref")?, &req_str(&v, "candidate")?)?;
                    extra.set("accepted", changed);
                }
                "/api/flag/accept" => s.accept_flag(&req_str(&v, "ref")?, &req_str(&v, "flag")?)?,
                "/api/flag/accept-all" => {
                    let r = req_str(&v, "ref")?;
                    let (n, changed) = match seen_of(&v)? {
                        Some(seen) => s.accept_seen(&r, &seen)?,
                        None => (s.accept_all(&r)?, Vec::new()),
                    };
                    extra.set("accepted", n);
                    extra.set("changed", changed);
                }
                "/api/exclude" => s.exclude(&req_str(&v, "ref")?)?,
                "/api/restore" => s.restore(&req_str(&v, "ref")?)?,
                "/api/report/title" => {
                    s.check_result_version(opt_str(&v, "version")?.as_deref())?;
                    s.set_report_title(&opt_str(&v, "title")?.unwrap_or_default())?
                }
                _ => return Err(SessionError::not_found("그런 API 주소가 없습니다.")),
            }
        }
        Ok(self.with_view(extra))
    }

    fn route(&self, mut req: Request) -> Response {
        let is_api = req.path.starts_with(pg_httpd::API_PREFIX);
        let result = match (req.method, is_api) {
            (Method::Get | Method::Head, false) => return self.static_file(&req.path),
            (Method::Get | Method::Head, true) => self.get_api(&req),
            (Method::Post, true) if req.path == "/api/training/sample" => self.training_sample(&req),
            (Method::Post, true) if req.path == "/api/annotation/cnn" => {
                let scale = |key| req.query_get(key).and_then(|s| s.parse::<f64>().ok())
                    .filter(|n| n.is_finite() && *n > 0. && *n <= 1e6);
                self.training.cnn(&req.body, scale("w"), scale("h")).map(|data| Response::bytes("application/octet-stream",data))
            }
            (Method::Post, true) if req.path == "/api/annotation/dataset" =>
                crate::gpu_training::dataset_archive(&req.body).map(|b| Response::bytes("application/zip",b)),
            (Method::Post, true) => {
                let r = self.post_api(&mut req).map(ok_json);
                self.handle.notify();
                r
            }
            (Method::Post, false) => Err(SessionError::not_found("그런 주소가 없습니다.")),
        };
        match result {
            Ok(r) => r,
            Err(e) => err_resp(&e),
        }
    }
}

impl Handler for App {
    fn handle(&self, request: &Request) -> Response {
        self.route(request.clone())
    }

    fn handle_owned(&self, request: Request) -> Response {
        self.route(request)
    }
}
