# 사내에서 사용할 때의 오프라인 연구 절차

이 실행기는 라벨이 있는 자료와 아직 판독하지 않은 자료를 분리하고 시험 자료를 학습에서 제외한다. 현재 개인 환경에서의 검증은 합성 자료로 했다. 회사 영상에 대한 성능·보안 승인을 뜻하지 않는다. 사내 승인 장비와 로컬 디스크에서만 실제 자료를 다룬다. 사내 자료, 보고서, 가중치, 로그 또는 화면을 외부 서비스에 올리지 않는다.

## 원래 데이터셋을 사용하는 방법

기존 프로그램에서 내보내고 **별도 폴더에 푼** 데이터셋의 manifest.json과 샘플별 디렉터리 구조를 따른다. 원래 프로젝트·검수본을 보존한다. 목록 source는 real 또는 synthetic이며 혼합하지 않는다. samples 항목의 id·dir·die·group·original·split과 샘플별 sample.json의 original_sha256, source, label_origin, reviewed, crop_xywh 및 image_size를 대조한다. 원본의 SHA-256은 임의로 만든 이름과 다르다. 샘플별 원본 화소 지문과 시야 식별자를 유지한다. 동일 시야 수정본은 기존 항목을 새 자료 버전에서 대체하고 바뀐 부분과 이전 버전의 지문을 따로 기록한다.

- **분할**은 train, tune, test다. 원본 전체, Die, 동일 시료·로트·웨이퍼와 모든 파생 영상을 한 용도에 묶는다. lot, wafer, specimen 값은 자료 전체에서 식별되도록 부여한다. 같은 Die의 condition 값은 같아야 한다. 보고할 때 condition이 없으면 group을 사용한다. 공정 조건, 촬영 장비, 검출기, 전압, 배율, 픽셀 스케일, 담당자가 확인한 원본 식별 정보를 사내 원장에 유지한다.
- **기본 입력**은 8비트 단일 채널 image.pgm, Cu 범위는 roi.pgm이다. ROI가 없으면 전체가 유효한 입력 후보가 된다. 파일 확장자를 바꾸는 대신 원래 프로그램의 저장 절차를 사용한다. 실제 길이·면적이 필요한 경우 sample.json에 px_w_nm, px_h_nm를 모두 양수로 지정한다. 한 축의 길이를 다른 축에 복사하지 않는다. 두 값이 없으면 물리 측정을 생략한다.
- **사람 판독**은 reviewed가 true이고 label_origin이 human_manual, human_corrected, human_reviewed 중 하나여야 한다. 기존 편집기의 다른 출처 문자열은 실제 승인 과정을 대조해 별도로 관리한다. 최종 시험은 모델 초안을 보지 않은 독립 수동 판독만 허용한다. 배포작과 독립인 원본·시야를 먼저 잠근다. 기계 임시 라벨과 자동 경계는 별도 폴더에서 사람이 원본과 대조하기 전까지 검수본으로 승격하지 않는다.
- **부분 검수**는 partial을 true로 두고 valid.pgm의 양수 부분만 정답을 확인한 범위로 쓴다. uncertain.pgm 양수는 손실·채점에서 제외한다. weak.pgm은 경계 위에서만 약경계로 집계한다. 경계 선만 있는 자료는 boundary.pgm을 사용한다. 표시되지 않은 영역에 무조건 배경 정답을 부여하지 않는다.
- **번호 정답**은 labels.u32다. 가로 우선 little-endian 32비트 부호 없는 정수로, Cu 안에 양의 번호를 배정하고 바깥은 0이다. 하나로 이어지는 동일 결정립은 같은 번호로 유지한다. 점 접촉, 가공선, 기공, 쌍정 띠의 포함 여부, 절단된 결정립 처리에 대해 두 판독자가 독립 작업 전 합의한다. 정답이 다른 곳은 세 번째 판독자에게 보내거나 불확실 영역으로 남긴다. 경계만 판독한 경우 ID를 임의로 채우지 않는다.
- **미표시 사진**은 train 전용이다. reviewed는 false, label_origin은 unlabeled로 두고 자동 초안·유효 범위 정답·경계·ID 파일은 해당 폴더에 넣지 않는다. 같은 자료를 일부만 검수했다면 한 레코드 안에서 partial과 valid를 사용한다. 겹치는 192 px 타일은 감독 신호가 있는 곳을 우선한다. 라벨이 없는 나머지 타일만 반지도 보조 입력으로 사용한다.

## 명령

PowerShell에서 프로젝트 루트를 현재 위치로 둔다. 아래는 사내에서 검증받은 **로컬 복사본에만** 쓰는 사용 예다. 일반 프로그램의 기본 분석 설정이 바뀌지 않는다. 경로는 사용 환경에 맞게 대체한다. TCP 접속이나 DNS 전송을 시도하는 주요 파이썬 소켓 이벤트는 실행기 내부에서도 거부한다. 사내 방화벽이나 오프라인 운영을 대체하지 않는다.

