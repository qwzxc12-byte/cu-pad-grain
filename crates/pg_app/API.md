# cu-pad-grain 서버 API

화면(ui/)과 서버(pg_app·pg_session) 사이의 약속이다. 서버는 `127.0.0.1`에만 묶이고, 모든 `/api/` 요청에는
`X-Session-Token` 머리말(화면 파일 `<meta name="session-token">`의 값)이 있어야 한다. POST에는 브라우저가 붙이는
`Origin`이 같은 주소여야 한다(pg_httpd가 검사한다).

아래 ```` ```json example=이름 ```` 블록은 실제 응답과 꼴을 대조하는 시험(`tests/http.rs`, `tests/api_doc.rs`)이 읽는다.
키 `"…"`가 있는 객체는 일부만 적은 것이다.

## 1. 흐름

화면 단계는 넷이고 서버 단계(`stage`)는 셋이다.

| 화면 | 서버 `stage` | 하는 일 |
|---|---|---|
| 1 입력 | `collect` | 파일·폴더 올리기, 시편(CASE)·분석 고르기, 픽셀 크기 넣기 |
| 2 ROI 확인 | `roi` | 자동 ROI(분석 2면 접합선·void도)를 보고 틀린 것만 고친다. void 검출이 뒤에서 돈다 |
| 3 결과 | `results` | grain 분석이 뒤에서 돌고, 끝나면 결과를 본다 |
| 4 보고서 | `results` | 제목을 정하고 HTML·Excel을 저장한다 |

- 조건은 폴더 이름으로 정한다(첫 폴더마다, 그 아래 폴더가 둘 이상이면 둘째 폴더). 폴더 없이 올린 파일은 `기본 조건`.
- `case1`은 정면 90°인 접합 pad이고, `case2`는 단면 관찰각 θ를 지정할 수 있는 FIB 구조물이다. θ의 기본값은 52°다. 스테이지 기울기는 CASE 판정에 쓰고 관찰각은 길이 계산에 쓴다.
  장비 정보로 자동 판별한 값이 기본이다.
- 분석: `grain`(결정 size) / `joint`(joint void + 결정 size: 접합선 위아래를 나눠 재고 BIF·GPD·void 수를 낸다).
  CASE 1의 기본은 `joint`, CASE 2는 늘 `grain`이다.
- 한 이미지에는 구조물 하나만 분석한다. 자동 ROI가 구조물을 둘 이상 찾은 이미지는 `구조물이 여러 개라 제외`로
  자동으로 빠진다(2단계에서 [다시 넣기]로 되살려 ROI를 그릴 수 있다). 이온빔 영상이 아닌 이미지도 빠진다.
- 확인 표시(`flags`)는 넷뿐이다: `roi_check`(ROI 확인), `bond_check`(분석 2의 접합선 확인), `void_check`(void 확인),
  `analysis_failed`(분석 실패). 확인하지 않아도 분석은 시작할 수 있다(자동 값으로 분석하고 보고서 부록에 '확인 안 함'으로 적는다).
- 조건이 여럿이면 ROI에서 같은 CASE의 전체 사진과 접합 사진을 나누어 기준 조건을 고른다. 기본값은 이름순 첫 조건이다. 위·아래 pad와 접합면은 같은 기준을 쓴다. 선택한 기준이 미산출이면 다른 조건으로 바꾸지 않는다.

## 2. 오류

앱 오류는 `{"error": {"code", "message"}}`이고 `message`는 그대로 보여 줄 한국어 문장이다.

| code | HTTP | 뜻 |
|---|---|---|
| `bad_request` | 400 | 요청 꼴·값이 틀림 |
| `wrong_stage` | 409 | 지금 단계에서 할 수 없음 |
| `not_ready` | 409 | 다음 단계로 갈 조건이 모자람, 그림이 아직 없음 |
| `already_uploaded` | 409 | 같은 경로·같은 내용 파일을 다시 올림(화면은 '건너뜀') |
| `candidate_changed` | 409 | 확인하려던 접합선 후보가 그사이 바뀜(다시 읽어 새 후보를 보인다) |
| `not_found` | 404 | 없는 이미지·조건·주소 |
| `too_large` | 413 | 이미지 수·화소 합·파일 크기 한도 |
| `unreadable_file` | 422 | 읽을 수 없는 파일 |
| `internal` | 500 | 프로그램 결함 |

pg_httpd가 거절한 요청(토큰·Host·Origin)은 403 `{"error": "문장"}`이다.

```json example=error
{
  "error": { "code": "not_ready", "message": "픽셀 크기를 넣어 주세요(1장)." }
}
```

## 3. GET

| 주소 | 응답 |
|---|---|
| `/api/view` | 지금 단계의 세션 보기(4절) |
| `/api/intercept-review` | `X-Result-Version` 필수. 현재 수동 대조 내역을 받는다. `?ref=…&position=single&lines=5`를 주면 자동값과 조건 이름이 없는 시험선만 받는다. 부위는 single, upper, lower 중 하나이며 방향별 최대 선 수는 5·10·20·64다. |
| `/api/results` | 결과 표(5절). `results` 단계에서만 |
| `/api/image?ref=&kind=&max=&format=` | 그림. `kind`: `base`(분석용 영상), `thumb`(긴 변 256 이하), `boundaries`(grain 경계 투명 PNG, 분석 뒤), `voids`(void 투명 PNG: 의심 주황·확정 빨강, void를 찾은 뒤). `max` 긴 변(16~8192, 기본 1600), `format` `png`(기본)·`jpeg`. 머리말 `X-Image-Scale`(원본 몇 화소가 그림 1화소), `X-Image-Width`, `X-Image-Height` |
| `/api/report.html?tz=` / `/api/report.xlsx?tz=` | 보고서 파일(`Content-Disposition: attachment`, `X-File-Name`). `results` 단계에서 분석이 끝난 뒤. `tz`는 UTC보다 앞선 분(한국 540). 선택 머리말 `X-Report-Title`에 화면에서 확인한 제목을 `encodeURIComponent`로 보내면 실제 파일 제목이 다를 때 409로 중단 |
| `/api/report/data?max=&tz=` | 보고서 자료 JSON(pg_report `ReportInput`, 개발·시험용) |

분석이 완료된 이미지의 `/api/image`는 `kind=contrast`(대비 보정), `edges`(Canny 후보),
`seeds`(거리 지도와 빨간 씨앗), `watershed`(초기 영역 번호별 색)도 받는다. 현재 이미지의 분석 캐시에 있는
PNG 미리보기는 긴 변 기준 최대 640화소이며, Watershed 색상 지도는 최대 768화소까지 저장한다. `X-Image-Scale`은 원본 기준이다.
`/api/results`의 이미지별 `process`에는 `seeds`, `before_merge`, `final_regions` 개수가 들어간다.
앱은 Watershed 영역을 유지하고 ROI 안의 빈 경계 화소를 인접 영역에 배정한 지도로 경계와 측정값을 만든다.
씨앗 영역과 이어지지 않은 ROI 조각은 각각 독립 영역으로 측정하며, 그 개수는 `unseeded_regions`에 담긴다.
해당 입력으로 완료된 단계 그림이 없으면 `process`는 null이고 그림 요청은 `not_ready`다.

## 4. 세션 보기 `GET /api/view`

모든 단계에 공통으로 있는 키: `stage`, `stage_label`, `steps`, `program_version`, `fib_angle_deg`, `memory_notice`, `image_count`,
`seq`(보기의 차례 번호. 더 큰 쪽이 새 상태이고, 이미 받은 것보다 작은 보기는 버린다),
`progress`(void 검출·분석 진행. `running`이면 화면이 1초마다 다시 읽는다), `report_title`(정한 제목, 없으면 조건 이름으로 만든 제목).

세션의 `result_version`은 분석 시작, 결과에서 검출 설정 변경, 수동 대조 제출 때 증가한다. 결과 표·그림·분석 기반 학습 샘플 조회와 생성·보고서 자료·HTML·Excel 요청에 `X-Result-Version` 머리말을 붙인다. 결과에서 제목이나 검출 설정을 바꿀 때는 본문에 `version` 문자열을 보낸다. 번호나 단계가 달라졌으면 409로 거절한다. 직접 연 원본의 학습 샘플은 별도 원본 ID로 확인한다.

입력 화면의 조건·Die·축척 변경, 사진 제거, 초기화와 ROI 이동에 `input_key`를 보내면 현재 사진·조건·축척과 대조한다. 불일치하면 409 `input_changed`로 거절한다. 최신 보기를 받은 뒤 초안과 비교한다. 같은 원본이나 같은 Die ID는 대표 사진 한 장만 남긴다.

0.4.39부터 `fib_angle_deg`는 세션 공통 FIB 관찰각(°)이다. 사진별 지정이 우선이며 모든 사진을 지우면 기본값 52°로 돌아간다. 입력, ROI, 결과의 `images[].correction`은 아래 계산을 공통으로 기록한다.

- `view_angle_deg`는 실제 사용한 각도다. `individual`은 사진별 지정 여부이며 `stage_tilt_deg`와 `device_angle_deg`는 장비 기록을 해석한 각도다.
- `target`은 1/sin θ, `device_factor`는 장비 보정 배율, `factor`는 목표를 장비 배율로 나눈 추가 세로 배율이다. `px_w_nm`과 `px_h_nm`은 최종 nm/px다. 보정 전 바탕값은 기존대로 PixelWidth를 우선하며 화소 높이 차이는 안내한다.
- `device_code`는 장비 기록(`meta_on`, `meta_off`), 사용자 응답(`user_yes`, `user_no`, `user_unknown`), 미기록·판독 불가·미정(`no_record`, `unreadable`, `undecided`)을 구분한다. `device`는 해당 설명이다. 사용자가 이미 보정했음을 확인하면 `factor`는 1이다. CASE 2에서 미확인(`unverified`)은 장비 배율 1을 가정한다. `provisional`은 장비 배율 해석이 잠정적인 경우다.
- 입력 단계의 `calibration`에는 스테이지·화소 원문과 축척·회전 주의사항이 있다. 측정 결과에서 만든 학습 샘플의 `sample.json`에도 최종 화소 크기와 `correction`이 기록된다.

ROI 편집과 검출 설정, 분석 시작은 `roi_key`로 사진 구성·포함 여부·조건·축척·ROI·접합선·검출 설정을 대조한다. 자동 void 계산의 진행률은 이 값에 영향을 주지 않는다. 분석 시작 시 `references`에 현재 묶음마다 `{"id":"case1-joint","condition":"조건 A"}` 꼴로 하나씩 보낸다. 기존 호출처럼 생략하면 저장된 선택 또는 기본값을 사용한다.

`review_count`는 보관 중인 사진·부위별 수동 기록 수다. 결과 표의 사진별 수는 현재 분석과 일치하는 기록만 센다. `GET /api/intercept-review`의 `rows`와 `pairs`에는 현재 대조와 비교가, `inactive`에는 설정·포함 여부가 달라진 이전 기록이 들어간다. 각 기록에 `source_version`이 있다. `pairs[].stats.verdict`는 구간 계산 결과이고, `assessment`와 `guidance`는 표본 수·교차점·산포를 함께 본 해석이다. 시험선 요청의 `replaces`는 재제출 시 교체 여부, `low_crossings`는 교차점 부족 기준이다. `changes`에는 완료된 결과 요청 사이에 바뀐 항목을 최근 20건까지 표시한다.

### 4.1 1 입력(`collect`)

- `images[]`: 올린 이미지(조건 순서 → 경로 순). `needs_pixel`이면 픽셀 크기를 물어야 한다. `case`는 지금 쓸 CASE,
  `auto_case`는 장비 정보로 판별한 CASE(없으면 null), `case_by_user`는 CASE를 사용자가 정했는지.
  `excluded`가 있으면 자동으로 빠진 이미지다.
  - `pixel`: `ask`(픽셀 크기를 사용자에게 받는 이미지인지. 장비 정보에 있으면 false), `value`(넣은 값), `own`(이 이미지에 따로
    넣었는지), `recorded_nm`(장비 정보 값), `w_nm`·`h_nm`(지금 쓰는 가로·세로 nm/px, 세로는 보정 포함. 못 정했으면 null).
  - `device`의 `ask`는 보정 기록을 읽을 수 없는 CASE 2에서 높이 보정 여부를 지정할 수 있다는 뜻이다. 자동 판별한 CASE 2의 답은 선택 사항이며, 수동 판별에서만 답이 필수다.
    `answer`(`yes` 보정함 / `no` 보정하지 않음 / `unknown` 모름 / null 아직 안 고름), `label`, `factor`(세로에 곱하는 남은 배율),
    `unverified`('장비 보정 여부 미확인').
- `conditions[]`: 조건마다 `auto_case`(장비 정보 판별, 조건 안에서 다르거나 없으면 null), `case`(지금 쓸 CASE),
  `case_chosen`(사용자가 골랐는지), `analysis`(CASE 1 이미지가 있으면 그 이미지의 분석), `needs_pixel`(픽셀 크기가 없는 장수).
  `cases[]`는 지금 쓰는 CASE마다의 장수(case가 null이면 아직 모름), `case_mixed`는 그것이 둘 이상인지, `auto_mixed`는 장비 정보 판별이
  섞였는지, `unknown_case`는 장비 정보로 알 수 없는 장수, `missing_case`는 그 이미지들에만 쓰기로 고른 CASE.
- `pixel`: `needed`(픽셀 크기가 없는 장수), `bulk`(한 번에 넣기가 바꾸는 장수: 따로 넣은 이미지는 빠진다),
  `value`(한 번에 넣은 값, 없거나 여럿이면 null).
- `next`: `{action: "start_roi", label, can, reasons}`. `can`이 거짓이면 `reasons`를 보인다.

```json example=view_collect
{
  "stage": "collect",
  "result_version": 0,
  "review_count": 0,
  "input_key": "입력값 SHA-256",
  "stage_label": "1 입력",
  "steps": [{ "step": 1, "id": "collect", "label": "입력", "current": true }],
  "program_version": "0.4.39",
  "fib_angle_deg": 52,
  "memory_notice": "올린 이미지와 결과는 …",
  "image_count": 5,
  "progress": { "running": false, "done": 0, "total": 0, "current": null, "message": "" },
  "report_title": "조건 A · 조건 B grain size 비교",
  "images": [
    {
      "ref": "i0123456789ab",
      "file_name": "die 0.tif",
      "path": "로트/조건 A/die 0.tif",
      "condition": "f0123456789ab",
      "source_id": "원본 SHA-256",
      "review_count": 0,
      "die_id": null,
      "condition_name": "조건 A",
      "case": "case1",
      "auto_case": "case1",
      "correction": {
        "view_angle_deg": 90, "individual": false, "stage_tilt_deg": 52,
        "device_angle_deg": null, "device_factor": 1, "target": 1, "factor": 1,
        "device": "장비 보정 꺼짐(장비 정보)", "device_code": "meta_off",
        "unverified": false, "provisional": false, "px_w_nm": 3.37, "px_h_nm": 3.37
      },
      "calibration": { "stage_raw": "StageT=0.90757", "pixel_raw": "PixelWidth=3.37e-9", "notes": [], "rotation_warning": null },
      "case_by_user": false,
      "analysis": "joint",
      "needs_pixel": false,
      "pixel": { "ask": false, "value": null, "own": false, "recorded_nm": 3.37, "w_nm": 3.37, "h_nm": 3.37 },
      "device": { "ask": false, "answer": null, "label": "장비 보정 꺼짐(장비 정보)", "factor": 1, "unverified": false },
      "width": 384,
      "height": 270,
      "excluded": { "code": "multiple_structures", "reason": "구조물이 여러 개라 제외", "can_restore": true }
    }
  ],
  "conditions": [
    {
      "id": "f0123456789ab",
      "name": "조건 A",
      "image_count": 2,
      "auto_case": "case1",
      "case": "case1",
      "case_chosen": false,
      "case_mixed": false,
      "auto_mixed": false,
      "unknown_case": 0,
      "missing_case": null,
      "cases": [{ "case": "case1", "count": 2 }],
      "case_label": "CASE 1 접합 pad",
      "analysis": "joint",
      "analysis_label": "joint void + 결정 size",
      "needs_pixel": 0
    }
  ],
  "pixel": { "needed": 1, "bulk": 1, "value": 3.37 },
  "warnings": ["같은 내용의 파일이 …"],
  "example_loaded": false,
  "limits": { "max_images": 300, "max_file_bytes": 1073741824 },
  "next": { "action": "start_roi", "label": "다음", "can": false, "reasons": ["픽셀 크기를 넣어 주세요(1장)."] },
  "seq": 7
}
```

### 4.2 2 ROI 확인(`roi`)과 3 결과(`results`)

- `images[]`: 확인이 필요한 이미지(`needs_check`)가 맨 앞, 뺀 이미지가 맨 뒤(그 안에서는 조건 순서 → 경로 순).
  - `shape.roi`: ROI 꼭짓점 `[[x, y], ...]`(분석용 영상의 화소 가장자리 좌표). `roi_edited`: 손으로 고쳤는지.
    `cut_edges`: 사용자가 고른 'Cu 내부를 자른 변'의 번호(변 `i`는 꼭짓점 `i`에서 `i+1`로). 그 변에서 끝난 절편은 ½로 세고 닿은 grain은 평균 ECD에서 뺀다.
  - `shape.bond`: 분석 2의 접합선 `{y0, slope, source, label, review, candidate, state}`(`label`·`review`는 화면·보고서가 함께 쓰는 이름(자동 / 후보(확인 안 함) / 자동 후보 확인 / 직접 위치 수정)과 검토 상태, `candidate`는 확인할 후보의 지문(자신 있는 자동 선이나 직접 고친 선이면 null), `source`: `auto`·`candidate`(확인 안 한 후보)·`confirmed`(지금 후보를 [맞음])·`manual`, y = y0 + slope·x, `state`: `auto`·`candidate`(확인 필요 후보)·`manual`).
    고르는 순서: 사용자가 끈 선 → ROI 안에서 찾은 선(ROI를 고치면 새 ROI로 다시 찾는다) → pad 찾기가 절연막에서 찾은 선.
    없으면 null이고, 그 이미지는 ROI 전체로 결정 size만 잰다(BIF·GPD·void 없음). 선을 그으면 분석 2 전체로 다시 잰다.
  - `shape.voids`는 접합 분석에서만 제공한다. `state`는 `computing`(계산 중), `no_line`(접합선 없음), `auto`, `needs_confirm`, `not_found`(판독 불가)다. `count`는 계면 void와 주변 pore를 합친 확정 수이고 `suspected`는 의심 수다. 판독 불가는 0과 구분해 개수를 비운다. `revision`은 현재 ROI와 접합선에 해당하는 그림의 식별자이며 `reason`은 확인이 필요한 이유다.
  - `flags[]`: `{code, label, message, sig, can_accept, resolved}`(`sig`는 지금 자동 값의 지문). `can_accept`이면 [맞음]을 누를 수 있다.
  - `analysis_state.state`: `not_started`(2단계), `queued`, `running`, `done`, `failed`, `waiting`(void 찾는 중, `message`에 사유), `excluded`, `not_ready`.
- `summary`: `total`, `to_check`(확인이 필요한 장수), `excluded`, `analyzable`.
- `next`(2단계): `{action: "start_analysis", label: "분석 시작"}` 또는 이미 모두 분석했으면 `{action: "results", label: "결과 보기"}`.
  분석할 이미지가 하나도 없으면(모두 빠짐) `can: false`이고 `reasons`에 사유가 있다.
- 3단계에는 `results_ready`(분석이 다 끝났는지)와 `next: {action: "report"}`가 있다.

```json example=view_roi
{
  "…": "",
  "stage": "roi",
  "fib_angle_deg": 52,
  "roi_key": "분석 대상과 설정의 SHA-256",
  "review_count": 0,
  "references": [{"id":"case1-joint","label":"CASE 1 · 위·아래 pad와 접합면","choices":["조건 A","조건 B"],"selected":null}],
  "images": [
    {
      "review_count": 0,
      "die_id": null,
      "px_w_nm": 8,
      "px_h_nm": 8,
      "correction": {
        "view_angle_deg": 90, "individual": false, "stage_tilt_deg": 52,
        "device_angle_deg": null, "device_factor": 1, "target": 1, "factor": 1,
        "device": "장비 보정 꺼짐(장비 정보)", "device_code": "meta_off",
        "unverified": false, "provisional": false, "px_w_nm": 8, "px_h_nm": 8
      },
      "scale_manual": false,
      "ref": "i0123456789ab",
      "file_name": "die 0.tif",
      "path": "로트/조건 A/die 0.tif",
      "condition": "f0123456789ab",
      "condition_name": "조건 A",
      "case": "case1",
      "analysis": "joint",
      "width": 384,
      "height": 270,
      "included": true,
      "excluded": null,
      "shape": {
        "roi": [[10.5, 20.0], [370.0, 20.0], [370.0, 250.0], [10.5, 250.0]],
        "roi_edited": false,
        "cut_edges": [],
        "bond": { "y0": 135.2, "slope": 0.001, "source": "auto", "label": "자동", "review": "확인 필요 없음", "candidate": null, "state": "auto" },
        "voids": null
      },
      "flags": [
        { "code": "roi_check", "label": "ROI 확인", "message": "ROI가 Cu 영역과 맞는지 봐 주세요.", "sig": "0123456789abcdef", "can_accept": true, "resolved": false }
      ],
      "needs_check": true,
      "analysis_state": { "state": "not_started", "message": "" }
    }
  ],
  "summary": { "total": 5, "to_check": 1, "excluded": 0, "analyzable": 5 },
  "conditions": [],
  "next": { "action": "start_analysis", "label": "분석 시작", "can": true, "reasons": [] }
}
```

```json example=view_results
{
  "…": "",
  "stage": "results",
  "results_ready": true,
  "next": { "action": "report", "label": "보고서", "can": true, "reasons": [] }
}
```

## 5. 결과 `GET /api/results`

`local_clahe`는 타일 크기 64 px, clip limit 1을 쓴다. `weak_steps`는 같은 보정 뒤 ROI의 3×3 블록에서
양쪽 평균 차가 2~16 DN인 안정된 구간을 모아 밝기 변환표를 만든다. 변환표의 추가 보정량은 최대 ±8 DN이다.
분할 과정의 `contrast_label`과 `method_label`은 각각 실제로 사용한 대비 보정과 경계 검출 방법의 표시 이름이다.
ROI·결과 단계의 세션 보기와 결과 응답에는 `edge_sensitivity`가 있다. `contrasts`는 CASE별 대비 보정 ID, `contrast_choices`는 선택 가능한 대비 보정 목록이다. `methods`는 CASE별 방법 ID, `choices`는 지원 방법의 `value`·`label` 목록이다.
`ds_unet_initial`은 시드 20261201로 초기화한 미학습 모델을 사용한다. `ds_unet_adapted`는 배포한 `DS.pt`와 `best-head.pt`를 사용한다.
`ds_checkpoint`는 실행 파일 옆 `cu-ds-model/checkpoints`의 전체 GrainBoundaryDS 또는 ConvNeXt-T U-Net 가중치를 읽는다. `checkpoint_files`는 실행 시 발견한 이름 목록이다. CASE별 선택은 `checkpoints`와 `weak_profiles`에서 확인한다. 설정 요청에는 `checkpoint`(파일 이름)와 `weak_profile`(불리언)을 보낸다. 파일을 직접 고른 경우 `POST /api/settings/edge-sensitivity/file`에 .pt 바이트를 보내며, 파일 이름과 JSON 설정은 각각 X-File-Name과 X-Boundary-Plan 머리말에서 퍼센트 디코딩한다. 응답의 checkpoint_files에는 로컬에 등록한 가중치도 포함된다. 파일 내용의 SHA-256이 분석 캐시 키에 포함된다. 민감도 40은 파일의 threshold, starting_threshold, 0.65 순서로 기준 문턱을 정한다.
세 방법은 로컬 Python 환경에서 대비 보정 영상의 경계 점수를 구하고, ROI 안에서 문턱을 넘거나 같은 화소를 가는 선으로 만들어 Watershed에 전달한다. 경계 점수는 영상을 90°씩 4번 돌린 것과 좌우로 뒤집은 것을 합친 8가지 입력의 평균이다. ROI 점수의 95번째 백분위수를 P95라 할 때 문턱에 min(1, max(0.2, 0.8 × P95) / 0.65)를 곱한다. 점수가 약한 영상에서만 문턱이 내려간다.
웹 앱의 새 세션과 `/api/images/clear` 뒤에는 CASE 1·2 모두 `method = r3_ds_pair`, `checkpoint = r3-ds384.pt`로 시작한다. 별도 설정 요청 없이 `/api/stage`로 분석을 시작해도 동일하다. 첫 사용 때 기준 가중치의 전용 사본과 SHA-256을 확인한다. 파일이 없거나 검증·CUDA 실행에 실패하면 다른 모델로 바꾸지 않는다. 직접 선택한 설정은 해당 CASE에만 적용되고 ROI 단계로 돌아가도 유지된다. Canny를 쓰려면 해당 CASE에 `method = canny`를 보낸다.

`r3_ds_pair`는 R3 DS 전체 개발셋 가중치 또는 여기에서 이어 학습한 회사 DS 후보를 사용한다. 기본 대비 보정과 영역 쌍 병합 문턱 0.4를 고정하고, 병합기의 결정립 번호 지도를 측정 단계에 직접 전달한다. 중간 미리보기가 없으면 이미지별 `process`는 null이다. 최종 분석 방법과 가중치는 보고서의 `case_settings`에서 확인한다.

`POST /api/learning/diagnostics`는 해당 세션의 로컬 실행 환경을 비동기로 검사한다. 본문 `{}`는 기존 결과를 재사용하며 `{"refresh":true}`는 재진단을 요청한다. 실행 중인 진단이 있으면 그 상태만 돌려준다. `GET /api/learning/diagnostics`는 검사 없이 상태만 읽는다. `state`는 `idle`, `checking`, `ready`, `error` 중 하나다. 완료 결과의 `checks` 배열은 각 항목의 `name`, `ok`, `detail`을 제공한다. Python 실행 자체가 실패한 경우에는 `message`로 이유를 알린다. 실제 합성 영상 추론은 명령줄 `train check`에서 수행한다.

`GET /api/learning/checkpoints`는 학습에 선택할 수 있는 파일 키를 `{"files":[...]}`로 반환한다. `POST /api/learning/start` 요청의 JSON 헤더에 `"model":"ds-unet"`과 `"checkpoint":"r3-ds384.pt"`처럼 파일 키를 보낸다. 학습 상태와 완료 결과는 `GET /api/learning/status`에서 얻는다. 회사 전이학습의 완료 결과에는 시작 가중치 SHA-256, 검증에서 고른 epoch, 학습 전후 개수·중앙 ECD 오차와 결정립 F1이 포함된다. 최종 평가 Die는 0.4.31부터 최종 평가 화면 또는 배포 CMD의 `compare` 명령으로 별도 채점한다.

0.4.30부터 R3 DS 호환 모델은 `result.validation.postprocessing = "r3_ds_pair"`를 반환한다. `pair_threshold`는 고정 병합 정지값이고 `threshold`와 `before_threshold`는 null이다. `methods`는 `before`와 `trained`를 제공한다. `result.validation_history` 각 항목의 주 점수는 R3이며 중첩된 `s5`는 비교용이다. `validation.epoch_comparison`에 `r3_best_epoch`, `s5_best_epoch`, 동일한 R3 기준의 두 오차와 차이, `s5_best_is_r3_optimal`이 담긴다. 비교할 수 없는 값은 null이다. 기존 S5 모델은 `runner-default-S5`와 경계 임계값을 유지한다.
민감도 0, 40, 100의 점수 문턱은 미학습 모델에서 각각 1, 0.5, 0이고, 합성 데이터 학습 모델에서는 1, 0.65, 0이다. 중간 값은 구간마다 선형 보간한다.
`default`는 초기 민감도이고 `cases`에는 분석 대상이 있는 CASE의 현재 값이 들어간다(예: `{"case1":75,"case2":40}`).
분석 중인 결과 응답은 `ready: false`와 제목·진행 수를 준다. 분석이 끝나면 아래 결과를 함께 준다.

- `conditions[]`: **(조건, CASE, 분석)마다 한 줄**이다. 한 조건에 CASE 1과 CASE 2가 섞이면 줄이 나뉘고, 장수·값·`bond`는 그 줄의 이미지(`images[]` ref)만 센다.
  `n_images`(계산에 쓰는 장수), `n_measured`(그 가운데 분석이 끝난 장수), `n_excluded`(뺀 장수), `case_by_user`(CASE를 사용자가 정한 장수),
  `n_unverified`(장비 보정 여부 미확인 장수). CASE를 정하지 못한 이미지는 `case`·`analysis`가 null인 줄에 따로 센다. 줄마다 `parts[]`(
  부위마다 `n`은 값이 있는 장수, `n_missing`은 그 부위가 나와야 하는데 값이 없는 장수. 분석 1은 `전체` 하나, 분석 2는 `위 pad`·`아래 pad`). 값은 `{value, text, unit}`
  (`text`는 표시 규칙으로 반올림한 글자, 단위는 따로). `intercept`는 평균 절편 길이(nm, 이미지마다 낸 값의 평균),
  `intercept_ci`는 그 신뢰구간 글자(이미지가 1장이면 null), `astm`은 ASTM E112 grain size 번호 G(`{value, text}`),
  `ecd`는 개수 평균 ECD(nm), `area_weighted_ecd`는 면적 가중 ECD(nm)다. 이미지·부위 안에서 잘리지 않은 결정립에 대해 ∑(넓이 × ECD) / ∑넓이로 계산하고, 조건에서는 각 이미지 값을 같은 비중으로 평균한다. 유효한 결정립이 없으면 두 값 모두 null이다. 각 지표 뒤 `_n`은 평균을 산출한 Die 수, `_ci`는 신뢰구간 글자 또는 null이다. 이미지의 `uncut_area_nm2`는 분모에 사용한 면적의 합이다. 분석 2의 GPD에는 개수 평균 ECD를 유지한다.
- `bond.void_count`: **계면 void 수** = 확정 void 가운데 접합선과의 틈이 그 void의 두께 이하인 덩어리(IVL에 드는 것)의 수.
  `bond.pore_count`: **주변 pore 수** = void 검출 띠 안의 확정 void 가운데 계면 void가 아닌 것의 수(IVL에 들지 않는다).
  이미지는 void를 찾지 않았으면 둘 다 null, 조건은 들어간 이미지의 합(정수). 의심 void는 어느 쪽에도 세지 않는다.
- `bond`의 IVL·void 칸(조건과 이미지 같음):
  - `ivl`: IVL(Interface Void Loading, `unit` percent, 값은 0~1). BIF 분모와 같은 겹침 구간의 열 가운데 계면 **확정**
    void(접합선과의 틈이 그 void의 두께 이하인 덩어리)가 가로로 걸친 열의 비율이다. 조건값은 BIF처럼 합의 비(확정 void가 놓인 길이 합 ÷ 겹침 길이 합).
    void를 찾지 못한 이미지는 null이고 조건값에서 빠진다.
  - `ivl_with_suspected`: 의심 void까지 넣은 IVL. `ivl_provisional`: void를 보지 못한 열이 있거나(검토 범위 < 1) IVL이 없는
    이미지가 섞였으면 true(화면에 '잠정'으로 보인다).
  - `void_area_nm2`(`unit` nm2, 확정 계면 void 넓이 합), `void_mean_width_nm`·`void_max_width_nm`(확정 계면 void의 접합선 방향 폭 평균·최대, nm). 주변 pore는 넣지 않는다.
    void를 찾지 않았으면 null, 확정 void가 없으면 넓이는 0이고 폭은 null.
  - 이미지의 `bond.voids[]`: void마다 `{x_center_nm, width_nm, thickness_nm, area_nm2, grade, interface}`. 같은 등급 화소를 8-이웃으로 묶은
    덩어리이고 접합선을 따라 왼쪽부터 놓인다. `x_center_nm`은 접합선을 따라 잰 위치(영상 왼쪽 끝에서), `width_nm`은 접합선 방향 길이,
    `thickness_nm`은 접합선에 수직인 두께(CASE 2면 세로 보정을 넣은 픽셀 크기로 잰다), `grade`는 `confirmed`(확정)·`suspected`(의심), `interface`는 계면 void면 true, 주변 pore면 false.
- `images[]`: 이미지마다 같은 값(`parts`, `bond`. 이미지의 `bond`에는 `provisional`과 `voids`가 더 있다)과 `state`(분석 상태), `unchecked`(확인하지 않은 표시 이름), `excluded`,
  `bond_note`(분석 2인데 접합선이 없어 결정 size만 잰 이미지면 `"접합선 없음 — 결정 size만"`, 아니면 null. 이때 `parts`는 `전체` 하나).
  `bond_source`는 접합선을 정한 방법(`auto`·`candidate`·`confirmed`·`manual`, 분석 2가 아니거나 선이 없거나 재지 않았으면 null),
  `cut_edges`는 'Cu 내부를 자른 변' 수, `scale_note`는 `"장비 보정 여부 미확인"` 또는 null.
  `line`은 접합선 하나의 `{source, label, detection, review, pending, contributes}`(검출 출처, 지금 후보에 대한 확인, 미확인인지, 지표에 들어갔는지) 또는 null.
  조건 차이: 부위마다 `is_reference`(이 줄이 기준), `comparison`(기준이 아니면 `{reference, condition, conf, n_ref, n, intercept, ecd, ecd_n_ref, ecd_n, area_weighted_ecd, area_weighted_ecd_n_ref, area_weighted_ecd_n, notes[]}`,
  차이는 `condition − reference`), `no_comparison`(비교가 없는 사유). `bond`도 같은 칸과 `comparison`의 `bif`(%p)·`gpd`(무차원)·`review`·`review_ref`를 준다.
  차이 하나는 `{value, text(부호 붙임), unit, ci: "하한~상한"|null, contains_zero}`이고 낼 수 없으면 null이다(0으로 쓰지 않는다). 값·구간·자릿수는 보고서 표와 같다.
  `bond.bif_ci`·`gpd_ci`는 조건값의 신뢰구간 글자, `bond.review`는 `{pending, total, images[{ref, file_name}]}`(확인하지 않은 접합선), `accuracy_note`는 정확도 안내.
  조건의 `bond.n_dies`는 BIF를 낸 die 수, `bond.line_counts`는 접합선을 정한 방법별 장수(`candidate` = 확인 안 한 후보).
  조건의 `parts`에는 그런 이미지(접합선 없음)가 있으면 `위 pad`·`아래 pad` 뒤에 `전체` 줄이 더 붙는다.

```json example=results
{
  "ready": true,
  "result_version": 1,
  "changes": "",
  "title": "조건 A · 조건 B grain size 비교",
  "edge_sensitivity": {
    "default": 40,
    "cases": { "…": "분석 대상이 있는 CASE만", "case1": 40 },
    "methods": { "…": "분석 대상이 있는 CASE만", "case1": "ds_checkpoint" },
    "checkpoint_files": ["add900-e17.pt", "local/0123…cdef--my-model.pt"],
    "checkpoints": { "…": "DS U-Net 가중치 파일을 고른 CASE만. 예: case1 → add900-e17.pt" },
    "weak_profiles": { "…": "분석 대상이 있는 CASE만", "case1": true },
    "contrasts": { "…": "분석 대상이 있는 CASE만", "case1": "standard" },
    "contrast_choices": [{ "value": "standard", "label": "기본 CLAHE" }],
    "choices": [{ "value": "canny", "label": "Canny" }]
  },
  "conditions": [
    {
      "name": "조건 A",
      "case": "case1",
      "case_label": "CASE 1 접합 pad",
      "case_by_user": 0,
      "analysis": "joint",
      "analysis_label": "joint void + 결정 size",
      "n_images": 2,
      "n_measured": 2,
      "n_excluded": 0,
      "n_unverified": 0,
      "images": ["i0123456789ab"],
      "parts": [
        {
          "position": "upper",
          "label": "위 pad",
          "is_reference": true,
          "comparison": null,
          "no_comparison": null,
          "n": 2,
          "n_missing": 0,
          "intercept": { "value": 412.3, "text": "412", "unit": "nm" },
          "intercept_ci": "380~444",
          "astm": { "value": 20.6, "text": "20.6" },
          "ecd": { "value": 512.1, "text": "512", "unit": "nm" },
          "ecd_ci": "500~524", "ecd_n": 2,
          "area_weighted_ecd": { "value": 650.2, "text": "650", "unit": "nm" },
          "area_weighted_ecd_ci": "613~687", "area_weighted_ecd_n": 2
        }
      ],
      "bond": {
        "bif": { "value": 0.42, "text": "42.0", "unit": "percent" },
        "gpd": { "value": 0.31, "text": "0.310", "unit": "ratio" },
        "bif_ci": "20.0~64.0",
        "gpd_ci": null,
        "accuracy_note": "정확도를 확인하지 않은 값입니다.",
        "is_reference": true,
        "comparison": null,
        "no_comparison": null,
        "review": { "pending": 1, "total": 2, "images": [{ "ref": "i0123456789ab", "file_name": "die 1.tif" }] },
        "n_dies": 2,
        "line_counts": { "auto": 1, "candidate": 1, "confirmed": 0, "manual": 0 },
        "void_count": 2,
        "pore_count": 3,
        "ivl": { "value": 0.031, "text": "3.1", "unit": "percent" },
        "ivl_with_suspected": { "value": 0.052, "text": "5.2", "unit": "percent" },
        "ivl_provisional": false,
        "void_area_nm2": { "value": 5200, "text": "5200", "unit": "nm2" },
        "void_mean_width_nm": { "value": 82.5, "text": "82.5", "unit": "nm" },
        "void_max_width_nm": { "value": 95, "text": "95.0", "unit": "nm" }
      }
    }
  ],
  "images": [
    {
      "ref": "i0123456789ab",
      "file_name": "die 0.tif",
      "path": "로트/조건 A/die 0.tif",
      "die_id": null,
      "review_count": 0,
      "condition_name": "조건 A",
      "case": "case1",
      "case_label": "CASE 1 접합 pad",
      "case_by_user": false,
      "correction": {
        "view_angle_deg": 90, "individual": false, "stage_tilt_deg": 52,
        "device_angle_deg": null, "device_factor": 1, "target": 1, "factor": 1,
        "device": "장비 보정 꺼짐(장비 정보)", "device_code": "meta_off",
        "unverified": false, "provisional": false, "px_w_nm": 8, "px_h_nm": 8
      },
      "analysis": "joint",
      "included": true,
      "excluded": null,
      "state": { "state": "done", "message": "" },
      "unchecked": ["ROI 확인"],
      "process": {
        "contrast_label": "기본 CLAHE",
        "method_label": "Canny",
        "seeds": 38,
        "unseeded_regions": 2,
        "before_merge": 52,
        "final_regions": 41
      },
      "parts": [
        {
          "position": "upper",
          "label": "위 pad",
          "intercept": { "value": 412.3, "text": "412", "unit": "nm" },
          "astm": { "value": 20.6, "text": "20.6" },
          "ecd": { "value": 512.1, "text": "512", "unit": "nm" },
          "area_weighted_ecd": { "value": 650.2, "text": "650", "unit": "nm" },
          "uncut_area_nm2": 10000000,
          "grain_count": 41
        }
      ],
      "bond": {
        "bif": { "value": 0.42, "text": "42.0", "unit": "percent" },
        "gpd": { "value": 0.31, "text": "0.310", "unit": "ratio" },
        "void_count": 1,
        "pore_count": 0,
        "provisional": true,
        "ivl": { "value": 0.031, "text": "3.1", "unit": "percent" },
        "ivl_with_suspected": { "value": 0.052, "text": "5.2", "unit": "percent" },
        "ivl_provisional": false,
        "void_area_nm2": { "value": 2600, "text": "2600", "unit": "nm2" },
        "void_mean_width_nm": { "value": 95, "text": "95.0", "unit": "nm" },
        "void_max_width_nm": { "value": 95, "text": "95.0", "unit": "nm" },
        "voids": [
          {
            "x_center_nm": { "value": 1250.4, "text": "1250", "unit": "nm" },
            "width_nm": { "value": 95, "text": "95.0", "unit": "nm" },
            "thickness_nm": { "value": 30, "text": "30.0", "unit": "nm" },
            "area_nm2": { "value": 2600, "text": "2600", "unit": "nm2" },
            "grade": "confirmed",
            "interface": true
          }
        ]
      },
      "cut_edges": 0,
      "scale_note": null,
      "line": { "source": "auto", "label": "자동", "detection": "자동 검출", "review": "확인 필요 없음", "pending": false, "contributes": true },
      "bond_source": "auto",
      "bond_note": null
    }
  ]
}
```

## 6. POST

본문은 JSON 객체다(파일 올리기는 바이트). 응답은 `{ok: true, view: <세션 보기>, ...}`(따로 적은 것 말고).

| 주소 | 본문 | 단계 | 하는 일 |
|---|---|---|---|
| `/api/upload` | 파일 바이트. 머리말 `X-File-Name`(퍼센트 인코딩 파일 이름), `X-Rel-Path`(폴더로 올리면 상대 경로, 예: `조건A/a.tif`) | collect | 이미지 하나 올리기. 응답 `{ok, id, image_count}`(보기 없음). 이미지가 하나도 없을 때 ROI 설정 파일(`roi-settings.txt`)을 다시 읽고, 틀린 줄이 있으면 `bad_request` |
| `/api/example` | `{}` | collect | 예시 이미지(합성, 조건 2개 × 3장) 넣기. 응답에 `ids` |
| `/api/images/clear` | `{}` | collect | 올린 이미지 모두 지우기 |
| `/api/settings/edge-sensitivity` | `{case: "case1"\|"case2", value: 0~100 정수}` | roi·results | 민감도와 선택 필드 `method`(검출), `contrast`(전처리)를 함께 적용한다. `contrast`는 `standard`, `local_clahe`, `weak_steps` 중 하나다. 생략한 필드는 현재 선택을 유지한다. 결과 단계에서는 그 CASE의 분석 대상 이미지를 다시 계산한다. 전처리·방법·민감도가 모두 같으면 현재 결과를 사용한다. |
| `/api/intercept-review` | `{version,ref,position,lines,counts}` | results | version은 문자열. counts는 순서대로 시험선마다 Cu 구간별 교차점 정수의 배열을 넣는다. 0도 명시한다. 동일 사진·부위 대조는 최신 값으로 교체한다. |
| `/api/image/assign` | `{ref, condition?, die?}` | collect | 사진별 조건과 Die ID 지정. 빈 조건은 폴더 설정으로 돌아간다. |
| `/api/image/remove` | `{ref}` | collect | 이미지 하나 지우기 |
| `/api/setup` | `{condition?: 조건 id(없으면 모든 조건), case?: "case1"\|"case2"\|"auto", missing_case?: "case1"\|"case2"\|"auto", analysis?: "grain"\|"joint"}` | collect | 시편·분석 고르기. CASE 2는 늘 결정 size로 분석한다. `missing_case`는 장비 정보로 CASE를 알 수 없는 이미지에만 쓴다(조건의 `case`를 고르지 않았을 때) |
| `/api/pixel-size` | `{pixel_size_nm: 수 \| null, ref?}` | collect | `ref`가 없으면 장비 정보에 픽셀 크기가 없는 이미지 모두에 같은 값(0.001~1000000 nm/px. 따로 넣은 이미지는 그대로). `ref`를 주면 그 이미지에만(장비 정보에 있으면 `bad_request`). 응답에 `changed`(바꾼 장수) |
| `/api/device-correction` | `{answer: "yes"\|"no"\|"unknown"\|null, ref?}` | collect | 장비가 높이를 보정했는지. `ref`가 없으면 `device.ask`인 이미지 모두에. 장비 정보에 읽을 수 있는 기록이 있는 이미지는 받지 않는다. 응답에 `changed` |
| `/api/fib-angle` | `{angle_deg: 수 \| null, ref?, input_key?}` | collect | 0° 초과 90° 이하. `ref`가 있으면 CASE 2 사진 한 장을 지정한다. 생략하면 개별 지정이 없는 사진과 이후 추가할 사진에 적용한다. null은 개별 지정을 해제하거나 공통값을 52°로 복원한다. 응답에 변경된 사진 수 `changed`가 있다. |
| `/api/condition/rename` | `{id, name}` | collect | 조건 이름 바꾸기(80자까지) |
| `/api/stage` | `{to: "collect"\|"roi"\|"results"}` | | 단계 옮기기. `roi`: 1→2(모자란 입력이나 고르지 않은 장비 보정 여부가 있으면 `not_ready`. 자동으로 빠진 이미지만 있어도 갈 수 있다) 또는 3→2. `results`: 2→3(분석 시작. 이미 분석한 이미지는 다시 돌리지 않는다). `collect`: 2·3→1 |
| `/api/roi` | `{ref, points: [[x, y], ...], cut_edges?: [변 번호, ...]}` | roi | ROI를 다각형으로(다시 그리기·꼭짓점 고치기). 3~10000점, 자기 교차 없음, 너무 작으면 `bad_request`. `cut_edges`는 새 다각형의 'Cu 내부를 자른 변'(없으면 하나도 없음). 번호가 틀리면 아무것도 바꾸지 않고 `bad_request` |
| `/api/roi/cuts` | `{ref, cut_edges: [변 번호, ...]}` | roi | ROI 모양은 그대로 두고 'Cu 내부를 자른 변'만 바꾼다(`roi_edited`는 바뀌지 않는다). 그 이미지는 다시 잰다 |
| `/api/roi/reset` | `{ref}` | roi | 자동 ROI로 되돌리기('Cu 내부를 자른 변'도 모두 푼다) |
| `/api/roi/tune` | `{}` | roi | ROI 설정 찾기를 뒤에서 시작한다. 정답은 들어가는 이미지 가운데 `roi_edited`인 것(앞의 20장). 하나도 없거나 이미 도는 중이면 `bad_request`. 응답은 GET `/api/roi/tune`과 같다 |
| `/api/roi/tune/cancel` | `{}` | | 찾기를 그만둔다 |
| `/api/roi/tune/apply` | `{}` | roi | 찾은 설정을 `roi-settings.txt`로 저장하고(있던 파일은 `roi-settings-이전-N.txt`로 남는다) 손대지 않은 이미지의 자동 ROI를 다시 찾는다. 손으로 맞춘 ROI는 그대로다. 파일을 쓰지 못하면 아무것도 바꾸지 않는다. 응답에 `changed`(ROI가 바뀐 이미지 수), `path`, `kept`(남긴 옛 파일 이름이나 null). 찾은 것이 없으면 `not_ready` |
| `/api/bond` | `{ref, y0, slope}` 또는 `{ref, reset: true}` | roi | 분석 2의 접합선 정하기(기울기 -1~1, 영상 안) / 자동으로 되돌리기(그 후보의 확인도 지운다). `{ref, reset: true, keep_review: true}`는 방금 옮긴 것을 되돌리며 옮기기 전의 확인을 남긴다 |
| `/api/bond/accept` | `{ref, candidate}` | roi | 지금 접합선 후보를 위치 그대로 쓰기로 확인(선 좌표는 바뀌지 않는다). `candidate`(= `shape.bond.candidate`)가 지금 후보와 다르면 `candidate_changed`. 같은 후보를 다시 보내면 그대로다. 응답에 `accepted`(이번에 바뀌었는지) |
| `/api/flag/accept` | `{ref, flag}` | roi | 표시 하나를 [맞음]으로 |
| `/api/flag/accept-all` | `{ref, seen?: [{flag, sig}]}` | roi | 그 이미지의 [맞음]을 할 수 있는 표시를 모두(편집 보기의 [완료]). `seen`을 주면 보고 있던 표시 가운데 지문이 지금과 같은 것만 처리한다. 응답에 `accepted`(처리한 수), `changed`(그사이 바뀌어 처리하지 않은 표시) |
| `/api/exclude` | `{ref}` | roi | [이 이미지 빼기] |
| `/api/restore` | `{ref}` | roi | 뺀 이미지 [다시 넣기] |
| `/api/report/title` | `{title}` | 언제나 | 보고서 제목(200자까지, 빈 글자면 조건 이름으로 자동) |
| `/api/close` | `{}` | 언제나 | 프로그램 끝내기. 응답 `{ok, message}` |

```json example=upload
{ "ok": true, "id": "i0123456789ab", "image_count": 1 }
```

### 경계 학습 샘플

결과 화면은 `/api/training/sample?ref=…&x=…&y=…&w=…&h=…`를 사용한다. 좌표는 데이터 바를 자른 분석용 영상의 원래 픽셀 기준이다. GET은 4바이트 little-endian JSON 길이, UTF-8 JSON, 회색 8비트 픽셀, little-endian u32 grain 번호를 순서대로 반환한다. 두 지도 모두 행 우선이다.

POST는 같은 좌표와 길이 접두어를 쓰며 헤더에 `revision`, `die`, `split`, `reviewed`를 담는다. 뒤에 교정한 u32 번호 지도와 픽셀당 1바이트 표시(0 일반, 1 불확실, 2 확정한 약한 경계)를 보낸다. 응답은 선택 범위의 학습 샘플 ZIP이다. Cu 영역, 최근 분석 지문과 검토 여부를 검사한다. 경계 화소가 0개인 범위는 헤더에 `no_boundary_confirmed: true`를 명시해야 한다. 저장한 `sample.json`에도 경계 없음 확인 여부를 기록한다. 학습·조정·최종 평가용 ZIP을 한 폴더에 각각 풀고 `python tools/grain_nn.py index --dataset <폴더>/dataset.json`을 실행하면 die와 원본의 중복 분할을 검사하고 학습 목록을 만든다.

### 코드 에이전트 연결

결과 화면에서 **학습 데이터 생성 → 검토 범위 선택 → 에이전트 작업 파일 저장**을 누른다. `.grainjob`에는 현재 교정 중인 범위의 원본 픽셀, grain 번호와 표시가 들어 있다. 나중에 같은 이미지를 같은 설정으로 분석하고 **작업 파일 이어 열기**를 누르면 이 상태를 복원한다.

작업 파일과 실행 파일이 있는 폴더에서 아래처럼 호출한다. `sample.grainjob`은 실제로 저장한 이름으로 바꾼다. 코드 에이전트는 명령의 성공 결과를 표준 출력 JSON에서 읽고, 실패 시 종료 코드 2와 표준 오류의 JSON을 읽는다. 출력 파일은 새 경로를 지정한다.

```powershell
.\cu-pad-grain.exe labels help
.\cu-pad-grain.exe labels inspect sample.grainjob
.\cu-pad-grain.exe labels extract sample.grainjob image original.png
.\cu-pad-grain.exe labels extract sample.grainjob overlay overlay.png
.\cu-pad-grain.exe labels propose sample.grainjob operations.json proposal.json
```

`operations.json`은 UTF-8 JSON 배열이다. 좌표는 잘라낸 범위의 왼쪽 위가 `[0,0]`이며 x는 오른쪽, y는 아래로 증가한다. 아래는 형식 예시다. 실제 좌표는 원본과 오버레이를 대조해 정한다. 이웃 grain 합치기(`merge`), 선을 따라 나누기(`split`), 불확실 표시(`uncertain`), 약하지만 확실한 경계 표시(`weak`), 표시 지우기(`erase`)를 지원한다. 필요하면 `extract`의 `labels`와 `flags`로 원래 픽셀 순서의 번호 지도와 표시를 읽는다.

```json
[
  {"op":"merge","a":[30,40],"b":[38,40]},
  {"op":"uncertain","points":[[51,27],[54,32]],"radius":3}
]
```

CLI는 명령 형식과 좌표를 검사한다. 웹 UI에서 **교정안 불러오기**를 누르면 영상, 분석 설정, 범위, 작업 픽셀의 SHA-256을 대조하고 동작을 순서대로 미리 적용한다. 분할이 성립하지 않거나 합칠 두 grain이 이웃하지 않으면 동작 번호를 표시하고 기존 라벨을 보존한다. 미리보기 체크로 전후를 비교한 뒤 **반영** 또는 **버리기**를 고른다. 반영한 묶음은 한 번에 실행 취소할 수 있다. 검토 완료 후 저장한 ZIP에는 `label_origin`이 기록된다. 에이전트 교정안을 반영한 샘플은 학습 또는 조정에 사용하고, 최종 평가에는 독립적으로 검토한 샘플을 사용한다.

## 크기별 검출과 학습 이력

0.4.38의 `GET /api/learning/status`는 기존 DS 전이학습 파일 두 개가 있으면 `legacy_ds`를 true로 보낸다. 완료 결과의 `model_sha256`은 저장한 가중치 파일 전체의 SHA-256이다. 화면에서 `GET /api/learning/model?id=ID`로 받은 파일의 이름은 `Cu-grain-ID.pt`다. 시작 가중치의 지문은 `starting_checkpoint_sha256`이다.

진단의 `optional_missing`은 설치되지 않아 검사하지 않은 선택 모델의 이름 목록이다. 0.4.33 폴더가 있는데 파일이 누락되거나 해시가 다르면 오류로 처리한다. R3는 필수 검사 항목이다. 웹 화면은 GPU 연산과 가중치를 검사하며 CLI의 `train check`는 합성 추론도 검사한다.

`GET /api/learning/status` 완료 결과의 `validation_history`는 각 epoch의 `size_recall`에 검증 D10·D90(nm), `small`, `middle`, `large`의 검수 수·검출 수·재현율, `merge_excess_rate` 및 `split_excess_rate`를 보관한다. 분모가 없는 구간의 재현율과 측정이 불완전한 epoch의 `selection_loss`는 null이다. 초과 비율은 검수 개수로 나눈 수다. 검수 100개당 초과 수로 표시하려면 100을 곱한다. `pair_refinement`가 `r3-multiscale-links/v1`이면 v2 체크포인트에 1·3·6·12화소의 경계 모델과 시작 디코더가 포함된다. R3에서만 보정을 사용한다. 기존 v1은 종전과 같이 실행한다.

최종 평가 `totals`와 `per_die`에는 `merge_excess`, `split_excess`, 두 초과 비율, `merged_rate`(과병합/예측), `over_split_rate`(과분할/검수)가 추가된다. 체크포인트별 `pair_refinement`는 실제 적용한 보정을 기록한다. 기존 보고서를 읽을 때는 새 필드가 없을 수 있다.

## 최종 평가 API

화면에서 최종 평가가 성공하면 이 PC의 평가 폴더에 사용 이력이 남는다. 동일 자료로 반복 평가해도 `previous_test_overlap`과 `reused`가 적용된다. 보고서 ZIP은 해당 실행 폴더의 `report/report.zip`에도 남는다. 다운로드 파일에는 로컬 대조용 `test-keys.json`이나 가중치가 들어가지 않는다.

`POST /api/evaluation/start`는 4바이트 little-endian 헤더 길이, UTF-8 JSON 헤더, 그 뒤에 순서대로 ZIP과 직접 선택한 가중치 파일을 붙인 본문을 받는다. 헤더 한도는 64 KiB이고 전체 요청은 1 GiB 이하다. 이 세션의 토큰을 사용한다. 서버는 입력을 임시 폴더에 복사하고 비동기로 로컬 평가를 실행한다. 분석 설정은 변경하지 않는다.

| 항목 | 의미 |
|---|---|
| `mode` | `pair`는 R3 DS 영역 쌍 병합, `s5`는 모델별 경계 문턱과 S5 |
| `source`, `sizes` | `dataset`은 통합 ZIP 하나, `samples`는 개별 샘플 ZIP 최대 500개. 크기 배열의 순서대로 바이트를 읽는다. |
| `before`, `after` | 각각 `{"kind":"catalog","key":"r3-ds384.pt"}`, `{"kind":"training","id":"완료한 학습 실행 ID"}`, `{"kind":"file","name":"candidate.pt","size":123}` 중 하나. 직접 선택한 가중치만 기준·후보 순으로 ZIP 뒤에 넣는다. |

동시 GPU 작업은 409로 거절한다. 응답의 `id`로 완료 결과를 식별한다. 분할·가중치·채점 오류는 작업 상태가 `failed`가 되고 로그 끝에 사유가 남는다.

- `GET /api/evaluation/status`는 현재 세션의 최근 작업 상태 `idle|running|failed|done`과 시작한 경우 `id`, `log`를 반환한다. 성공한 경우에만 `dir`, `result`를 포함한다. 학습 상태는 `GET /api/learning/status`에서 따로 확인한다.
- `GET /api/evaluation/preview?id=ID&index=1&view=contours`는 1부터 시작하는 영상 번호의 경계 비교 PNG를 반환한다. `view=errors`는 오류 위치 PNG다.
- `GET /api/evaluation/report?id=ID`는 오프라인 HTML, JSON, CSV, 영상이 포함된 ZIP을 반환한다. `GET /api/evaluation/model?id=ID&side=before`와 `side=after`는 해당 평가의 기준·후보 가중치 사본이다. 현재 완료한 작업 ID만 허용한다.
- `result`는 `comparison.json`과 같다. `die_macro`, `paired_ecd`와 `delta`는 Die별 동일 비중, `totals`는 결정립 합계, `distribution`과 `size_bands`는 결정립별 직경 통계다. `per_die`와 `per_sample`은 쌍별 결과다. `decision.trend`는 수치 방향, `decision.status`는 `review` 또는 `hold`, `warnings`는 판단 근거다. 누락값은 null이다. 모델을 등록하거나 적용하는 API 호출은 발생하지 않는다.


학습 시작 요청의 선택 항목 `public_cu`는 기본적으로 false다. `GET /api/learning/status`에서 `public_cu`가 true일 때 전이학습에 사용할 수 있다. true로 선택하면 실행 파일 옆의 공개 경계 자료를 검사한 뒤 훈련에만 쓴다. 재학습 가능한 파일 경로를 이 필드에 넣을 수 없다. 완료 결과의 `existing_dataset.draws_per_epoch`는 회차당 실제로 추가한 패치 수다.

최종 평가의 `boundary_goal`은 기존 2화소 경계 F1과 검수 경계가 있는 시야의 2화소 경계 F1이 모두 반올림 전 0.90을 넘는지 검사한다. `label_coverage`는 D10 아래 라벨의 전체 포함·일부 제외 및 유효 면적 구간별 재현율이다. `inference_routes`와 영상별 `inference`에 보정과 시작 디코더 사용 여부를 기록한다. `per_sample[].weak_preview`가 true인 경우에만 기존 미리보기 요청에서 `view=weak`를 사용할 수 있다. 빈 약경계 라벨은 재현율 null로 처리한다.
