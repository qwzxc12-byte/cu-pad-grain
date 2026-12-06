# r3_pair

R3 Phase 6을 통과한 후보(DS U-Net fold 0 + 영역 쌍 병합, 정지 문턱 0.4)의 병합 단계를 분석기와 회사 비교 도구에서 쓰도록 옮긴 패키지입니다. 원본은 FIB-SEM 작업공간 target/grain-r3-384/pair의 pairfield.py, pairgraph.py, pairmodel.py이며 Phase 6 lock.json에 묶인 판입니다. 학습 표적과 h 선택 코드만 빼고 특징 계산, 병합 순서, 동점 처리는 원본 그대로 두었습니다. fold 0 모델의 수치는 pair-lr-ds-fold0.json에 있으므로 실행 중에는 pickle이나 sklearn을 쓰지 않습니다.

## 파일

| 파일 | 분석기 포함 | 내용 |
|---|---|---|
| __init__.py | 예 | segment, load_model, default_model 공개 |
| regions.py | 예 | watershed 과분할, 필드 맥락(질감, 잡음, 줄무늬 방향, 확률 p95) |
| graph.py | 예 | 영역 인접 그래프, 쌍 특징 36개, 영역 병합 |
| model.py | 예 | JSON 검증, 쌍 확률 계산, 탐욕 병합, segment() |
| pair-lr-ds-fold0.json | 예 | 표준화·로지스틱 계수, 보정기, h=1e-5, sigma=0.5, 문턱 0.4, CNN 요구 조건, 출처 해시 |
| detect.py | 예 | 분석기 작업 폴더용 실행 스크립트 |
| export_model.py | 아니요 | Phase 6 model.pkl에서 JSON을 만드는 개발용 스크립트 |
| verify_official.py | 아니요 | 원본 파이프라인과 비트 단위로 비교하는 개발용 스크립트 |

분석기는 앞의 여섯 파일을 작업 폴더의 r3_pair/ 아래에 쓰고, grain_annotation.py, grain_nn.py, grain_zpr19.py, grain_finetune_s4.py, label192/arch192.py를 작업 폴더 최상위에 씁니다. r3_pair 자체가 import하는 패키지는 NumPy, SciPy, scikit-image입니다. detect.py는 여기에 Pillow, PyTorch와 위 모듈들을 더 씁니다. Python은 3.11 이상이 필요합니다.

## segment()

    from r3_pair import segment
    labels = segment(prob, image, roi)

- prob는 한 시야 전체의 R3 DS 경계 확률이며 S3 대비 영상에 grain_annotation.boundary_scores(model, contrast)를 적용한 값입니다. 원본처럼 float32로 바꾼 뒤 쓰고, 0~1 밖의 값이나 비유한 값은 거부합니다.
- image는 같은 시야의 원본 8비트 입력 영상(러너 input/image.pgm)입니다.
- roi는 같은 크기의 분석 ROI이며 0이 아닌 화소를 ROI로 봅니다. bool과 0/255 배열이 같은 결과를 냅니다.
- 결과는 uint32 (높이, 너비) 배열이고 ROI 밖은 0입니다. 번호는 병합 뒤 남은 watershed 영역 번호라서 연속하지 않습니다. Phase 6 평가에 들어간 번호와 같습니다.
- 라벨 입력은 받지 않고 문턱도 인자로 받지 않습니다. 병합은 보정한 같은-결정립 확률이 0.4 이상인 동안 계속됩니다.

세 배열은 자르거나 ROI 밖을 지우지 않고 시야 전체를 그대로 넘깁니다. 확률에 거는 가우시안(sigma 0.5)과 5×5 질감 필터가 ROI 가장자리 근처에서 ROI 밖 화소를 읽기 때문입니다. watershed 표면은 ROI 밖을 모든 ROI 값보다 높게 두고, 표지는 ROI 안의 h-minima에서 잡으며, 표지가 없는 ROI 조각은 그 자체로 한 영역이 됩니다. 서로 떨어진 ROI 조각 사이에는 쌍이 생기지 않아 병합되지 않지만, 밝기 분산, 잡음, 확률 p95, 줄무늬 방향은 ROI 전체에서 한 번 계산합니다. 그래서 한 시야의 ROI 조각들은 한 번의 호출로 넘겨야 Phase 6과 같은 결과가 나옵니다. 빈 ROI는 모두 0인 배열을 돌려줍니다. 원본은 빈 ROI에서 IndexError로 멈추었습니다.

## detect.py

    python -E -P -X utf8 -u r3_pair/detect.py --work DIR --checkpoint FILE [--pair-threshold 0.4]

DIR에는 같은 너비와 높이의 행 우선 입력 세 개가 있어야 합니다.

| 파일 | 형식 | 쓰임 |
|---|---|---|
| image.pgm | 8비트 P5 | 원본 입력 영상, 쌍 특징 계산 |
| contrast.pgm | 8비트 P5 | 같은 영상의 S3 러너 대비, CNN 입력 |
| roi.raw | uint8, 너비×높이 바이트 | 0이 아니면 ROI |

결과는 regions.u32le(uint32 little-endian, 너비×높이 값, ROI 밖 0)입니다. 체크포인트는 grain_annotation.trained_model(checkpoint, device, fingerprint=True)로 한 번 열고, CNN은 boundary_scores(model, contrast)로 한 번만 돌립니다. contrast.pgm을 다시 전처리하지 않습니다. 장치는 CUDA가 있으면 CUDA, 없으면 CPU입니다. --pair-threshold는 0.4 외의 값을 거부합니다. 오류가 나면 0이 아닌 종료 코드와 함께 stderr 마지막 줄에 이유를 남깁니다.

