//! 확인 화면의 HTTP API. 서버(Host·Origin·세션 토큰 검사)는 `pg_httpd`가 맡고, 여기서는 주소마다의 처리만 한다.
//!
//! # 주소
//!
//! | 방식·주소 | 하는 일 |
//! |---|---|
//! | `GET /` | `index.html`. 글 안의 `__SESSION_TOKEN__`을 세션 토큰으로 바꿔 준다(`<meta name="session-token" content="__SESSION_TOKEN__">`). |
//! | `GET /app.js`, `GET /style.css` | 화면 스크립트·스타일 |
//! | `POST /api/inspect` | 본문 = 파일 바이트, 머리말 `X-File-Name` = 퍼센트 인코딩한 파일 이름(`encodeURIComponent`) → `{ id, report }` |
//! | `POST /api/sample?kind=case1\|case2` | 합성 예시를 만들어 검사 → `{ id, report }` (`report.file.synthetic`이 true) |
//! | `GET /api/files` | 메모리에 있는 파일 목록 → `[{ id, in_memory, report }]`. 인수로 받았는데 읽지 못한 파일은 `{ id, in_memory: false, name, error }`. `in_memory`는 미리보기용 파일 바이트가 아직 있는지 |
//! | `GET /api/preview?id=ID&max=1600` | 미리보기(아래 "미리보기" 참고). `max`는 16~8192, 기본 1600. 바이트를 내린 파일이면 410 |
//! | `POST /api/search-number` | 본문 JSON `{ id, value, unit, tolerance_percent }` → 숫자 찾기 결과 |
//! | `POST /api/close` | `{ "ok": true }`로 답한 뒤 프로그램을 끝낸다 |
//!
//! `/api/` 아래는 모두 머리말 `X-Session-Token`에 토큰을 실어야 한다(없으면 403). 오류 응답은 언제나
//! `{ "error": "한국어로 무엇이 문제이고 무엇을 하면 되는지" }`다. 미리보기용 파일 바이트는 최근 8개 또는 합계
//! 1 GiB까지 두고, 넘으면 오래된 파일의 바이트만 내린다(보고는 남아 목록·숫자 찾기는 계속 된다. 미리보기는 410).
//! 보고와 읽기 실패 기록은 64개까지 두고 넘으면 오래된 것부터 버린다(404). 올리기 한도는 1 GiB다.
//! 검사·미리보기·숫자 찾기는 한 번에 하나씩 순서대로 처리한다.
//!
//! # REPORT (검사 보고) JSON
//!
//! 쪽 번호(`page`, `index`, `main_page`)는 0부터, 줄 번호(`line`, `n`)는 1부터다. 값이 없으면 `null`이다.
//!
//! ```text
//! {
//!   "version": "0.2.0",
//!   "file": { "name": "a.tif", "size": 6723410, "synthetic": false },
//!   "tiff": {
//!     "format": "TIFF" | "BigTIFF", "byte_order": "II" | "MM", "byte_order_label": "리틀 엔디안",
//!     "structure_line": "TIFF(II) 1쪽 · 3072x2188 · 8비트 · 팔레트(회색) · 압축 없음 · 스트립 1개",
//!     "main_page": 0,
//!     "pages": [ { "index": 0, "label": "1쪽", "width": 3072, "height": 2188, "bits": [8], "samples": 1,
//!                  "photometric": "...", "compression": "압축 없음",
//!                  "layout": { "kind": "strips" | "tiles" | "none", "count": 1, "tile_width"?: 256, "tile_length"?: 256 },
//!                  "layout_label": "스트립 1개", "thumbnail": false, "tag_count": 15,
//!                  "children": ["1쪽의 EXIF IFD"], "summary": "3072x2188 · ..." } ]
//!   },
//!   "tags": [ { "tag": 256, "name": "ImageWidth", "type": "SHORT", "type_code": 3, "count": 1,
//!               "preview": "3072" (200자 이내), "problem": null | "..." } ],      분석 대상 쪽의 태그
//!   "meta_blocks": [ { "index": 0, "page": 0, "location": "1쪽", "tag": 34682, "tag_name": "FEI_HELIOS",
//!               "kind": "INI" | "XML" | "텍스트" | "base64 XML",
//!               "kind_code": "ini" | "xml" | "text" | "base64_xml",
//!               "decoded_xml": null | "<?xml ...",          base64 XML 블록을 풀어 쓴 글(풀지 못하면 null)
//!               "encoding": "ASCII", "replaced": 0, "value_truncated": false,
//!               "total_lines": 160, "lines_truncated": false,       lines가 20,000줄 한도에서 잘렸는지
//!               "lines": [ { "n": 1, "section": "User", "text": "[User]" } ] } ],
//!   "fei_tags": [ { "page": 0, "location": "1쪽", "tag": 34680, "tag_name": "FEI_SFEG", "count": 81397,
//!               "state": "ini" | "base64_xml" | "empty" | "other" } ],   최상위 쪽의 34680·34682 태그마다
//!   "facts": {                                                  pg_tiff::fei의 잠정 해석
//!     "provisional": true,
//!     "beam": { "kind": "ion" | "electron" | "unknown", "label": "이온빔", "section": "IBeam", "scan_section": "IScan" },
//!     "case": { "code": "case1" | "case2" | "other_tilt" | "not_ion_beam" | "undetermined",
//!               "label": "CASE 1(정면 90° 관찰)", "stage_tilt": ANGLE | null, "tilt_source": SOURCE | null,
//!               "reasons": ["빔: [Beam] Beam=IBeam → 이온빔.", ...] },
//!     "pixel": { "width_nm": 3.37, "height_nm": 3.37, "width_source": SOURCE, "height_source": SOURCE,
//!                "width_from_hfw": false,
//!                "hfw_check": null | { "pixel_width_m", "resolution_x", "resolution_from_tiff", "product_m",
//!                                      "hfw_m", "relative_difference", "consistent" },
//!                "notes": ["..."] },
//!     "user_text_unicode_decoded": "..." | null,
//!     "items": [ { "group": "빔 종류" | "스테이지 기울기" | "기울기 보정" | "스캔 회전" | "픽셀 크기" | "해상도"
//!                           | "데이터 바" | "장비" | "일시" | "촬영 조건" | "사용자 문구",
//!                  "label": "스테이지 기울기", "raw": "0.907571211037051", "number": 0.907571211037051 | null,
//!                  "suffix": "", "note": "0.907… → 라디안으로 읽어 52.00° (도로 읽으면 0.91°)" | null,
//!                  "angle": ANGLE | null, "bool": true | false | null,
//!                  "empty": false,                          값이 빈 줄이면 true(copy 끝에 " (빈 값)")
//!                  "copy": "[Stage] StageT=0.907571211037051", "source": SOURCE } ]
//!   },
//!   "transcribe_lines": [ { "label": "스테이지 기울기", "required": true, "requirement": "필수" | "권장",
//!                  "wanted": "[Stage] StageT", "status": "found" | "missing",
//!                  "copy": "[Stage] StageT=0.907571211037051" | null, "source": SOURCE | null,
//!                  "empty": false,      줄은 있고 값이 비었으면 true(copy는 "[IBeam] TiltCorrectionIsOn= (빈 값)")
//!                  "note": null | "빔 구역([IBeam])에는 없음 · 다른 구역에서 찾음: [Stage]",
//!                  "kind": "cd" | "line" } ],      맨 앞은 CD 자리(kind "cd", 후보가 없으면 status "missing")
//!   "cd_candidates": { "items": [ { "block": 0, "tag": 34682, "tag_name": "FEI_HELIOS", "location": "1쪽",
//!                  "line": 5, "section": "User", "name": "UserText", "raw_line": "UserText=...",
//!                  "reason": "값에 'CD' 낱말" } ], "total": 1, "truncated": false, "limit": 100 },
//!   "decode": { "ok": true, "error": null | "한국어 사유", "error_kind": null | "지원하지 않는 구성",
//!               ok일 때만: "width", "height", "channels", "bits", "file_bits", "palette", "palette_gray",
//!               "rgb", "rgb_gray", "white_is_zero", "alpha_dropped", "min", "max",
//!               "window": { "lo_percent": 0.1, "hi_percent": 99.9, "lo": 0, "hi": 255, "applied": false },
//!               "notes": [] },
//!   "databar": { "meta_height": 140 | 0 | null, "meta_from_key": 140 | null, "meta_from_resolution": 140 | null,
//!                "meta_note": "...", "pixel": null | { "top_row": 2048, "height": 140, "confidence": 0.9, "note": "..." },
//!                "agree": true | false | null, "summary": "..." },
//!   "warnings": ["..."]
//! }
//! SOURCE = { "block": 0, "page": 0, "location": "1쪽", "tag": 34682, "tag_name": "FEI_HELIOS", "section": "Stage",
//!            "key": "StageT", "line": 148, "raw_line": "StageT=0.907571211037051",
//!            "label": "FEI_HELIOS(34682) [Stage] StageT · 148번째 줄" }
//! ANGLE  = { "raw": 0.9075, "degrees_if_radians": 52.0, "degrees_if_degrees": 0.9075,
//!            "unit": "radians" | "degrees" | "undetermined", "unit_label": "라디안", "degrees": 52.0 | null,
//!            "describe": "..." }
//! ```
//!
//! # 숫자 찾기
//!
//! ```text
//! 요청 { "id": 1, "value": 512.3, "unit": "nm" | "um" | "px" | "raw", "tolerance_percent": 0.5 }
//!      unit이 없으면 "nm", tolerance_percent가 없으면 0.5. value가 0이거나 유한하지 않으면 400.
//! 응답 { "id": 1, "value": 512.3, "unit": "nm", "tolerance_percent": 0.5, "pixel_nm": 3.37 | null,
//!        "total": 3, "truncated": false,
//!        "matches": [ { "source": { "kind": "meta", "block", "page", "location", "tag", "tag_name", "section",
//!                                   "line", "decoded", "label" }     decoded: UserTextUnicode를 풀어 쓴 글에서 찾음
//!                               | { "kind": "tag", "page", "location", "tag", "tag_name", "index", "label" },
//!                       "raw_line": "UserText=SAMPLE synthetic CD=512.3nm", "token": "512.3", "token_value": 512.3,
//!                       "interpretation": "나노미터로 저장된 값으로 읽으면 512.3 nm",
//!                       "interpreted_value": 512.3, "relative_error": 0 } ] }   상대 오차 오름차순, 200개 한도
//! ```
//!
//! # 미리보기
//!
//! `application/octet-stream`: `"PGPV"`(4바이트) + 폭 u32 LE + 높이 u32 LE + 축소 배율 f32 LE + 8비트 회색 화소
//! (행 우선, 폭×높이 바이트). 축소 배율은 원본 몇 화소가 미리보기 1화소인지다(1이면 줄이지 않음). 긴 변은
//! `max` 이하이고, 16비트는 0.1~99.9 백분위 창으로 8비트화, 축소는 박스 평균이다.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

