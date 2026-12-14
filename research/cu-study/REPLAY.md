# 로컬 검증과 재현

## 현재 장치 방침

2026년 12월 14일 22시 1분(KST)부터 사용자 요청에 따라 Cu Grain의 학습·모델 추론·성능 평가는 GPU로만 진행한다. GPU를 사용할 수 없으면 모델 실행을 중단해 알리고 CPU로 자동 전환하지 않는다. 이전 실험에서 쓰던 CPU 명령과 예외 주입 기록은 과거 절차를 설명하기 위해 보존했다. 새 실행 지시로 사용하지 않는다. 저장한 지도의 통계 집계, 해시 확인, 문서 제작은 모델을 재실행하지 않는다.

## 실수로 중복 실행하지 않으려면

이 연구의 기준은 39b8c96, 원래 프로그램과 입력 자료가 보존된 Windows 작업 폴더다. 소스만 체크아웃한 새 PC에는 과거 자료와 검수 기록, GPU 환경 또는 로컬 가중치가 빠져 있을 수 있다. 외부 자료나 라이브러리를 자동으로 가져오지 않는다. 연구에 실제 업무 자료를 섞지 않는다. 버전 번호는 연구 단계 구분용이다.

PowerShell에서 프로젝트 루트를 현재 폴더로 둔다. 아래 설정은 지금 열어 둔 셸에만 적용된다.

```powershell
$py = Resolve-Path -LiteralPath 'dist/python-env/Scripts/python.exe'
$S = 'research/cu-study'
$W = 'target/cu-study'
$env:OMP_NUM_THREADS = '2'
$env:MKL_NUM_THREADS = '2'
$env:OPENBLAS_NUM_THREADS = '1'
Get-CimInstance Win32_Process -Filter "Name='python.exe'" |
    Where-Object { $_.CommandLine -match 'cu-study|cu33|train_cu' } |
    Select-Object ProcessId,ParentProcessId,CommandLine
nvidia-smi
& $py -I -B -X utf8 "$S/v35/progress.py"
```

부모와 자식이 한 번씩 보일 수 있다. 로그의 최근 갱신, 시작 시각과 작업 인자를 함께 확인한다. 같은 실험이 작동 중이면 다시 시작하지 않는다. 각 단계의 events.jsonl은 UTC, 보고서의 작업 시각은 별도 표시가 없으면 한국 시각이다. 0.4.35는 검증이 8회 간격이므로 그 사이 진행 로그가 뜸할 수 있다. 초반 대조군 집계 실패는 learn35-screen.log와 [인수인계](HANDOFF.md)를 참고한다.

## 지금 있는 결과를 확인할 때

0.4.33의 해시를 직접 대조하려면 아래 명령을 쓴다. 생성이나 모델 동작은 없다.

```powershell
Get-Content -LiteralPath 'dist/Cu-grain-0.4.33-SHA256.txt' | ForEach-Object {
    $want, $relative = $_ -split '  ',2
    $actual = (Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path 'dist' $relative)).Hash
    if ($actual -ne $want) { throw "Mismatch $relative" }
    $relative
}
```

프로젝트 루트에서 한 스크립트씩 실행한다. 아래 함수로 호출한 스크립트가 실패하면 다음 명령을 진행하기 전에 로그를 확인한다. 실패 이유와 입력 버전을 보존한다. 아래 함수 자체는 아무 학습도 하지 않는다.

```powershell
function Invoke-CuStudyPython {
    param([string]$Entry,[Parameter(ValueFromRemainingArguments=$true)][string[]]$Options)
    & $py -I -B -u -X utf8 (Join-Path $S $Entry) @Options
    if ($LASTEXITCODE -ne 0) { throw "Failed $Entry ($LASTEXITCODE)" }
}
Invoke-CuStudyPython check_metrology.py
Invoke-CuStudyPython check_size.py
Invoke-CuStudyPython tiny.py --check
Invoke-CuStudyPython blind/seal.py
Invoke-CuStudyPython blind/package.py
Invoke-CuStudyPython audit_runs.py 34 --weights
Invoke-CuStudyPython v35/check_init.py
```

