# Cu pad 분석 — FIB 채널링 콘트라스트 Cu pad grain size 분석기

FIB 이온 채널링 콘트라스트로 찍은 Cu pad 단면 TIFF에서 pad 영역과 grain 경계를 찾아 ASTM E112·E1382 절편법으로 grain size를 재고, 공정 조건끼리 비교해 HTML·Excel 보고서를 내는 로컬 웹 프로그램이다. 회사 PC에서 실행 파일 하나로 연다.

## 기준 문서

- `docs/SPEC.md`: 사용자가 확정한 계획서 원문이다. 요구사항·결정·완료 기준의 기준이며 고치지 않는다. 절 제목이 서식 없이 일반 줄로 남아 있으니 제목 문자열로 찾는다.
- 구현이 계획과 달라져야 하면 조용히 바꾸지 말고, 다르게 한 점과 이유를 결과 보고에 적는다.

## 어기면 안 되는 규칙

1. **외부 crate 금지.** Rust 표준 라이브러리만 쓴다. crate 내려받기와 새 의존성 추가는 사용자 승인 사항이다. `cargo`는 `.cargo/config.toml`의 `net.offline = true`로 항상 오프라인으로 돈다.
2. **데이터는 PC 밖으로 나가지 않는다.** 서버는 `127.0.0.1`에만 묶는다. 화면(HTML/JS/CSS)은 외부 주소(CDN, 웹폰트, 분석 스크립트)를 하나도 부르지 않는다. 회사 이미지는 이 PC에 없으며, 시험은 합성 이미지와 공개 자료로만 한다.
3. **잘못된 입력으로 panic하지 않는다.** 파일·요청에서 온 값으로 인덱싱·덧셈·곱셈·할당을 할 때는 범위와 넘침을 검사하고 오류를 돌려준다. 할당 크기는 입력 길이에 비례하는 상한을 둔다.
4. **결과는 결정적이다.** 같은 입력·설정·실행 파일이면 스레드 수나 올린 순서와 상관없이 같은 값이 나온다. `HashMap` 순회 순서, 현재 시각, 시드 없는 난수에 결과가 달라지면 안 된다.
5. `unsafe`는 작업 공간 lint로 막혀 있다. `pg_httpd`의 Windows API 호출처럼 꼭 필요한 곳에만 `#[allow(unsafe_code)]`와 이유 주석을 붙여 쓴다.
6. 화면 문구·오류 메시지·코드 주석·문서는 **한국어**로 쓴다. 식별자와 기술 용어(TIFF, CASE, BIF, ECD 등)는 원어 그대로 둔다. 화면 문구는 처음 쓰는 사람이 읽고 바로 따라 할 수 있게 짧고 구체적으로 쓴다.
7. git commit·push는 사용자가 요청할 때만 한다.
8. 자기 담당이 아닌 파일은 고치지 않는다. 특히 최상위 `Cargo.toml`, `.cargo/config.toml`, `CLAUDE.md`, `docs/SPEC.md`는 건드리지 않는다. 고쳐야 하면 결과 보고에 "무엇을 왜"를 적는다.
9. `dist/`에 이미 있는 파일은 덮어쓰거나 지우지 않는다. 새 빌드는 버전을 넣은 새 이름으로 둔다.

## 구조

```
Cargo.toml            최상위 패키지(fib-tiff-inspector) + 작업 공간(members 명시, 공통 lint·프로필)
.cargo/config.toml    오프라인 빌드, MSVC 정적 CRT(+crt-static: 회사 PC에 VC++ 런타임 없이 실행)
src/                  1단계 실행 파일 `fib-tiff-inspector.exe` (TIFF 장비 정보 확인)
crates/
  pg_base/            공용 기본: JSON(순서 보존 Value, 엄격한 파서), 텍스트(이스케이프·숫자 뽑기), base64, 결정적 난수
  pg_codec/           압축 해제·체크섬: inflate/zlib, TIFF LZW, PackBits, CRC-32, Adler-32, PNG·JPEG 디코드
  pg_tiff/            TIFF·BigTIFF 구조 읽기, 화소 디코드, FEI 장비 정보(INI) 읽기, 데이터 바 추정, 시험용 TIFF 쓰기
  pg_httpd/           127.0.0.1 전용 작은 HTTP 서버, 브라우저 열기, 세션 토큰
  pg_img/             영상 버퍼 Image<T>(Gray8·Gray16·GrayF32·Labels·Mask), 기하(다각형·선), 영상 연산
  pg_filter/          non-local means(OpenCV 4.13과 같은 결과), 커튼 줄무늬 줄이기, 흐림
  pg_edge/            CLAHE·Canny(OpenCV 4.13과 같은 결과), Sobel
  pg_segment/         거리 변환, watershed, 이웃 영역 병합(약한 경계·작은 영역·쌍정 띠), 경계 F1
  pg_measure/         절편법(시험선·끝 규칙), ECD, 접합면 지표 BIF·GPD
  pg_stats/           t 분위수, 신뢰구간, Welch, 잭나이프, 수동 비교 합격 판정
  pg_synth/           답을 아는 합성 Cu pad 단면 이미지 생성기(시험·예시용)
  pg_enc/             deflate, PNG·JPEG·ZIP 쓰기(화면 그림과 보고서용)
  pg_input/           TIFF -> 분석용 영상, CASE·축척·세로 보정·CD 판단
  pg_pad/             pad 윤곽·접합선 자동 찾기, 분석 영역 마스크, 사용자 수정 검사
  pg_pipeline/        분석 설정과 단계별 분석 흐름(캐시)
  pg_compare/         조건·비교 묶음 통계, 접합면 지표 집계, 경고, 결과 문장
  pg_eval/            합성 이미지 평가(개발용. 실행 파일에 들어가지 않는다)
  pg_xlsx/            .xlsx 쓰기
  pg_report/          보고서 자료형, HTML 한 파일·Excel 만들기, 그래프 SVG
  pg_session/         세션 로직(올리기·조건·조정·가림·확정·버전·수동 세기·합격 설정)과 분석 작업 큐
  pg_app/             본 프로그램 `cu-pad-grain.exe`: HTTP 층, API 문서 API.md, 화면 ui/
docs/SPEC.md          계획서 원문
tools/                개발용 Python 스크립트(기준 출력·시험 파일 생성). 실행 파일에는 들어가지 않는다
dist/                 사용자에게 전달하는 빌드 결과물 (`fib-tiff-inspector.exe`는 v0.1.0, 그 뒤로는 이름에 버전을 넣는다)
```