use pg_base::json::{Obj, Value};
use pg_base::text::percent_decode;
use pg_httpd::{Handler, Method, Request, Response, ShutdownHandle};
use pg_tiff::TiffError;

use crate::numsearch;
use crate::preview;
use crate::report::{self, Report};
use crate::samples;

/// 화면 파일.
const INDEX_HTML: &str = include_str!("index.html");
const APP_JS: &str = include_str!("app.js");
const STYLE_CSS: &str = include_str!("style.css");

/// `index.html`에서 세션 토큰으로 바꾸는 자리.
pub const TOKEN_PLACEHOLDER: &str = "__SESSION_TOKEN__";
/// `index.html`에서 프로그램 버전으로 바꾸는 자리(`<meta name="app-version" content="__APP_VERSION__">`).
pub const VERSION_PLACEHOLDER: &str = "__APP_VERSION__";
/// 파일 바이트(미리보기용)를 메모리에 두는 파일 수 한도. 넘으면 오래된 파일의 바이트만 내리고 보고는 남긴다.
pub const MAX_FILES: usize = 8;
/// 메모리에 두는 파일 바이트 합계 한도(1 GiB).
pub const MAX_TOTAL_BYTES: u64 = 1 << 30;
/// 보고(장비 정보·옮겨 적을 줄)와 읽기 실패 기록을 두는 개수 한도. 넘으면 오래된 것부터 버린다.
pub const MAX_REPORTS: usize = 64;
/// 바이트를 내린 파일의 미리보기를 물을 때의 안내.
pub const DROPPED_MESSAGE: &str = "이 파일은 메모리에서 내렸습니다(미리보기는 최근 8개까지만 둡니다). 같은 파일을 다시 열면 됩니다. 장비 정보와 옮겨 적을 줄은 그대로 볼 수 있습니다.";
/// 올리기 한도(1 GiB).
pub const MAX_UPLOAD_BYTES: usize = 1 << 30;
/// 파일 이름 최대 글자 수.
const MAX_NAME_CHARS: usize = 255;