check_metrology와 check_size는 인공 배열에서 정확한 정답·누락·반쪽 IoU·크기 경계·물리 단위·ARI·VI 계산을 확인한다. 기존 추가 판독 지문이 있으면 seal과 package는 비교만 한다. audit_runs는 정밀도·재현율·논문 평균을 독립 계산한 뒤 해당 단계의 CSV를 다시 쓴다. 시야 점수의 원자료는 검증 입력 2편이다. CSV는 0~1 원척도, 부호를 유지한 차이, 초, 바이트 및 MiB 단위다. process_high_water_mib는 같은 프로세스의 앞선 조건에 영향을 받는 누적 최고치라 단일 조건의 증가분으로 볼 수 없다. 검증 및 훈련 시간 합에는 디스크 기록과 가중치 로딩이 모두 들어가지는 않는다.

## 기존 설정과 실행 명령 기록

아래는 장치 범위를 줄이기 전 실험을 포함한 이력이다. 수집·훈련·시험을 다시 할 필요 없이 저장된 결과를 확인할 수 있다. 기존 CPU 대조군과 자동 전환 검사를 다시 실행하지 않는다.

아래는 **별도 작업 사본에서 처음부터 재현할 때**의 순서다. 이미 끝낸 단계의 summary나 design을 다시 쓰면 실행 시각이 바뀌어 후속 단계의 지문이 달라질 수 있다. 이전 가중치, 라벨, 시험 지표는 사용하는 위치에서 이동하거나 덮어쓰지 않는다. 중단 재개와 새 학습을 구분한다. 실제 중단이면 진행 중이던 단계의 명령만 다시 실행한다.

- 0.4.33은 [기존 재현 안내](../cu-0.4.33/README.md)와 [검증 기록](../../docs/0.4.33-검증-결과.md)을 따른다. dist의 배포 환경과 ZIP, target/verification-0.4.32 및 0.4.33, target/runtime/study32·study33, 공개 자료와 기존 학습 이력을 보존한다. 현재 GPU와 라이브러리, 입력 지문은 단계별 design.json과 data/manifest.json에 남아 있다.
- 최초 준비는 prepare.py로 한 번만 실행한다. 이미 manifest.json이 있는 폴더는 거부한다. 기존 실험의 기준선은 history.py, domain.py, history_report.py 순이다. 학습 전 [계획](PROTOCOL.md)과 [문헌](LITERATURE.md)을 함께 읽는다.
- 크기와 기존 합성 지표는 metrology.py, bench.py, size_scores.py, tiny.py, diagnose_size.py 순으로 검증한다. 저장된 세 시드의 과거 접촉 확률이 있을 때 contact_audit.py와 report_contacts.py로 병합 단계를 검산한다. 과거 모델의 시험 기록을 후속 모델의 튜닝 입력으로 쓰지 않는다.

### 0.4.34

```powershell
Invoke-CuStudyPython v34/smoke.py
Invoke-CuStudyPython v34/architecture.py
Invoke-CuStudyPython v34/common_rate.py
Invoke-CuStudyPython v34/fields.py
Invoke-CuStudyPython v34/profile.py
Invoke-CuStudyPython v34/report.py
Invoke-CuStudyPython v34/verify.py
Invoke-CuStudyPython v34/view.py
Invoke-CuStudyPython audit_runs.py 34 --weights
Invoke-CuStudyPython v34/pixels.py
```

8회 선별 이후 32회 학습으로 이어진 조건의 초기 검증은 screen.json에 남는다. 각 모델을 다시 훈련할 때 0.4.34의 GPU 연산은 완전한 비트 재현을 보장하지 않는다. 공통 학습률 보충의 대상과 구조 순위가 달라지면 스크립트가 중단될 수 있다. 이 경우 이전 선정 기록을 고치지 말고 차이를 다른 실험으로 기록한다. 같은 가중치와 입력에서의 점수 재계산, 같은 시드로 처음부터 학습하는 실험을 구분한다.

### 0.4.35

