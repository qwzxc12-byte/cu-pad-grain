# 화면(ui/) 안내: 화면 담당이 알아야 할 것

빌드 도구 없는 순수 HTML·CSS·ES 모듈이다. `build.rs`가 이 폴더의 파일을 실행 파일에 넣는다.
개발 중에는 `cu-pad-grain.exe --ui-dir <이 폴더>`로 열면 다시 빌드하지 않고 고친 화면을 바로 본다.

## 파일과 주인

| 파일 | 주인 | 화면 담당이 할 일 |
|---|---|---|
| `index.html`, `css/base.css`, `js/main.js`, `js/lib/*` | uikit(공통) | **고치지 않는다.** 모자란 부품·결함은 보고에 적는다 |
| `js/screens/<화면>.js`, `css/screens/<화면>.css` | 그 화면 담당 | 자기 화면 파일만 고친다 |
| `kit.html`, `css/kit.css`, `js/kit.js`, `js/kit-boot.js` | uikit | 부품 시연(개발용). 본 화면은 읽지 않는다 |

화면 이름(고정, 서버 단계 `stage`와의 짝은 `js/lib/store.js`):

| 화면 | 서버 `stage` | 보이는 것 |
|---|---|---|
| `input`(1 입력) | `collect` | 끌어 놓기·[파일]·[폴더], 조건 요약과 사진별 조건·Die ID 적용 및 삭제, 시편(CASE 1 접합 pad / CASE 2 FIB 구조물), CASE 1이면 분석(결정 size / joint void + 결정 size), 장비 정보 없는 이미지의 공통·개별 픽셀 크기와 저장 재시도, [다음] |
| `roi`(2 ROI 확인) | `roi` | 기본 모델과 가중치 변경, 사진별 축척, 모든 이미지의 작은 그림 + ROI·접합선·void 겹침. 누르면 큰 보기(꼭짓점·접합선 끌기, ROI 다시 그리기, 빼기·다시 넣기, [완료]). 주 단추는 서버의 `next.label`([분석 시작]/[결과 보기]) |
| `results`(3 결과) | `results` | 분석 진행, 완료·미산출·제외 장수, 조건 차이와 신뢰구간, 이미지별 표, 원본·경계 동시 확대, 동일 시험선 수동 대조와 JSON 저장 |
| `report`(4 보고서) | `results` | 보고서 제목, 측정 결과 버전과 제목 저장 상태를 확인한 뒤 HTML·Excel 저장 |

누름 횟수는 반복 입력을 찾는 지표로 쓴다. 사진별 조건·Die는 한 번에 적용할 수 있다. 교차점 0개 확인, 저장 충돌 해결, 자료 분할 검사처럼 누락과 오판을 막는 동작은 유지한다.
선택한 가중치·검출 방법·실제 적용값·기준 조건과 수치의 산출 범위는 결과를 해석할 때 보이게 한다. 조정할 수 없는 값은 조절기로 보이지 않는다. 미산출은 0과 구별한다.
여러 화면의 사진 구분과 결과 번호 검사는 `js/screens/shared/images.js`, 경계 설정과 가중치 표시는 `js/screens/shared/edge-sensitivity.js`에 둔다.

### 버튼과 데이터 검증