/// 메모리에 둔 파일 하나.
pub struct Entry {
    /// 번호(1부터, 프로그램이 도는 동안 다시 쓰지 않는다).
    pub id: u64,
    /// 파일 이름.
    pub name: String,
    /// 파일 바이트(미리보기용). 읽지 못한 파일이거나 메모리에서 내렸으면 `None`.
    pub bytes: Option<Arc<Vec<u8>>>,
    /// 한도 때문에 바이트를 내렸는지.
    pub bytes_dropped: bool,
    /// 검사 보고. 읽지 못한 파일이면 `None`.
    pub report: Option<Arc<Report>>,
    /// 읽지 못한 까닭.
    pub error: Option<String>,
}

impl Entry {
    fn size(&self) -> u64 {
        self.bytes.as_ref().map_or(0, |b| b.len() as u64)
    }

    fn to_json(&self) -> Value {
        match &self.report {
            Some(r) => Obj::new()
                .put("id", self.id)
                .put("in_memory", self.bytes.is_some())
                .put("report", r.to_json())
                .build(),
            None => Obj::new()
                .put("id", self.id)
                .put("in_memory", false)
                .put("name", self.name.as_str())
                .put("error", self.error.as_deref().unwrap_or(""))
                .build(),
        }
    }
}

/// 메모리에 둔 파일들. 파일 바이트는 최근 [`MAX_FILES`]개(합계 [`MAX_TOTAL_BYTES`])까지 두고 넘으면 오래된
/// 것부터 바이트만 내린다. 보고와 읽기 실패 기록은 [`MAX_REPORTS`]개까지 둔다.
pub struct Store {
    next_id: u64,
    items: VecDeque<Entry>,
    max_files: usize,
    max_bytes: u64,
    max_entries: usize,
}