## 쓸 수 있는 가중치

쌍 모델은 ds-base(fold 1~5, seed 1)의 out-of-fold DS 확률로 학습했고, Phase 6에서는 final-ds/fold0-seed1/model.pt(SHA-256 8fd592b7…)와 함께 평가했습니다. detect.py는 trained_model이 정한 model.pair_compatible이 True일 때만 실행합니다. 분석기 사전 점검도 같은 값을 씁니다. True가 되는 경우는 다음 두 가지입니다.

- 파일 SHA-256이 Phase 6 DS 가중치와 같은 경우
- 회사 학습 기록(development_identity_sha256)과 r3_pair_root_sha256 = 그 값을 가진 DS 후손이고, 회사 재학습 대상 층을 뺀 나머지 층이 Phase 6 DS와 같은 경우(2세대 후손 포함)

ConvNeXt, e29, 계보가 다른 DS(예: ds-base fold 1)는 거부합니다. segment()는 확률 배열만 받으므로 출처를 확인할 수 없습니다. 직접 호출하는 쪽에서 pair_compatible을 확인해야 합니다. Phase 6 결과는 Phase 6 가중치에만 해당하고 후손 가중치의 성능은 따로 확인해야 합니다.

## 회사 비교에서 쓰기

tools/company_compare.py --mode pair는 trained_model(..., fingerprint=True)로 연 모델의 pair_compatible을 확인한 뒤 다음과 같이 호출합니다.

    segment(boundary_scores(model, contrast), read_gray(sample/"image.pgm"), read_gray(sample/"roi.pgm") != 0)

contrast는 같은 image.pgm, roi.pgm, sample.json으로 러너 prepare를 돌린 결과입니다. 분석기와 같은 추론 함수와 병합기를 사용합니다. company_compare.py는 torch.use_deterministic_algorithms(True)를 켭니다. 이 설정에서 CUDA 확률이 분석기 경로와 최대 6.0e-8 달랐고, 아래 두 개발 시야에서 결정립 번호는 같았습니다.

## 원본과 비교한 결과

    & '<FIB-SEM>/target/grain-nn-venv/Scripts/python.exe' -B -P -X utf8 tools/r3_pair/export_model.py --source-root '<FIB-SEM>'
    & '<FIB-SEM>/target/grain-nn-venv/Scripts/python.exe' -B -P -X utf8 tools/r3_pair/verify_official.py --source-root '<FIB-SEM>' --out '<새 임시 폴더>'

export_model.py는 lock.json, plans/phase6.json, runs/decisions/phase6.json과 model.pkl, model.pt, pair 소스의 SHA-256을 확인한 뒤 JSON을 썼습니다. 1~4096행 묶음 12개에서 sklearn 확률과 JSON 계산이 비트 단위로 같았습니다.

verify_official.py(2026-12-06)는 개발 논문 두 편(10.1098/rsos.240459, 10.3390/ma13051211)의 256×192, 384×216 잘라낸 시야에 다음 ROI 세 가지를 썼습니다.

- 시야 ROI
- 서로 떨어진 7개 조각(구멍 있는 블록, 1화소 높이 띠, 1·2화소 섬, 오른쪽 가장자리에 닿는 블록)
- 병합할 쌍이 없는 고립 화소(336개, 576개)

여섯 경우 모두 CPU와 CUDA에서 공식 경로(러너 prepare, eval 확률 계산, pair/adapter.py와 Phase 6 model.pkl)의 결정립 번호와 segment() 결과가 같았습니다. 영역 쌍 목록, 특징, 확률, 병합 순서(211, 83, 0, 481, 243, 0회 병합)도 같았습니다. 묶음 모듈의 boundary_scores 확률은 공식 확률과 비트 단위로 같았고, 분석기 배치로 실행한 detect.py의 regions.u32le는 저장한 공식 결과와 같았습니다. 문턱 0.5, e29 가중치, ds-base fold 1 DS 가중치는 거부되었습니다. 이 환경은 Python 3.12.10, NumPy 2.4.2, SciPy 1.17.0, scikit-image 0.26.0, PyTorch 2.11.0+cu126, OpenBLAS(pthreads), RTX 4050 Laptop GPU입니다.

## 한계

- 비트 단위 일치는 위 환경에서만 확인했습니다. 다른 SciPy, scikit-image, BLAS, GPU에서는 마지막 자리가 달라져 문턱이나 동점 근처의 병합 순서가 바뀔 수 있습니다.
- 비교한 시야에서는 초기 쌍 확률이 정확히 같은 경우가 없었습니다. 동점 처리 코드는 원본과 같지만 실제 동점으로 시험하지는 못했습니다.
- 개발 시야 2개 × ROI 조건 3개에서 배포 전처리기의 prepare를 0.4.26과 0.4.27로 각각 실행했습니다. 여섯 contrast.pgm 모두 SHA-256이 일치했습니다.
- 합성 입력으로 회사용 학습 창의 2-epoch 학습을 실행해 검증에서 선택한 1 epoch 가중치를 저장했습니다. 이 파일로 최종 평가 CLI를 실행했고, 분석기에서 파일을 가져와 R3 병합과 결정립 측정까지 완료했습니다. 회사 실측 시료는 별도의 시험이 필요합니다.
- fold 0 과분할의 h=1e-5는 사전 등록 규칙의 대체값입니다. 학습 논문에서 2화소 안 경계 보존율이 0.793으로 목표 0.95에 못 미쳤습니다.
- Phase 6 판정은 test-new 통과, test-old 미통과였고, 분할·병합 VI가 함께 줄지는 않았습니다(JSON provenance.decision).