미표시 훈련 후보와 시험용 신규 원본을 먼저 구별한다. audit.py → review.py → data-lock.py 순으로 이전 기하 점검과 검수 기록을 대조한다. 원본 좌표·선별 내역은 [자료 품질](QUALITY.md)에 있다. 아래 명령을 실행하려면 이 PC에서 확인한 공개 COCO 특징 추출기와 체크섬이 일치해야 한다. 파일이 없을 때 자동 다운로드는 하지 않는다. 별도 재사용 승인 없이 회사에 해당 가중치를 가져가지 않는다.

```powershell
Invoke-CuStudyPython v35/smoke.py
Invoke-CuStudyPython v35/controls.py
Invoke-CuStudyPython v35/run.py --phase all
Invoke-CuStudyPython v35/check_augment.py
Invoke-CuStudyPython v35/unlabeled.py
Invoke-CuStudyPython v35/unlabeled.py masked
Invoke-CuStudyPython v35/inspect_unsup.py
Invoke-CuStudyPython v35/pseudo_audit.py
Invoke-CuStudyPython v35/field_eval.py
Invoke-CuStudyPython v35/analysis.py
Invoke-CuStudyPython audit_runs.py 35 --weights
Invoke-CuStudyPython v35/interaction.py
Invoke-CuStudyPython v35/diagnostic.py
Invoke-CuStudyPython v35/view.py
```

대조군과 선별이 끝난 상태에서 학습만 재개할 때는 v35/run.py --phase all만 다시 실행한다. 같은 입력이면 완료 기록을 건너뛰고 저장된 최적화·스케줄러·교사 상태를 검증해 이어간다. 스크립트는 현재 학습이 끝나기 전에 다시 실행하지 않는다. 로그의 첫 목표는 233개 32회 실행과 8회만 끝낸 21개다. 교사 라벨은 pseudo, 가림 복원은 mask 및 coco-mask, 진짜 감독 정답은 data에 구별돼 있다.

### 추가 자료와 화면 확인

- [라벨과 학습을 분리한 사내 절차](local/README.md)는 공개·합성 연구와 별도다. 추가 판독의 재현은 [공개 선](blind/README.md), [방위차 자료](paired/README.md)를 참조한다. 0.4.37 선택 고정 전에는 신규 시야에 분할기를 적용하지 않는다.
- 비교 화면은 target/cu-study/reports에 있다. 브라우저로 로컬 HTML 파일을 열면 된다. QA는 설치된 Chrome과 Playwright만 쓴다. 아래 명령은 0.4.34의 예이다. 0.4.35-unlabeled와 0.4.35 화면도 같은 규칙이다. 기본 검사는 지정한 QA 폴더에 수치와 오류 기록만 저장한다. 스크린샷 파일은 만들지 않는다.

```powershell
$runtime = Get-Content -LiteralPath "$HOME/.cache/codex-runtimes/codex-primary-runtime/selected-framework"
$env:NODE_PATH = Join-Path $runtime 'dependencies/node/node_modules'
node "$S/offline/test.cjs" "$W/reports/0.4.34.html" "$W/v34/qa"
```

### 0.4.35 보충 비교

원래 추론과 실사용 후보 결정을 끝낸 뒤 다음을 실행한다. 다섯 묶음이 모두 25% 감독 타일을 사용한다. 90개 조합 중 30개는 재사용, 60개를 추가한다. 주 비교 폴더와 겹치지 않으며 시험 대상과 순위에 영향이 없다.

```powershell
Invoke-CuStudyPython v35/composition.py --check
Invoke-CuStudyPython v35/composition_report.py --check
Invoke-CuStudyPython v35/composition.py
Invoke-CuStudyPython v35/composition_report.py
```

### 출처별 문턱 이전 진단

주 연구 완료 뒤 저장된 검증 4시야 확률에만 적용한다. 두 논문에서 각각 고른 문턱을 교차하고 원래 조건과 비교한다. 타일 표집과 검증 이력도 함께 재계산한다. 추가 25% 묶음과 시험 사진에는 적용하지 않는다.

```powershell
Invoke-CuStudyPython v35/transfer.py
```

### 0.4.36 다중 과제 학습