impl Default for Store {
    fn default() -> Self {
        Store::with_limits(MAX_FILES, MAX_TOTAL_BYTES)
    }
}

impl Store {
    /// 한도를 정해 만든다(시험용). 보고 개수 한도는 [`MAX_REPORTS`]와 `max_files` 가운데 큰 값이다.
    pub fn with_limits(max_files: usize, max_bytes: u64) -> Store {
        let max_files = max_files.max(1);
        Store {
            next_id: 0,
            items: VecDeque::new(),
            max_files,
            max_bytes,
            max_entries: MAX_REPORTS.max(max_files),
        }
    }

    fn held_files(&self) -> usize {
        self.items.iter().filter(|e| e.bytes.is_some()).count()
    }

    fn push(&mut self, mut entry: Entry) -> u64 {
        self.next_id = self.next_id.saturating_add(1);
        entry.id = self.next_id;
        let id = entry.id;
        self.items.push_back(entry);
        // 새로 넣은 파일은 혼자 한도를 넘어도 남긴다(올리기 한도가 1 GiB이므로 그 이상 커지지 않는다).
        // 읽기 실패 기록은 바이트가 없으므로 파일 수 한도에 들지 않는다.
        loop {
            let held = self.held_files();
            let over = held > self.max_files || (held > 1 && self.total_bytes() > self.max_bytes);
            if !over {
                break;
            }
            match self.items.iter_mut().find(|e| e.bytes.is_some()) {
                Some(oldest) => {
                    oldest.bytes = None;
                    oldest.bytes_dropped = true;
                }
                None => break,
            }
        }
        while self.items.len() > self.max_entries {
            self.items.pop_front();
        }
        id
    }

    fn total_bytes(&self) -> u64 {
        self.items.iter().map(Entry::size).sum()
    }

    fn get(&self, id: u64) -> Option<&Entry> {
        self.items.iter().find(|e| e.id == id)
    }

    /// 지금 두고 있는 파일 번호들(오래된 것부터).
    #[cfg(test)]
    fn ids(&self) -> Vec<u64> {
        self.items.iter().map(|e| e.id).collect()
    }
}

/// 확인 화면의 처리기.
pub struct App {
    index_html: String,
    shutdown: ShutdownHandle,
    store: Mutex<Store>,
    /// 검사·미리보기·숫자 찾기를 한 번에 하나씩 하게 하는 자물쇠.
    work: Mutex<()>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// 파일 이름 머리말을 읽는다(경로 부분은 버린다).
pub fn file_name_from_header(value: Option<&str>) -> Result<String, String> {
    let Some(raw) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok("이름 없는 파일".to_string());
    };
    let decoded = percent_decode(raw).map_err(|_| {
        "파일 이름(X-File-Name)의 % 표기가 잘못되었습니다. encodeURIComponent로 인코딩해 보내 주세요."
            .to_string()
    })?;
    let base = decoded
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME_CHARS)
        .collect::<String>();
    Ok(if base.is_empty() {
        "이름 없는 파일".to_string()
    } else {
        base
    })
}

fn tiff_error_message(e: &TiffError) -> String {
    match e {
        TiffError::NotTiff(m) | TiffError::Structure(m) => format!(
            "TIFF로 읽을 수 없습니다: {m} 장비에서 저장한 TIFF 파일(.tif, .tiff)인지 확인해 주세요."
        ),
        other => format!("{}: {}", other.kind_label(), other.message()),
    }
}

impl App {
    /// 처리기를 만든다.
    pub fn new(token: &str, shutdown: ShutdownHandle) -> App {
        App {
            index_html: INDEX_HTML
                .replace(TOKEN_PLACEHOLDER, token)
                .replace(VERSION_PLACEHOLDER, report::VERSION),
            shutdown,
            store: Mutex::new(Store::default()),
            work: Mutex::new(()),
        }
    }

    /// 파일을 검사해 메모리에 둔다. 성공하면 (번호, 보고).
    pub fn add_file(
        &self,
        name: &str,
        bytes: Vec<u8>,
        synthetic: bool,
    ) -> Result<(u64, Arc<Report>), String> {
        let built = {
            let _guard = lock(&self.work);
            report::inspect(name, &bytes, synthetic)
        };
        let report = Arc::new(built.map_err(|e| tiff_error_message(&e))?);
        let id = lock(&self.store).push(Entry {
            id: 0,
            name: name.to_string(),
            bytes: Some(Arc::new(bytes)),
            bytes_dropped: false,
            report: Some(Arc::clone(&report)),
            error: None,
        });
        Ok((id, report))
    }