- 1 입력에서 같은 이름의 사진은 상대 경로나 사진 ID로 구분한다. 사진을 크게 열었을 때 요청한 `ref`와 행이 같아야 한다. 일괄 저장 실패 시 재정렬 후에도 미저장 초안을 보존한다.
- 2 ROI 확인에서 전체와 접합부의 기준을 독립적으로 고른다. 기준을 바꾸면 차이의 부호와 기준 표시가 표·대조·보고서에서 함께 바뀐다.
- 3 결과와 4 보고서에서는 `result_version`이 바뀌면 낡은 파일을 내려받지 않는다. 수동 대조가 제외되면 이유를 알리고 이전 기록도 JSON으로 저장할 수 있게 한다.
- 학습과 최종 평가에서는 완료한 실행 ID로만 그림과 파일을 요청한다. 저장 모델의 SHA-256과 평가 보고서의 후보 지문을 대조한다.
- CASE 2의 관찰각 입력은 `js/screens/shared/fib-angle.js`에서 관리한다. 입력 때만 목표 세로 배율을 미리 계산하고, 실제 적용 배율과 nm/px는 서버의 `correction` 값을 쓴다. 사진별 지정과 공통값 초기화를 구별한다.
- 조건 차이 지표를 바꾸면 같은 조건과 부위의 차이·구간이 함께 바뀐다. 개수 평균과 면적 가중 ECD는 별도로 집계하고, 보고서에는 두 값을 모두 남긴다.
- 실행 방법과 범위는 [0.4.39 측정 검증](../../../docs/0.4.39-측정-검증.md)과 [0.4.38 UI 검증](../../../docs/0.4.38-UI-검증.md)을 참고한다.

화면 안에서 더 쪼개고 싶으면 `js/screens/<화면>/` 아래에 모듈을 더 만들어 자기 화면 파일에서 import한다.

## 화면 모듈 계약

```js
export const title = "2 ROI 확인";                   // 창 제목
export const help = [{ title: "...", items: ["..."] }]; // 머리 [도움말] 칸에 이 화면 설명으로 나온다(선택)
export async function mount(container, ctx) { ... }  // container = 빈 <div class="screen screen-tuning">
export function unmount() { ... }                    // 타이머·이벤트·보기 부품(viewer.destroy())을 정리
export function canLeave() { return true; }          // (선택) false면 다른 화면으로 가지 않는다
```

`ctx`:

- `ctx.api`: `get(path)`, `post(path, body)`, `postBytes(path, file, { name, headers })`, `getBlob(path)`, `download(path, filename)`.
  오류는 늘 `ApiError { code, message, status }`로 던진다. `message`는 한국어라 그대로 보여 주면 된다(`ui.toast.error(err)`).
  파일 이름은 `X-File-Name` 머리말에 퍼센트 인코딩해 보낸다(폴더에서 온 파일은 `name`에 상대 경로).
- `ctx.store`: `get()` 서버의 세션 보기(원래 꼴 그대로, 읽기만), `nav()` 단계·진행 요약, `refresh()`, `set(view)`(POST 응답이 새 보기를 주면 넣는다).
  분석 중이면 1초마다 저절로 다시 읽는다.
- `ctx.subscribe(fn)`: 보기가 바뀔 때마다 `fn(view, nav)`. unmount 때 저절로 떼어진다.
- `ctx.onCleanup(fn)`: unmount 뒤에 불린다.
- `ctx.go(name, params)`: 다른 화면으로. 잠긴 단계면 이유를 알리고 `false`. 단계 표시의 [‹ 이전]으로 오면 `ctx.params.back`이 참이고,
  앞 단계 화면(`input`·`roi`)은 서버 단계를 바로 되돌린다(`POST /api/stage`). 단계 표시를 눌러 온 경우에는 [입력 고치기]·[ROI 고치기]를 보인다.
- `ctx.setBusy(text|null)`: 화면 위에 "처리 중" 줄.
- `ctx.ui`: 공통 부품 묶음(아래). 각 `js/lib/*.js`를 직접 import해도 된다.

세션 보기의 정확한 꼴과 주소는 server 담당의 `crates/pg_app/API.md`가 기준이다. 뼈대가 기대는 곳은
`js/lib/store.js`의 `normalize()`와 `js/lib/api.js`의 `PATHS` 두 곳뿐이다(`GET /api/view`, `POST /api/close`).

## 공통 부품(js/lib)