진행 중인 훈련이 없는지 먼저 확인한다. 첫 준비 때의 20배치 장치 점검을 다시 하려면 별도 사본에서 실행한다. 원본 연구에서는 점검 시간과 결과 파일도 설계 지문에 들어가 있다. 훈련 재개에는 마지막 train.py만 사용한다. 재시작 시 체크포인트·최적화기·이동평균·입력 지문을 확인한다.

```powershell
Invoke-CuStudyPython v36/targets.py
Invoke-CuStudyPython v36/smoke.py
Invoke-CuStudyPython v36/check_upsample.py
Invoke-CuStudyPython v36/smoke.py --fast
Invoke-CuStudyPython v36/train.py
```

기본 smoke.py의 초기 점검에서 사용한 스크립트는 target/cu-study/v36/smoke 안에 따로 두었다. 2배 양선형 보간의 반복 가능한 기울기를 도입하기 전 버전이다. 이후 구현은 --fast일 때만 이 연산을 사용한다. 실제 학습에는 모든 조건에 동일하게 적용했다. 0.4.33의 추론은 변경하지 않았다.

### 0.4.36 측정과 실사 보조 비교

남은 시간은 v36/progress.py로 한 번 확인한다. 훈련 선별 8개를 마친 뒤 아래 첫 세 검사는 CPU에서 실행했다. 같은 입력을 재사용하려면 기존 측정 기록과 원래 스크립트를 유지한다. 정식 학습 24개와 0.4.36의 전체 검증이 끝나기 전에 뒤의 추가 학습을 시작하지 않는다.

```powershell
Invoke-CuStudyPython v36/check_dev.py
Invoke-CuStudyPython v36/pilot.py
Invoke-CuStudyPython v36/early.py --pilot-only
Invoke-CuStudyPython v36/development.py
Invoke-CuStudyPython v36/report.py
Invoke-CuStudyPython v36/early.py
Invoke-CuStudyPython v36/view.py
Invoke-CuStudyPython v36/refit.py --check
Invoke-CuStudyPython v36/refit.py
Invoke-CuStudyPython v36/photo.py
Invoke-CuStudyPython v36/photo_fields.py --check
Invoke-CuStudyPython v36/train_photo.py
Invoke-CuStudyPython v36/photo_fields.py
Invoke-CuStudyPython v36/photo_report.py
```

refit.py는 고정된 E·T 연결망마다 지정한 영역 접촉 분류기를 다시 훈련하는 보조 비교다. 720개 학습 시야의 60개 단위 중간 행렬을 저장한다. train_photo.py의 첫 실행은 전체 학습 전에 중단 후 재개까지 확인한다. 오프라인 화면은 0.4.36.html과 0.4.36-photo.html이다. 브라우저 QA는 위와 같은 방식으로 각 파일과 확인용 하위 폴더를 지정한다.

### 변경 전의 CPU 일치 검사 기록

첫 시드의 정식 8개 모델이 끝난 뒤 v36/cpu.py를 한 차례 실행했다. 이 프로세스에서는 CUDA 장치를 숨기고 CPU에만 가중치와 입력을 전달한다. 전체 세 시드의 GPU 평가 v36/development.py까지 끝난 뒤 v36/cpu.py --compare로 장치별 경계와 번호의 차이를 계산한다.

```powershell
# 이전 기록 · Invoke-CuStudyPython v36/cpu.py
# 이전 기록 · Invoke-CuStudyPython v36/cpu.py --compare
```

### 누락 진단과 재실행 순서

CPU 첫 시드 실행 뒤 v36/upper.py --cpu, 전체 개발 평가 뒤 v36/upper.py를 실행한다. 검수 영역에서 실제 번호 지도의 합집합 조건을 확인하고, 가능한 모든 부분집합의 상한을 계산한다. 상한 산출은 기존 예측에 영향을 주지 않는다.

이미 끝난 학습의 설계 지문에는 검증·보고 시각과 원본 해시가 들어 있다. 진행 중인 원본 디렉터리에서 완료한 평가 프로그램을 처음부터 반복하면 새 시각 때문에 후속 지문이 달라질 수 있다. 재개할 때는 실패하거나 중단된 단계부터 실행한다. 전체 재현은 작업 폴더 사본에서 출력 경로를 별도로 두고 원래 결과와 비교한다.