- `src/`의 v0.1.0 확인 exe는 이 작업을 이어받기 전에 만들어진 것이다. 버리지 않고 그 위에서 발전시킨다.
- 본 프로그램(2단계 이후)도 확인 exe와 **같은** `pg_tiff`·`pg_httpd` 코드를 쓴다. 확인 exe를 회사 PC에서 돌려 보는 것이 곧 본 프로그램 입력 단계의 실제 검증이 되게 하려는 것이다.
- crate 사이 의존은 아래에서 위로만 간다: 기본(pg_base, pg_codec, pg_img) → 부품(pg_tiff, pg_filter, pg_edge, pg_segment, pg_measure, pg_stats, pg_enc, pg_synth) → 분석 층(pg_input, pg_pad, pg_pipeline, pg_compare) → 본 프로그램. 부품끼리는 서로 기대지 않는다.
- 참고 그림(공개 논문 그림 등)은 `%USERPROFILE%\Downloads\Cu grain\samples\`에 있다. 출처·라이선스가 확인되지 않은 것이 섞여 있으니 열어 보기만 하고 이 프로젝트로 복사하거나 테스트 기준 자료로 쓰지 않는다.

## 빌드와 테스트

- 셸은 Windows PowerShell 5.1이다(`&&` 없음). 경로에 한글과 공백이 있으니 항상 따옴표로 감싼다.
- 여러 에이전트가 동시에 빌드하므로 자기 전용 출력 폴더를 쓴다: `$env:CARGO_TARGET_DIR = "target\agent-<담당 이름>"` (같은 PowerShell 호출 안에서 cargo 앞에 지정).
- 한 crate만: `cargo test -p pg_tiff`, 전체: `cargo test --workspace`, 확인 exe 배포 빌드: `cargo build --release -p fib-tiff-inspector`.
- `cargo build`와 `cargo clippy --workspace --all-targets`가 경고 없이 지나가게 한다. `cargo fmt`로 서식을 맞춘다(자기 담당 파일만).
- 테스트는 네트워크·현재 시각·임시 폴더 밖 파일에 기대지 않는다. 임시 파일은 `std::env::temp_dir()` 아래 고유 폴더에 만들고 지운다. 서버를 띄우는 테스트는 포트 0(임의 포트)을 쓴다.

## 개발용 도구

- `python`(3.12)에 numpy 2.4, OpenCV 4.13(`cv2`), Pillow 12, tifffile, scipy, scikit-image, openpyxl이 있다. 기준 출력·시험 파일을 만들 때만 쓰고, 만든 스크립트는 `tools/`에, 작은 결과 파일은 해당 crate의 `tests/fixtures/`에 둔다.
- `imagecodecs`는 없다. LZW·PackBits·Deflate로 압축한 TIFF 시험 파일은 Pillow로 만든다.

## 측정 CASE 용어 (헷갈리기 쉬움)

- **CASE 1 (정면 90° 관찰)** = 이온빔, 스테이지 기울기 52°. 가로·세로 길이를 그대로 쓴다.
- **CASE 2 (52° 비스듬히 관찰)** = 이온빔, 스테이지 기울기 0°. 세로만 1/sin 52°(약 1.27배)로 늘린다.
- FEI 장비 정보의 길이(`PixelWidth` 등)는 미터, 각도(`StageT`, `StageTa`, `TiltCorrectionAngle`, `ScanRotation`)는 라디안이다. 공개된 실제 전자빔 TIFF(Helios 600i 데이터 바의 tilt 글자와 StageT 비교 등)로 확인했다(`docs/public-image-test.md`). 이온빔 TIFF와 회사 TIFF로는 아직 확인하지 못했으니 화면과 보고서에는 "잠정"과 원문 값을 항상 함께 보인다.
- 이온빔 영상의 `[IBeam] TiltCorrectionIsOn`·`TiltCorrectionAngle`은 빈 값으로 저장되는 것이 실제 파일에서 확인됐다. 빈 값과 "줄 없음"을 구분해 다룬다.