| 부품 | 함수 | 메모 |
|---|---|---|
| DOM | `h(tag, props, ...kids)`, `s()`(SVG), `clear`, `setStyle` | `text:`나 자식 문자열은 textContent로 들어간다 |
| 화면 틀 | `screenHeader({title, lead, steps, actions})`, `section({title, lead, actions}, ...)`, `notice({tone, title, body})`, `split(main, side)`, `facts([[이름, 값]])` | 화면 머리는 늘 `screenHeader`로 |
| 단추 | `button(label, onClick, {kind, size, icon, pressed})`, `iconButton(icon, label, fn)` | kind: primary(화면당 하나), danger, quiet, ghost |
| 입력 | `textField`, `numberField({min, max, unit})`, `select`, `toggle`, `checkbox`, `radioGroup` | 모두 보이는 이름표와 `hint`(한 줄 설명) |
| 슬라이더 | `slider({label, hint, min, max, step, value, describe, reference, onInput, onChange})` | 다시 분석은 `onChange`에서. `reference`는 합격 설정 값(눈금 + 되돌리기 단추) |
| 접는 칸 | `collapsible({title: "고급", hint, content})` | `<details>` |
| 도움말 풍선 | `helpTip(글, 주제)` | 전문 용어 옆에 |
| 탭 | `tabs({label, items: [{id, label, content}]})` | ←/→ |
| 대화 상자 | `dialog.confirm`, `dialog.prompt`, `dialog.chooseReason({reasons})`, `dialog.open` | 모두 Promise. Esc = 취소 |
| 알림 | `toast.success/info/warn/error(글, {action})` | 오류는 닫을 때까지 남는다 |
| 진행 | `progressBar({label, max})` → `set(v, 글)`, `indeterminate(글)` | |
| 상태 칩 | `statusChip("roi_check")` 등, `chip(글, tone)` | 종류: 서버 확인 표시 roi_check, bond_check, void_check, analysis_failed와 부품 시연용 옛 종류(cd_mismatch 등) |
| 표 | `dataTable({columns: [{key, label, numeric, format, render}], rows, rowKey, sort, onRowClick})` | 숫자 칸 오른쪽 정렬, 안정 정렬 |
| 빈 상태 | `emptyState({icon, title, body, actions})` | 왜 비었는지 + 다음 할 일 |
| 올리기 | `dropZone({onFiles({files: [{file, path}], skipped})})` | 폴더 재귀, 경로 순 정렬, 기본 .tif/.tiff/.png/.jpg/.jpeg만(`accept`로 바꿈) |
| 조건 칸 | `conditionBoard({buckets, items, onMove(ids, to), onRename, onRemove, onAdd})` → `update(buckets, items)` | 끌기 + 키보드(Enter 메뉴, Alt+←/→) |
| 단계 표시 | `stepIndicator` | main.js가 쓴다 |

## 이미지 보기(js/lib/viewer.js)

```js
const v = ui.createViewer(host, { label: "pad 영상", loadBlob: (u) => ctx.api.getBlob(u), height: "tall" });
await v.setBase("/api/images/3/display.png", { ratio: 0.5 });      // 영상 화소 = 원본 화소 x ratio
await v.addLayer("boundary", { src: "/api/images/3/boundary.png", label: "grain 경계", ratio: 0.5 });
v.setOutline({ points, auto, editable: true, onChange, onCommit });  // 꼭짓점 [{x,y}] 원본 화소
v.setBond({ y0, slope, state: "candidate", editable: true, onCommit, onAccept });  // pg_img::LineY 꼴
v.setTestLines([{ dir: "h", pos: 120, runs: [[30.5, 410]] }]);       // pg_measure::TestLine 꼴
v.setCount({ dir: "h", pos: 120, runs, marks: [], follow: true, onChange: (marks) => ... }); // 수동 세기
v.setMarkers([{ x1, y1, x2, y2, label: "CD 폭을 잰 곳" }]);
// unmount에서 반드시 v.destroy()
```