v36/refit.py가 끝나면 v36/guard.py로 기존 모델과의 보조 판정 차이도 검산할 수 있다. 여섯 적합 분류기의 가중치와 108개 시야 결과를 모두 읽으며 후보 선택 기록을 변경하지 않는다.

v36/train_photo.py가 끝나면 v36/photo_device.py로 GPU 장치를 숨긴 별도 CPU에서 7개 첫 시드·4시야의 기본과 공통 분할을 계산했다. 사진 전체 검증이 끝나면 v36/photo_device.py --compare를 한 번 실행해 후보의 병합까지 대조한다.

## 0.4.37 시험과 실용성 검토

[시험 계획](v37/plan.md)과 [고정한 입력](v37/freeze.json)에서 주 후보, 보조 후보, 평가 데이터 및 허용 오차를 정했다. 이 폴더의 고정 파일 SHA-256은 `abd9d5daa2ca3794c71d55c0717344a41a12e10a587c20c4e02831275b512940`이다. 먼저 v37/progress.py로 상태를 읽고, 진행 중인 프로세스가 있으면 그 실행을 그대로 관찰한다. 버전별로 한 번씩 생성한 신호와 중간 번호는 파일 지문이 맞을 때만 재사용한다.

### 최초 실행 순서

다음은 처음부터 만드는 별도 사본에서의 의존 순서다. 기존 폴더에는 확정 파일이 존재하므로 **registry.py를 다시 실행하거나 고정 파일을 지우지 않는다**. 재개하려면 원래 사본에서 중단된 단계의 명령만 실행한다. 진행 중에는 원래 실행을 중지하거나 같은 출력을 쓰는 두 번째 작업을 시작하지 않는다. 0.4.33 및 0.4.34~36에 필요한 공개 자료와 기존 분할, 학습 상태, 실행 파일이 있어야 한다. 소스 외에 배포 파일과 작업 결과도 필요하다. 설치나 외부 통신은 이 절차에 포함하지 않는다.

```powershell
# 새 사본에서 앞선 3단계가 끝났고 시험 고정 파일이 없을 때만 한 번 실행
if (-not (Test-Path -LiteralPath "$S/v37/freeze.json")) {
    Invoke-CuStudyPython v37/registry.py
}
Get-FileHash -Algorithm SHA256 -LiteralPath "$S/v37/freeze.json"
Invoke-CuStudyPython v37/fresh.py
Invoke-CuStudyPython v37/disturb.py
Invoke-CuStudyPython v37/regression.py
Invoke-CuStudyPython v37/contrasts.py
Invoke-CuStudyPython v37/primary.py
Invoke-CuStudyPython v37/sensitivity.py
Invoke-CuStudyPython v37/unsupervised.py
Invoke-CuStudyPython v37/trials.py
Invoke-CuStudyPython v37/spatial_audit.py
Invoke-CuStudyPython v37/real_view.py
Invoke-CuStudyPython v37/errors.py
Invoke-CuStudyPython v37/label_view.py
```

실측 때 신규 합성 자료와 영상 변형 준비는 GPU를 쓰는 회귀 추론이 돌아가는 동안 별도 CPU 프로세스에서 수행했다. 첫 시드·주 후보 3시드가 끝나면 주 평가의 검산이 가능하지만 전체 후보의 결과를 만드는 trials.py에는 모든 시드의 완료 기록이 필요하다. 계산 도중 진행률은 `Invoke-CuStudyPython v37/progress.py`와 `Get-Content "$W/v37/regression/events.jsonl" -Tail 2`로 확인한다.

```powershell
Invoke-CuStudyPython v37/contexts.py --check
Invoke-CuStudyPython v37/held.py --check
Invoke-CuStudyPython v37/smoke.py
Invoke-CuStudyPython v37/contexts.py support
Invoke-CuStudyPython v37/held.py
Invoke-CuStudyPython v37/held_report.py
Invoke-CuStudyPython v37/review_counts.py
Invoke-CuStudyPython v37/source_check.py
Invoke-CuStudyPython v37/real_view.py --extra
Invoke-CuStudyPython v37/pair_view.py --check
Invoke-CuStudyPython v37/pair_view.py
Invoke-CuStudyPython v37/camera_view.py
Invoke-CuStudyPython v37/contexts.py stress
Invoke-CuStudyPython v37/stability.py
Invoke-CuStudyPython v37/stress_view.py
```

