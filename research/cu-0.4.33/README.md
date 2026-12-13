# Cu grain 0.4.33 재현 안내

최종 체크포인트는 `dist/cu-0.4.33/cu-grain-0.4.33-final.pt` 한 개다. 전체 지문은 [최종 해시](../../models/cu-0.4.33/final.sha256)에 있고 선정을 고정한 시점과 시험 파일 목록은 [freeze.json](freeze.json)에 있다. 중간 학습 단계의 가중치 파일 하나로는 최종 결과를 재현할 수 없다.

## 먼저 확인할 파일

- [시험 계획](protocol.md), [선정 이유](selection.md), [공개 원본 목록](sources.json), [훈련 경계](annotations.json), [점쌍 판독 기록](contacts.json)
- 초기 R3 DS 384, 0.4.32 검증 자료의 `expanded.zip`, `benchmark.zip`과 `models` 폴더, 프로젝트의 기존 label192 공개 ZIP, 0.4.33 실제 경계 ZIP, 버전 전처리 실행 파일이 필요하다. 평가 코드와 해당 자료를 같은 프로젝트 구조에 둔다. 훈련 ZIP만으로 과거 대조군 전체를 복원할 수 없다.
- 개인 컴퓨터에서 공개 자료와 합성 데이터만 사용했다. 원본과 가중치의 출처 및 사용 조건은 각각 확인해야 한다. 검증을 위해 회사 사진을 수집하거나 원격으로 전송하지 않는다.
- Windows 전용 환경의 Python 3.12.16, PyTorch 2.8.0+cu128, NumPy 2.4.2, SciPy 1.18.1, scikit-image 0.26.0을 사용했다. CUDA가 필요한 훈련은 한 번에 하나만 수행한다. 같은 이름의 산출물을 덮어쓰지 않도록 새 폴더에서 실행한다.

## 선택한 설정의 재학습

다음은 프로젝트 루트의 PowerShell에서 실행하는 별도 재학습 예시다. 완성된 파일을 검증할 때는 이 단계를 건너뛴다. 저장된 개발 비교 자체를 고쳐 쓰지 않는다.

```powershell
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$py = (Resolve-Path 'dist/python-env/Scripts/python.exe').Path
$run = 'target/reproduction33'
if (Test-Path $run) { throw '새 출력 위치를 지정하세요.' }
New-Item -ItemType Directory -Path $run | Out-Null
& $py -I -B -u tools/train_cu_decoder.py --staging "$run/paper" --output "$run/real-smooth" --lr 0.00005 --weak 1 --near 2 --coverage 0.5 --degrade
& $py -I -B -u tools/train_cu_contours.py --staging "$run/paper" --output "$run/contour" --epochs 80 --weak 0.65
& $py -I -B -u tools/train_cu_links.py --output "$run/linksB" --epochs 52 --batch 4 --lr 0.00048 --weak 1.4
& $py -I -B -u tools/train_cu_cost.py --work $run linksB
& $py -I -B -u tools/train_cu_route.py --staging "$run/paper" --output "$run/gate-final.json"
& $py -I -B -u tools/freeze_cu_model.py --work $run --dest "$run/retrained.pt"
```

주 난수는 20261201이다. 반복은 20261202, 20261203과 각각의 0.4.32 출발점이다. 재학습한 결과는 별도 후보로 관리한다. GPU 연산과 직렬화 차이로 같은 바이트를 보장할 수 없다. 영역 분류기 학습 행렬은 약 610 MB이며 원본 로딩과 정규화에 추가 메모리가 필요하다.

## 확정본의 검증

원본 프로젝트의 고정 지문이 모두 일치해야 시험이 진행된다. 개발 중간물과 최초 고정 기록이 이미 있는 폴더에서 `freeze`를 다시 실행하지 않는다. 각 시험은 고정된 입력을 사용한다. 점쌍 평가는 모델 확정 전에 표시한 6개 시야의 원본과 전처리 쌍 6개를 `target/runtime/study33/stage`에서 읽는다. 경계 라벨과 시험 영상이 훈련 파일로 섞이지 않도록 주의한다. 재검증은 별도 사본을 사용한다.

```powershell
& $py -I -B -u tools/evaluate_cu33.py real
& $py -I -B -u tools/evaluate_cu33.py probes
& $py -I -B -u tools/evaluate_cu33.py synthetic
& $py -I -B -u tools/report_cu33.py
& $py -I -B -u tools/render_cu33.py
```

기존 출력이 있을 때 실사진 및 합성 평가는 저장된 예측을 재사용한다. 새 추론을 측정할 때는 빈 평가 공간을 사용한다. 점쌍 평가는 기존 출력 폴더가 있으면 중단한다. 최종 비교 보고서는 `target/verification-0.4.33/RESULTS.html`이다. 수치 검산은 기존 거리변환과 별개로 반경 2 px 원판 팽창을 이용한다. 같은 라벨에 대한 두 구현의 비교이며 사람의 독립 재검수는 이루어지지 않았다.