    /// 읽지 못한 파일을 목록에 남긴다(인수로 받은 파일용).
    pub fn add_failure(&self, name: &str, error: &str) -> u64 {
        lock(&self.store).push(Entry {
            id: 0,
            name: name.to_string(),
            bytes: None,
            bytes_dropped: false,
            report: None,
            error: Some(error.to_string()),
        })
    }

    fn file_reply(id: u64, report: &Report) -> Response {
        let body = Obj::new()
            .put("id", id)
            .put("report", report.to_json())
            .build();
        Response::json(200, body.to_json())
    }

    /// 올린 파일을 검사한다. `body`는 요청 본문이다(서버 경로에서는 복사 없이 옮겨 온 것).
    fn inspect(&self, request: &Request, body: Vec<u8>) -> Response {
        let name = match file_name_from_header(request.header("X-File-Name")) {
            Ok(n) => n,
            Err(why) => return Response::error_json(400, &why),
        };
        if body.is_empty() {
            return Response::error_json(
                400,
                "파일 내용이 비어 있습니다. TIFF 파일을 골라 다시 올려 주세요.",
            );
        }
        match self.add_file(&name, body, false) {
            Ok((id, report)) => Self::file_reply(id, &report),
            Err(why) => Response::error_json(422, &why),
        }
    }

    fn sample(&self, request: &Request) -> Response {
        let kind = request.query_get("kind").unwrap_or("");
        let Some((name, bytes)) = samples::sample_for_kind(kind) else {
            return Response::error_json(
                400,
                "kind는 case1 또는 case2여야 합니다. 예: /api/sample?kind=case1",
            );
        };
        match self.add_file(&name, bytes, true) {
            Ok((id, report)) => Self::file_reply(id, &report),
            Err(why) => Response::error_json(500, &why),
        }
    }

    fn files(&self) -> Response {
        let store = lock(&self.store);
        let list: Vec<Value> = store.items.iter().map(Entry::to_json).collect();
        Response::json(200, Value::Arr(list).to_json())
    }

    fn id_param(request: &Request) -> Result<u64, Response> {
        request
            .query_get("id")
            .and_then(|v| v.trim().parse::<u64>().ok())
            .ok_or_else(|| {
                Response::error_json(400, "id(파일 번호)를 숫자로 적어 주세요. 예: ?id=1")
            })
    }

    fn missing(id: u64) -> Response {
        Response::error_json(
            404,
            &format!(
                "{id}번 파일은 메모리에 없습니다. 최근 {MAX_REPORTS}개까지만 두므로 같은 파일을 다시 열어 주세요."
            ),
        )
    }

    fn preview(&self, request: &Request) -> Response {
        let id = match Self::id_param(request) {
            Ok(id) => id,
            Err(r) => return r,
        };
        let max = match request.query_get("max") {
            None => preview::DEFAULT_MAX_SIDE,
            Some(v) => match v.trim().parse::<usize>() {
                Ok(n) if (preview::MIN_MAX_SIDE..=preview::MAX_MAX_SIDE).contains(&n) => n,
                _ => {
                    return Response::error_json(
                        400,
                        &format!(
                            "max(긴 변 화소 수)는 {}~{} 사이의 정수로 적어 주세요.",
                            preview::MIN_MAX_SIDE,
                            preview::MAX_MAX_SIDE
                        ),
                    );
                }
            },
        };
        let bytes = {
            let store = lock(&self.store);
            match store.get(id) {
                None => return Self::missing(id),
                Some(entry) => match &entry.bytes {
                    Some(b) => Arc::clone(b),
                    None if entry.bytes_dropped => {
                        return Response::error_json(410, DROPPED_MESSAGE);
                    }
                    None => {
                        return Response::error_json(
                            422,
                            "이 파일은 읽지 못해 미리보기를 만들 수 없습니다.",
                        );
                    }
                },
            }
        };
        let result = {
            let _guard = lock(&self.work);
            preview::preview_bytes(&bytes, max)
        };
        match result {
            Ok(body) => Response::bytes("application/octet-stream", body),
            Err(e) => Response::error_json(
                422,
                &format!(
                    "미리보기를 만들 수 없습니다({}): {} 장비 정보는 그대로 볼 수 있습니다.",
                    e.kind_label(),
                    e.message()
                ),
            ),
        }
    }

    fn search_number(&self, request: &Request) -> Response {
        let (id, query) = match numsearch::parse_request(&request.body) {
            Ok(v) => v,
            Err(why) => return Response::error_json(400, &why),
        };
        let report = {
            let store = lock(&self.store);
            match store.get(id) {
                None => return Self::missing(id),
                Some(entry) => match &entry.report {
                    Some(r) => Arc::clone(r),
                    None => {
                        return Response::error_json(
                            422,
                            "이 파일은 읽지 못해 숫자를 찾을 수 없습니다.",
                        );
                    }
                },
            }
        };
        let result = {
            let _guard = lock(&self.work);
            numsearch::search(&report, &query)
        };
        Response::json(200, result.to_json(id, &report).to_json())
    }