처음 보는 논문의 영상 신호와 검수 마스크는 분리돼 있다. 추가 시험은 기존 영상에서 결과를 재사용할 때도 입력·가중치와 영역 지도를 대조한다. 화면에서는 같은 구역과 다른 구역을 나누고, 띠는 방향만 기록한다. 기존 출처의 다른 그림, 확대 구역 등도 구별한다.

```powershell
$beforeStudyDevice = $env:CUDA_VISIBLE_DEVICES
try {
    $env:CUDA_VISIBLE_DEVICES = '-1'
    Invoke-CuStudyPython v37/simulation.py --history
} finally {
    $env:CUDA_VISIBLE_DEVICES = $beforeStudyDevice
}
Invoke-CuStudyPython v37/simulation.py
Invoke-CuStudyPython v37/sim_report.py
Invoke-CuStudyPython v37/measure_audit.py
Invoke-CuStudyPython v37/sim_view.py --check
Invoke-CuStudyPython v37/sim_view.py
```

과거 결과 검산은 장치를 숨긴 CPU 프로세스에서 실시했다. 이후 명령은 같은 GPU에서 한 번에 한 프로세스씩 실행했다. 기존 합성 2세트의 입력과 이전 제품의 번호는 그대로 보존했다. 새 세트는 3761000~3761107번으로 고정했다.

measure_audit.py는 학습과 기존 채점 코드를 불러오지 않는다. 각 시야의 labels.u32, roi.pgm, uncertain.pgm과 가로·세로 간격을 읽어 원래 검수 범위를 재구성한다. 거리 변환과 별도로 1·2 px 원판으로 경계 팽창을 계산하고, ID별 교집합을 세어 IoU 0.50 이상에 대한 대응을 구한다. 각 지도 안에서 개체들이 겹치지 않으므로 0.50 이상인 이웃이 둘이면 두 이웃은 해당 개체를 넓이가 같은 반쪽으로 빈틈없이 나눈다. 이때 반쪽에는 다른 적격 이웃이 없다. 이 성질을 확인한 뒤 ID 오름차순으로 일대일 대응한다. 면적과 교정값에서 등가원지름을 구한다.

대조 항목은 유효 화소, 참조·예측 개수, 일대일 적중 수와 개체 F1, 초소형 참조와 적중 수, 개수와 중앙 등가원지름 오차, 참조·예측의 중앙 등가원지름, 경계 F1 1 px·2 px, 2 px의 정밀도·재현율이다. 공란과 0을 구별하며 정수는 정확하게, 실수는 절댓값 차이 10⁻¹⁰ 이내에서 비교했다. 기존 합성의 검산 자료와 실사에는 이런 값의 의미와 정답의 범위가 다르다.

### 실행 환경, 복구와 장치별 속도

0.4.37 전체 경로는 검증 4시야, 동일 장치에서 시야별 3회, 3가지 모델을 측정했다. 처음에는 CPU 측정도 계획했으나 장치 범위가 변경되어 해당 부분을 중단했다. GPU 36회와 고해상도 2회는 완료했다. CPU에서 중단 전에 저장한 7회는 연구 폴더에 두고 최종 비교표에 넣지 않았다. 장치 범위와 당시 지문은 target/cu-study/v37/operation/scope.json에 있다.

일반 시야의 GPU 측정은 방법마다 별도 프로세스로 진행했다. 아래는 각 요약의 입력 지문이 맞을 경우 이전 결과를 그대로 확인하는 명령이다. 독립된 새 작업 폴더에서 실행할 때는 사전에 GPU 가용성을 확인한다. GPU를 지원하지 않는 환경에서는 중단한다.

```powershell
foreach ($mode in 'cu33','v36','v35') {
    Invoke-CuStudyPython v37/practical.py cuda $mode
}
```