```powershell
$python = 'dist/python-env/Scripts/python.exe'
$tool = 'research/cu-study/local/workflow.py'
$data = 'D:/CuLab/dataset-v1/manifest.json'
$study = 'D:/CuLab/results-v1'
& $python -I -B -X utf8 $tool audit $data --geometry
& $python -I -B -X utf8 $tool train $data --mode supervised --out "$study/baseline" --device cuda
& $python -I -B -X utf8 $tool train $data --mode mask --out "$study/masked" --device cuda
& $python -I -B -X utf8 $tool train $data --mode teacher --initial "$study/masked" --out "$study/teacher" --device cuda
& $python -I -B -X utf8 $tool rank $data --model "$study/teacher" --out "$study/review.json"
& $python -I -B -X utf8 $tool evaluate $data --model "$study/baseline" --out "$study/tune-baseline.json"
& $python -I -B -X utf8 $tool evaluate $data --model "$study/teacher" --out "$study/tune-teacher.json"
```

- audit에서 원본·용도 충돌과 해시를 먼저 검사한다. --geometry는 명암 보정 후 SIFT로 확대·회전·반전·크롭 후보를 찾는다. 맞은 부분이 실제 조직인지 인쇄 기호인지 원본에서 사람이 확인한다. 경고가 없는 경우에도 시료 계보 검토가 필요하다.
- train의 기본값은 CPU, Hybrid, 32회, 한 묶음 2장, 0.0006, 문턱 0.18이다. --device cuda를 명시한 경우에만 GPU를 쓴다. 회사용 실행 예시는 자료 규모에 따라 한 회차의 갱신 횟수가 달라진다. 0.4.35 비교 연구의 고정 갱신 수·정밀도·강한 증강을 그대로 재현하는 명령은 v35/run.py다. 이 도구를 기존 연구 점수 재현에 쓰지 않는다.
- mask는 훈련 영상의 명암을 가렸다가 복원하고, 그 다음 train에서는 인코더만 넘긴다. teacher는 지도 손실과 이동평균 교사의 일관성을 함께 사용한다. 무라벨 자료만 있으면 먼저 mask 학습과 사람 판독을 진행한다. 감독 모델이 없으면 자동으로 경계 성능을 보증할 수 없다.
- rank의 우선순위는 네 방향 확률 표준편차와 0.5 근처의 모호성을 함께 이용한 휴리스틱이다. 원본의 미검수 또는 불확실 표시 영역만 정렬한다. 새로운 촬영 조건과 무작위 대조 시야도 따로 검수한다. 어려운 부위만 고른 자료로 시험군을 만들면 일반적인 오차를 알 수 없다. 검수 목록은 자동 라벨이 아니다.
- 수정본으로 새로운 자료 버전을 만든 후 이전 교사 모델을 --initial에 넣고 새 --out에 훈련한다. 같은 구조만 허용한다. 기존 공정과 새 공정의 별도 tune 통계와 최저 조건을 대조한다. 실행 중단 후에는 원래 명령에 --resume만 추가한다. optimizer, 회차, 난수 상태와 교사 상태를 복구한다. 자료·모델·설정의 지문이 달라지면 재개를 거부한다.
- 시험 전에 검증에서 모델·문턱을 한 번 선택한다. 아래는 선택 예시다. lock은 모델·자료·문턱을 기록한다. 파일을 다시 지정해 같은 시험을 반복하면 이후에는 회귀 자료로 기록한다. 외부 공격에 대비한 서명 시스템이나 시험 횟수 강제 기능은 아니다.

```powershell
& $python -I -B -X utf8 $tool lock $data --model "$study/teacher" --out "$study/lock.json"
& $python -I -B -X utf8 $tool evaluate $data --split test --lock "$study/lock.json" --model "$study/teacher" --out "$study/test.json"
```

## 운영과 복구

연구용 결과 폴더를 프로그램에 등록하지 않는다. 모델 교체 여부는 독립 시험 후 사내 승인 단계에서 판단한다. 이전 연구 모델 복구는 원래 폴더의 SHA-256과 실행 기록을 확인하고 --model 또는 --initial을 그 폴더로 다시 지정하면 된다. 원래 배포 앱의 DS와 완성된 0.4.33 결합 모델은 별도의 전용 형식이다. 기존 앱에서 원래 체크포인트 파일을 다시 선택하고 저장된 테스트 사진과 생성 보고서를 대조한다. 형식이 다른 파일을 이름만 바꿔 덮어쓰지 않는다.

이 구현은 연구용이며 전체 사업장 운영 화면, 접속 통제, 권한 감사, 전자서명 및 자동 배포를 제공하지 않는다. 입력을 로컬 경로로 제한해도 운영체제의 동기화 폴더·백업 정책까지 검사하지 못한다. 실제 업무 자료는 사내 승인 절차와 분리된 저장소를 사용한다.

## 실제로 확인한 범위

local/check.py는 개발용 합성 6장을 임시 폴더에 복사해 CPU에서 검증한다. 무라벨·부분 라벨, 누수와 잘못된 정답 출처 차단, 축소·반전, 복원 후 반지도 훈련, 스냅샷 재개와 무중단 결과 대조, 추가 학습과 이전 가중치 보존, 우선 판독, 검증 및 고정 시험, 손상 모델 거부를 확인했다. 최초에는 평가에서 침식된 가장자리가 자동 검수 목록에 들어갔다. 사람이 판독하지 않은 곳과 uncertain만 대상으로 고쳤고 6개 검사가 통과했다. 회사 실데이터·네트워크 패킷·인증 체계는 시험하지 않았다.