    fn close(&self) -> Response {
        self.shutdown.request();
        Response::json(200, "{\"ok\":true}".to_string())
    }
}

fn method_not_allowed(allowed: &str) -> Response {
    Response::error_json(
        405,
        &format!("이 주소는 {allowed} 요청만 받습니다. 화면의 단추를 눌러 주세요."),
    )
    .with_header("Allow", allowed)
}

impl Handler for App {
    fn handle(&self, request: &Request) -> Response {
        let get = matches!(request.method, Method::Get | Method::Head);
        let post = request.method == Method::Post;
        match request.path.as_str() {
            "/" | "/index.html" if get => Response::html(self.index_html.clone()),
            "/app.js" if get => Response::javascript(APP_JS),
            "/style.css" if get => Response::css(STYLE_CSS),
            "/api/files" if get => self.files(),
            "/api/preview" if get => self.preview(request),
            // 직접 부르는 시험용 경로. 서버는 아래 handle_owned로 본문을 복사 없이 넘긴다.
            "/api/inspect" if post => self.inspect(request, request.body.clone()),
            "/api/sample" if post => self.sample(request),
            "/api/search-number" if post => self.search_number(request),
            "/api/close" if post => self.close(),
            "/" | "/index.html" | "/app.js" | "/style.css" | "/api/files" | "/api/preview" => {
                method_not_allowed("GET")
            }
            "/api/inspect" | "/api/sample" | "/api/search-number" | "/api/close" => {
                method_not_allowed("POST")
            }
            _ => Response::not_found(),
        }
    }