대형 합성 영상은 당시 practical.py의 cuda high 경로로 실행했다. 이어진 모의 메모리 부족에 따른 CPU 전환 검사에서 최대 출력 차이가 0.000100 미만이어야 한다는 조건이 실패했다. 당시 check_fallback.py로 같은 입력 타일만 재확인했다. 원래 실측과 실패 로그, large/cuda/recovery.json을 보존했다. 성공으로 표시하는 summary.json은 생성하지 않았다. 과거의 고해상도 명령은 CPU 전환 시험이 묶여 있으므로 다시 호출하지 않는다. [실패 내용](v37/OPERATION.md)과 정상 추론은 별도 집계한다.

아래의 전체 경로 보고서 명령은 저장된 GPU 결과만 읽고 독립된 장치 전환 실패 기록을 같이 싣는다.

```powershell
Invoke-CuStudyPython v37/operation_report.py
```

### 과거 호환성 검증 기록

이 단락은 변경 전 실행 이력이다. 원래 검사 결과와 로그를 보존한다. 이전 CPU 동작 검사를 재실행하지 않는다.

compat.py는 기존 tests/test_r3_epoch_cuda.py의 합성 ZIP 생성 함수와 앱이 실제 사용하는 JS·Python 읽기 코드를 호출한다. 원본 프로그램과 연구용 가중치가 서로의 형식을 대신하지 않는지 검증한다. 원래 운영본을 변경하지 않고 독립 임시 경로에서만 ZIP을 연다. 0.4.33에서 사용하던 로컬 Rust GNU 도구 모음으로 아래 통합 검사를 실행했다. 프로필은 Cargo.lock과 의존성 설치 상태를 보존한다. 구성된 로컬 도구가 없으면 다른 곳에서 임의로 받아오지 않는다.

```powershell
$env:RUSTUP_HOME = (Resolve-Path 'target/runtime/rustup').Path
$env:CARGO_HOME = (Resolve-Path 'target/runtime/cargo').Path
$env:CARGO_TARGET_DIR = (Resolve-Path 'target/v0433').Path
$env:RUSTUP_AUTO_INSTALL = '0'
$env:CARGO_NET_OFFLINE = 'true'
$env:CARGO_BUILD_JOBS = '1'
$toolchain = Join-Path $env:RUSTUP_HOME 'toolchains/stable-x86_64-pc-windows-gnu'
$env:Path = "$toolchain\bin;$toolchain\lib\rustlib\x86_64-pc-windows-gnu\bin;$env:CARGO_HOME\bin;$env:Path"
$env:RUSTFLAGS = '-C linker=rust-lld -C linker-flavor=ld.lld -C link-self-contained=yes'
$env:RUSTDOCFLAGS = $env:RUSTFLAGS
$testFolder = New-Item -ItemType Directory -Path "$W/v37/sessions" -Force
$env:LOCALAPPDATA = $testFolder.FullName
$env:TEMP = $testFolder.FullName
$env:TMP = $testFolder.FullName
cargo test --offline --locked -p pg_session --test flow -- --test-threads=1 *> "$W/flow37.log"
if ($LASTEXITCODE -ne 0) { throw "Rust session flow" }
$env:CUDA_VISIBLE_DEVICES = '-1'
& $py -I -B -u -X utf8 -m unittest discover -s tests -p 'test_split_evaluation.py' -v *> "$W/splits37.log"
if ($LASTEXITCODE -ne 0) { throw "Dataset split" }
foreach ($f in 'check_metrology','check_size','check_fieldwork','v34/check_predict','local/check') {
    $name = $f.Replace('/','-')
    & $py -I -B -u -X utf8 "$S/$f.py" *> "$W/test37-$name.log"
    if ($LASTEXITCODE -ne 0) { throw $name }
}
Invoke-CuStudyPython v37/compat_report.py
```

위 검사는 별도 셸에서 끝내고 닫으면 된다. 이후 GPU 계측을 이어갈 경우 원래 셸의 로컬 환경을 사용한다. 원본에서 로그를 덮어쓰면 검증 파일의 지문이 달라지므로 전체 재현은 항상 별도 폴더에서 한다.