- 좌표는 모두 **원본 화소**(실수)다. 화소 (x, y)의 중심은 (x+0.5, y+0.5). 서버가 줄인 영상을 주면 `ratio`만 알려 준다.
- `setOutline/setBond/setCount`를 다시 부르면 그 종류의 되돌리기 기록이 지워진다. 저장 뒤 같은 자료를 다시 넣을 때는 `keepHistory: true`.
- `setCount`에 `runs`를 주지 않으면 영상 전체 길이를 쓰므로 영상 크기를 알아야 한다. `setBase`가 끝난 뒤에 부른다(또는 `sourceWidth/Height`를 처음에 준다).
- 경계 겹침은 한 가지 색(노랑 + 어두운 테두리)이다. grain 크기가 색으로 드러나지 않게 서버도 한 색으로 그린다.
- 수동 세기 중에는 자동 경계 겹침을 끈다(`setLayer("boundary", {visible:false})` 또는 아예 더하지 않는다).
- 조작: 휠·+/-(확대), 0(맞춤), 1(100%), 끌기(이동), 스페이스 누르는 동안(겹침 숨김), 변 두 번 누르기(꼭짓점 넣기),
  Delete(지우기), I(꼭짓점 넣기), 화살표(1픽셀, Shift 10픽셀), Ctrl+Z/Ctrl+Y, N/P(수동 세기 다음·앞 구간).

## CSS 규칙

- 공통 부품 `.ui-*`, 이미지 보기 벡터 `.v-*`, 도우미 `.u-*`(`u-row`, `u-stack`, `u-sr-only`, `u-num`), 뼈대 `.app-*`.
- 화면 CSS의 모든 규칙은 `.screen-<화면>` 아래에 쓴다. 공통 클래스의 모양을 화면 CSS에서 바꾸지 않는다.
- 색·간격·글자는 변수로: `--ink`, `--ink-soft`, `--paper`, `--line`, `--brand-2`(강조색 하나), `--tint`,
  `--warn-*`/`--err-*`/`--ok-*`/`--info-*`/`--edit-*`(bg·ink·line), `--space-1`~`--space-6`, `--fs`, `--fs-small`, `--fs-big`, `--radius`.
- 화면 CSS 파일은 그 화면을 처음 열 때 main.js가 읽는다(`css/screens/<화면>.css`).

## 꼭 지킬 것

- **CSP**(`script-src 'self'; style-src 'self'`): 인라인 `<script>`·`style="..."`·`eval` 금지. 동적 스타일은 `el.style.x = ...`(CSSOM)나 class로.
- **외부 주소 금지**: CDN·웹폰트·외부 그림을 부르지 않는다. 아이콘은 `icon(이름)`(선 그림 SVG).
- **파일에서 온 글자**(파일 이름, 장비 정보, 조건 이름)는 textContent로만. `innerHTML`을 쓰지 않는다.
- **색에만 기대지 않는다**: 상태는 아이콘 + 글자로(`statusChip`). 버튼·입력에는 보이는 이름표.
- **키보드**: 모든 동작을 Tab·Enter·화살표·Esc로 할 수 있게. 클릭만 되는 요소를 만들지 않는다.
- **문구**: 한국어, 짧고 구체적으로. 전문 용어에는 한 줄 설명("경계 민감도: 높이면 약한 경계까지 찾습니다").

## 개발 방법

- 부품 시연: `kit.html`. 서버 없이 file://로 열면 JS 모듈이 막히므로 `--ui-dir` 서버나
  `python -m http.server 8765 --bind 127.0.0.1`(이 폴더에서)로 연다.
- 가짜 자료(mock)는 없앴다. 화면은 늘 실제 서버로 본다: `cu-pad-grain.exe --no-browser --ui-dir <이 폴더>`로 띄우고
  예시 이미지([예시 이미지로 해 보기])나 합성 시험 이미지를 넣는다. 토큰 없이 index.html을 열면 "프로그램이 연 창에서 써 주세요"만 보인다.
- JS 문법 검사: `node --check js/screens/<화면>.js`.