    /// 서버가 부르는 경로. 올린 파일 본문을 복사하지 않고 옮겨 검사한다(큰 TIFF에서 메모리가 두 벌 들지 않게).
    fn handle_owned(&self, mut request: Request) -> Response {
        if request.method == Method::Post && request.path == "/api/inspect" {
            let body = std::mem::take(&mut request.body);
            return self.inspect(&request, body);
        }
        self.handle(&request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_httpd::{Server, ServerConfig};

    fn app() -> App {
        // 처리기만 시험한다. 서버는 띄우지 않고 종료 손잡이를 얻으려고 묶기만 한다(포트 0).
        let server = Server::bind(ServerConfig::default()).unwrap();
        App::new("tok123", server.shutdown_handle())
    }

    fn body_json(r: &Response) -> Value {
        Value::parse(std::str::from_utf8(r.body()).unwrap()).unwrap()
    }

    #[test]
    fn index_has_the_token_and_assets_are_served() {
        assert!(INDEX_HTML.contains(TOKEN_PLACEHOLDER));
        let a = app();
        let r = a.handle(&Request::new(Method::Get, "/").unwrap());
        assert_eq!(r.status(), 200);
        let html = std::str::from_utf8(r.body()).unwrap();
        assert!(html.contains("<meta name=\"session-token\" content=\"tok123\">"));
        assert!(!html.contains(TOKEN_PLACEHOLDER));
        assert!(INDEX_HTML.contains(VERSION_PLACEHOLDER));
        assert!(!html.contains(VERSION_PLACEHOLDER));
        assert!(html.contains(&format!(
            "<meta name=\"app-version\" content=\"{}\">",
            report::VERSION
        )));
        assert_eq!(
            a.handle(&Request::new(Method::Get, "/app.js").unwrap())
                .status(),
            200
        );
        assert_eq!(
            a.handle(&Request::new(Method::Get, "/style.css").unwrap())
                .status(),
            200
        );
        assert_eq!(
            a.handle(&Request::new(Method::Get, "/nope").unwrap())
                .status(),
            404
        );
        assert_eq!(
            a.handle(&Request::new(Method::Get, "/api/inspect").unwrap())
                .status(),
            405
        );
        assert_eq!(
            a.handle(&Request::new(Method::Post, "/api/files").unwrap())
                .status(),
            405
        );
    }

    #[test]
    fn file_names_are_decoded_and_stripped_of_paths() {
        assert_eq!(
            file_name_from_header(Some("%ED%95%9C%EA%B8%80%20%ED%8C%8C%EC%9D%BC.tif")).unwrap(),
            "한글 파일.tif"
        );
        assert_eq!(
            file_name_from_header(Some("C%3A%5Cdir%5Ca.tif")).unwrap(),
            "a.tif"
        );
        assert_eq!(file_name_from_header(None).unwrap(), "이름 없는 파일");
        assert!(file_name_from_header(Some("%ZZ")).is_err());
    }

    #[test]
    fn upload_search_and_preview_flow() {
        let a = app();
        let spec = pg_tiff::sample::SampleSpec {
            width: 400,
            height: 285,
            ..Default::default()
        };
        let bytes = pg_tiff::sample::sample_fei_tiff(&spec);
        let req = Request::new(Method::Post, "/api/inspect")
            .unwrap()
            .with_header("X-File-Name", "a%20b.tif")
            .with_body(bytes);
        let r = a.handle(&req);
        assert_eq!(r.status(), 200);
        let v = body_json(&r);
        let id = v.get("id").and_then(Value::as_u64).unwrap();
        assert_eq!(
            v.get("report")
                .and_then(|r| r.get("file"))
                .and_then(|f| f.get("name"))
                .and_then(Value::as_str),
            Some("a b.tif")
        );

        let search = Request::new(Method::Post, "/api/search-number")
            .unwrap()
            .with_body(format!("{{\"id\":{id},\"value\":512.3,\"unit\":\"nm\"}}").into_bytes());
        let s = body_json(&a.handle(&search));
        assert!(s.get("total").and_then(Value::as_u64).unwrap() >= 1);

        let p =
            a.handle(&Request::new(Method::Get, &format!("/api/preview?id={id}&max=100")).unwrap());
        assert_eq!(p.status(), 200);
        assert_eq!(&p.body()[..4], b"PGPV");
        let w = u32::from_le_bytes(p.body()[4..8].try_into().unwrap());
        assert_eq!(w, 100);

        let bad =
            a.handle(&Request::new(Method::Get, &format!("/api/preview?id={id}&max=1")).unwrap());
        assert_eq!(bad.status(), 400);
        let gone = a.handle(&Request::new(Method::Get, "/api/preview?id=999").unwrap());
        assert_eq!(gone.status(), 404);
        assert!(
            body_json(&gone)
                .get("error")
                .and_then(Value::as_str)
                .is_some()
        );
    }

    #[test]
    fn server_path_moves_the_upload_and_gives_the_same_report() {
        let spec = pg_tiff::sample::SampleSpec {
            width: 400,
            height: 285,
            ..Default::default()
        };
        let bytes = pg_tiff::sample::sample_fei_tiff(&spec);
        let req = Request::new(Method::Post, "/api/inspect")
            .unwrap()
            .with_header("X-File-Name", "a%20b.tif")
            .with_body(bytes);
        let lent = app().handle(&req);
        let owned = app().handle_owned(req);
        assert_eq!(owned.status(), 200);
        assert_eq!(owned.body(), lent.body());
        // 다른 주소는 handle과 같은 길로 간다.
        let a = app();
        assert_eq!(
            a.handle_owned(Request::new(Method::Get, "/nope").unwrap())
                .status(),
            404
        );
        assert_eq!(
            a.handle_owned(Request::new(Method::Get, "/api/inspect").unwrap())
                .status(),
            405
        );
        assert_eq!(
            a.handle_owned(Request::new(Method::Post, "/api/inspect").unwrap())
                .status(),
            400
        );
        assert_eq!(
            a.handle_owned(Request::new(Method::Get, "/api/files").unwrap())
                .status(),
            200
        );
    }

    #[test]
    fn truncated_upload_still_reports_and_previews() {
        let spec = pg_tiff::sample::SampleSpec {
            width: 256,
            height: 192,
            ..Default::default()
        };
        let full = pg_tiff::sample::sample_fei_tiff(&spec);
        let cut = full[..full.len() - 5000].to_vec();
        let a = app();
        let r = a.handle_owned(
            Request::new(Method::Post, "/api/inspect")
                .unwrap()
                .with_header("X-File-Name", "cut.tif")
                .with_body(cut),
        );
        assert_eq!(r.status(), 200);
        let v = body_json(&r);
        let id = v.get("id").and_then(Value::as_u64).unwrap();
        let report = v.get("report").unwrap();
        let decode = report.get("decode").unwrap();
        assert_eq!(decode.get("ok").and_then(Value::as_bool), Some(true));
        let p = a.handle(&Request::new(Method::Get, &format!("/api/preview?id={id}")).unwrap());
        assert_eq!(p.status(), 200);
        assert_eq!(&p.body()[..4], b"PGPV");
    }

    #[test]
    fn non_tiff_and_empty_uploads_are_refused() {
        let a = app();
        let r = a.handle(
            &Request::new(Method::Post, "/api/inspect")
                .unwrap()
                .with_body(b"plain text".to_vec()),
        );
        assert_eq!(r.status(), 422);
        let msg = body_json(&r)
            .get("error")
            .and_then(Value::as_str)
            .unwrap()
            .to_string();
        assert!(msg.contains("TIFF"), "{msg}");
        let empty = a.handle(&Request::new(Method::Post, "/api/inspect").unwrap());
        assert_eq!(empty.status(), 400);
        let sample = a.handle(&Request::new(Method::Post, "/api/sample?kind=nope").unwrap());
        assert_eq!(sample.status(), 400);
    }

    fn file_entry(n: usize) -> Entry {
        Entry {
            id: 0,
            name: n.to_string(),
            bytes: Some(Arc::new(vec![1; n])),
            bytes_dropped: false,
            report: None,
            error: None,
        }
    }

    fn failure_entry() -> Entry {
        Entry {
            id: 0,
            name: "x".into(),
            bytes: None,
            bytes_dropped: false,
            report: None,
            error: Some("오류".into()),
        }
    }

    /// 바이트를 두고 있는 파일 번호들.
    fn held(store: &Store) -> Vec<u64> {
        store
            .items
            .iter()
            .filter(|e| e.bytes.is_some())
            .map(|e| e.id)
            .collect()
    }

    #[test]
    fn store_keeps_bytes_of_the_latest_eight_and_every_report() {
        let mut store = Store::default();
        store.push(failure_entry());
        for _ in 0..10 {
            store.push(file_entry(10));
        }
        // 보고와 실패 기록은 모두 남고, 바이트는 최근 8개만 남는다. 실패 기록은 8개에 들지 않는다.
        assert_eq!(store.ids(), (1..=11).collect::<Vec<u64>>());
        assert_eq!(held(&store), vec![4, 5, 6, 7, 8, 9, 10, 11]);
        assert!(store.get(1).unwrap().error.is_some());
        assert!(store.get(2).unwrap().bytes_dropped);
        assert!(!store.get(11).unwrap().bytes_dropped);
        // 보고 개수 한도를 넘으면 오래된 것부터 버린다.
        for _ in 0..MAX_REPORTS {
            store.push(file_entry(1));
        }
        assert_eq!(store.items.len(), MAX_REPORTS);
        assert!(store.get(11).is_none());
    }

    #[test]
    fn store_drops_old_bytes_over_the_byte_limit() {
        // 1 GiB를 실제로 잡지 않도록 작은 한도로 같은 규칙을 시험한다.
        let mut store = Store::with_limits(8, 25);
        store.push(file_entry(10));
        store.push(file_entry(10));
        assert_eq!(held(&store), vec![1, 2]);
        store.push(file_entry(10));
        assert_eq!(held(&store), vec![2, 3]);
        assert_eq!(store.total_bytes(), 20);
        // 한도보다 큰 파일 하나는 혼자 남는다.
        store.push(file_entry(30));
        assert_eq!(held(&store), vec![4]);
        // 읽지 못한 파일(바이트 없음)은 합계에도, 파일 수에도 들지 않는다.
        store.push(failure_entry());
        assert_eq!(held(&store), vec![4]);
        store.push(file_entry(20));
        assert_eq!(held(&store), vec![6]);
        assert_eq!(store.total_bytes(), 20);
        assert_eq!(store.ids(), vec![1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn dropped_files_keep_their_report_and_preview_says_gone() {
        let a = app();
        let spec = pg_tiff::sample::SampleSpec {
            width: 64,
            height: 46,
            ..Default::default()
        };
        let bytes = pg_tiff::sample::sample_fei_tiff(&spec);
        let mut ids = Vec::new();
        for _ in 0..(MAX_FILES + 1) {
            ids.push(a.add_file("a.tif", bytes.clone(), false).unwrap().0);
        }
        let first = ids[0];
        let list = body_json(&a.handle(&Request::new(Method::Get, "/api/files").unwrap()));
        let list = list.as_array().unwrap();
        assert_eq!(list.len(), MAX_FILES + 1);
        let entry = list
            .iter()
            .find(|e| e.get("id").and_then(Value::as_u64) == Some(first))
            .unwrap();
        assert_eq!(entry.get("in_memory").and_then(Value::as_bool), Some(false));
        assert!(entry.get("report").is_some());
        let last = list.last().unwrap();
        assert_eq!(last.get("in_memory").and_then(Value::as_bool), Some(true));

        let p = a.handle(&Request::new(Method::Get, &format!("/api/preview?id={first}")).unwrap());
        assert_eq!(p.status(), 410);
        let msg = body_json(&p)
            .get("error")
            .and_then(Value::as_str)
            .unwrap()
            .to_string();
        assert!(
            msg.contains("메모리에서 내렸습니다") && msg.contains("다시 열면"),
            "{msg}"
        );
        // 숫자 찾기는 보고로 계속 된다.
        let search = Request::new(Method::Post, "/api/search-number")
            .unwrap()
            .with_body(format!("{{\"id\":{first},\"value\":512.3,\"unit\":\"nm\"}}").into_bytes());
        let s = a.handle(&search);
        assert_eq!(s.status(), 200);
        assert!(body_json(&s).get("total").and_then(Value::as_u64).unwrap() >= 1);
    }
}