### 오프라인 비교 화면

위에서 지정한 NODE_PATH를 사용한다. UI에서 원본 파일만 열고 데이터 URI를 사용한다. 검사 중 다른 주소로 연결한 요청이나 예외, 수치·막대 길이 오류가 있으면 실패한다. 화면 캡처 파일은 남기지 않는다.

```powershell
foreach ($view in '34','35','35-unlabeled','36','36-photo','37','37-extra','37-stress','37-sim') {
    node "$S/offline/test.cjs" "$W/reports/0.4.$view.html" "$W/v$view/qa"
    if ($LASTEXITCODE -ne 0) { throw $view }
}
node "$S/offline/pair_test.cjs" "$W/reports/0.4.37-pairs.html" "$W/v37-pairs/qa"
if ($LASTEXITCODE -ne 0) { throw "Local pairs" }
node "$S/offline/label_test.cjs" "$W/reports/0.4.37-labels.html" "$W/v37-labels/qa"
if ($LASTEXITCODE -ne 0) { throw "Label budget" }
node "$S/offline/camera_test.cjs" "$W/reports/0.4.37-camera.html" "$W/v37-camera/qa"
if ($LASTEXITCODE -ne 0) { throw "Detector channels" }
```

### 종합 판정과 보고서 묶음

원래 지정한 V 보강에 검증 조건을 적용한다. 논문별 순위와 추가 진단은 자료의 범위를 고려해 별도로 표시한다. 점수와 각 보고서 입력의 지문이 맞지 않으면 중단한다. 아래 과정에서 앱이나 저장된 운영 모델을 교체하지 않는다.

```powershell
Invoke-CuStudyPython v37/decision.py
Invoke-CuStudyPython v37/answers.py
node "$S/offline/guide.cjs"
if ($LASTEXITCODE -ne 0) { throw "Guide compilation" }
Invoke-CuStudyPython v37/home.py
node "$S/offline/home_test.cjs" "$W/reports/index.html" "$W/v37/qa"
if ($LASTEXITCODE -ne 0) { throw "Homepage" }
node "$S/offline/read_test.cjs"
if ($LASTEXITCODE -ne 0) { throw "Documents" }
Invoke-CuStudyPython v37/package.py
```

홈 화면과 안내 문서는 비교 화면의 파일 이름, 수치, 대상 페이지를 사용한다. Node.js, marked, Playwright와 Chrome은 제작과 확인에만 사용한다. 생성된 HTML은 서버 없이 연다. 외부 문헌과 저장소는 이용자가 직접 링크를 누르는 경우에만 연결된다. 보고서는 공개 사진 발췌본과 합성 이미지를 포함한다. 원 수치 CSV의 비율·점수는 대부분 0~1이고 표시는 100배한 값이다. 열 이름이나 각 보고서에서 다른 단위를 지정한 경우 이를 우선한다.

### 저장된 결과만 확인하기

로컬 연구 폴더에서 아래 명령 하나로 최종 입력 고정 파일, 기존 보호 데이터, 0.4.33 배포 구성 8개, 보관된 평가와 검산 자료, 최종 문서 및 ZIP의 지문을 읽기 전용으로 대조한다. 수십 GB를 읽으므로 장치 시간 측정과 동시에 실행하지 않는다. Python의 검증식을 해제하는 -O 옵션은 사용하지 않는다.

```powershell
& $py -I -B -u -X utf8 "$S/v37/verify.py"
if ($LASTEXITCODE -ne 0) { throw "Evidence mismatch" }
```

보고서 ZIP만 있을 때는 모든 항목을 한 폴더에 풀고 index.html을 연다. 파일 손상을 확인하려면 압축을 푼 위치에서 다음을 실행한다. SHA256SUMS.txt는 보고서 내용의 일치 여부를 확인한다. 독립 서명이나 현장 정확도를 보증하는 자료는 아니다.

```powershell
foreach ($line in Get-Content -LiteralPath 'SHA256SUMS.txt') {
    $want,$file = $line -split '  ',2
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $file).Hash -ne $want) {
        throw "Mismatch $file"
    }
}
```
