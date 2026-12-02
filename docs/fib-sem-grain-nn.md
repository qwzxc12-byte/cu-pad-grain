# FIB-SEM grain 경계 GPU 비교 실험

기존 대비 보정 영상을 원본 화소 크기로 내보내고, 작은 2D U-Net이 낸 경계 마스크를 Rust 분석의 S4에 넣는다. Canny 40, 조정 세트에서 고른 기존 검출기, U-Net 모두 같은 Cu ROI와 watershed, grain 정리, 절편·ECD·BIF·GPD 계산을 사용한다.

## 합성 재현

Python 환경에는 CUDA용 PyTorch와 NumPy, SciPy, Pillow, scikit-image가 있어야 한다. 이 실험의 가상환경은 기존 Python 3.12 과학 패키지에 접근하고 PyTorch를 별도로 설치했다. 아래는 프로젝트 루트에서 실행하는 PowerShell 명령이다. 이미 사용한 데이터와 실행 폴더에는 새 이름을 쓴다.

```powershell
$env:CARGO_TARGET_DIR = 'target/agent-grain-nn'
cargo build --offline --release -p pg_eval --example grain_nn
$runner = 'target/agent-grain-nn/release/examples/grain_nn.exe'
$python = 'target/grain-nn-venv/Scripts/python.exe'
$data = 'target/grain-nn-synthetic-repeat'
$run = 'target/grain-nn-cuda-repeat'
& $runner synthetic $data
& $python tools/grain_nn.py prepare --runner $runner --dataset "$data/manifest.json" --run $run
& $python tools/grain_nn.py gpu --runner $runner --dataset "$data/manifest.json" --run $run --epochs 12 --batch 8
```

`classical.json`에는 기존 검출기 6종과 민감도 4개를 비교한 조정 결과를 기록한다. `frozen.json`에 조정용 U-Net 문턱과 학습 설정을 저장한 뒤 평가 이미지를 연다. `report.json`은 die별 평균을 다시 평균한 요약이고, `per_sample.csv`에는 입력별 결과와 지표를 계산할 수 있었는지가 나온다. 체크포인트는 `unet.pt`다. 입력별 `overlay.png`의 패널은 왼쪽부터 기준, Canny 40, 조정 기존 방식, U-Net이다. 기준 지도가 없는 입력에서는 첫 패널이 생략된다.

경계 채점은 Cu ROI 테두리에서 2화소 안쪽과 판독 불확실 영역을 제외한다. 남은 화소에서 2화소 거리 허용으로 검출 직후와 최종 grain 경계를 각각 채점한다. 큰 grain 내부 가짜 경계는 유효 면적 상위 25% grain에서 기준 경계와 2화소 넘게 떨어진 경계 화소 수다. 과분할과 병합은 4화소 이상이면서 기준 또는 예측 grain 유효 면적의 10% 이상 겹친 상대 grain 수를 사용한다. 접합 쌍은 확인된 void를 반영한 같은 접합선에서 참조와 다르게 이어진 열과 누락된 열을 기록한다.

## 회사 PC에서 평가할 자료

- 샘플은 같은 해상도의 8비트 `image.pgm`, Cu ROI `roi.pgm`, `sample.json`을 사용한다. `image.pgm`에는 TIFF를 분석기로 넘길 때와 같은 8비트 변환을 적용한다. `sample.json`에 `px_w_nm`과 필요하면 CASE 보정을 반영한 `px_h_nm`을 기록한다. 접합 쌍은 `bond`에 `y0`과 `slope`를 넣는다. `voids.pgm`의 원래 화소 값은 0 미검토, 1 검토 후 없음, 2 의심, 3 확인이다.
- 이온 채널링 원본을 보며 사람이 확인한 grain ID를 `labels.u32`로 준비한다. 값은 행 우선 little-endian u32이고, 0은 Cu ROI 밖이다. 평균 밝기 차가 4 DN 이하인 곳도 영상 문맥으로 사람이 경계를 확인하면 포함한다. 위치나 존재가 불확실하면 `uncertain.pgm`에 표시한다. 확인한 저대비 경계는 `weak.pgm`에 표시하고, 명확히 분해되는 쌍정은 기존 측정 정의에 따라 포함한다.
- `manifest.json`에는 `source`를 `real`로 두고, `samples` 각 항목에 `id`, `dir`, `die`, `original`, `split`, `group`을 넣는다. `split` 값은 `train`, `tune`, `test`다. `group`은 깨끗한 영역, 저대비, 줄무늬 등 확인할 영상 유형이다. 원본 또는 die가 같은 샘플은 같은 split에 둔다. 학습에는 grain ID가 필요하다.
- 수동 절편은 앱에서 같은 시험선으로 센 뒤 `sample.json`의 `manual_intercept_nm`에 `single` 또는 `upper`와 `lower` 단위로 기록한다. 조건 비교가 필요한 샘플의 manifest 항목에는 `condition`을 넣는다. 새 die 두 조건의 자동/수동 비율 차이는 각 조건의 die를 독립 관측으로 놓고 Welch 90% 신뢰구간으로 비교한다. 첫 실사용 판정은 조건마다 다섯 die부터 시작한다.

회사의 승인된 PC에 원본과 파생 파일을 보관한다. 합성 결과는 비교 경로와 알고리즘의 개발 근거로 쓴다. 회사 시료의 채택은 수동 평가 결과로 판단한다.

## 공개 사전학습 모델 시험 (2026-12-01)

공개 가중치가 있는 DS U-Net과 MatSAM을 기존 검출기와 같은 경로로 비교했다. 각 모델이 낸 경계 마스크를 S4에 넣고 같은 watershed·절편 계산과 같은 채점(허용 2화소, 불확실 영역 제외)을 적용했다. 공개 가중치와 학습 데이터가 없는 CUNet은 시험하지 못했다.

- DS U-Net은 Zhao 외 2026(Comput. Mater. Sci. 268, 114622)이 UO₂ SEM-BSE 영상으로 학습한 가중치다. Zenodo 17986530의 `Models/DS/DS.pt`를 ZIP CRC로 확인했다. 저자 시험 영상 T1_01·T1_02에 저자 설정(원본, 배율 1, 문턱 0.10)을 쓰면 경계 F1이 0.966으로 나온다. 구현이 저자 추론과 같다는 확인이다.
- MatSAM은 SAM ViT-H(`sam_vit_h_4b8939.pth`, MD5 4b8939…)에 공개 노트북 기본값을 그대로 썼다. 원본 PromptGenerator는 무게중심 x를 높이로, y를 너비로 나눠 직사각형 영상에서 프롬프트 점이 어긋난다. 이 부분만 x는 너비로, y는 높이로 나누게 고쳤다.
- DS 설정은 조정 데이터에서만 골랐다. 후보는 입력(원본, 대비 보정), 배율 0.5~6, 문턱 0.05~0.60이다. 합성 조정 12장에서는 절편 오차 기준으로 대비 보정·6배·0.10이 뽑혔다. 공개 조정 2장(m14g2_b_ion, k5_fg)에서는 최종 경계 F1 기준으로 대비 보정·1.5배·0.10이 뽑혔다. MatSAM은 조정하지 않았다.

검출 직후 경계 F1. juang18_f4c만 DS 공개 조정에 쓰지 않은 평가용이다.

| 방법 | 합성 평가 18장 (깨끗 / 보통 / 열화) | 합성 약한 경계 재현율 | juang18_f4c | m14g2_b_ion | k5_fg |
|---|---|---|---|---|---|
| Canny 40 (현재 기본값) | 0.772 (0.947 / 0.730 / 0.638) | 0.478 | 0.952 | 0.945 | 0.898 |
| Marr–Hildreth 70 (합성 조정) | 0.848 (0.883 / 0.833 / 0.828) | 0.868 | 0.253 | 0.461 | 0.541 |
| 로컬 U-Net (합성 학습) | 0.760 (0.928 / 0.718 / 0.635) | 0.471 | 0.866 | 0.846 | 0.738 |
| DS 저자 설정 | 0.287 (0.459 / 0.315 / 0.088) | 0.137 | 0.767 | 0.725 | 0.529 |
| DS 합성 조정 | 0.413 (0.494 / 0.435 / 0.309) | 0.283 | 0.243 | 0.502 | 0.396 |
| DS 공개 조정 | | | 0.608 | 0.767 | 0.669 |
| MatSAM | 0.288 (0.582 / 0.227 / 0.054) | 0.123 | 0.815 | 0.720 | 0.690 |

juang18_f4c의 최종 경계 F1은 Canny 40 0.922, 로컬 U-Net 0.876, MatSAM 0.808, DS 저자 설정 0.770, DS 공개 조정 0.751이다. DS는 학습 영상의 grain이 수십 화소 크기라 작은 grain에서 경계를 거의 내지 않고, 얇은 쌍정 띠를 놓친다. 공개 조정 설정은 경계를 더 찾지만 큰 grain 안에 가짜 경계를 더한다. MatSAM은 깨끗한 합성 영상에서만 쓸 만하고 잡음과 줄무늬가 있는 합성 영상에서 대부분 실패한다.

공개 그림의 기준 마스크는 Claude가 밝기 기울기 조각에서 만든 초안이라 기울기 기반 검출기에 점수가 후할 수 있다. Canny 40 기본값은 juang18_f4c와 m14g2_b_ion 결과를 보고 정했으므로 이 두 장은 Canny에 대해 평가용이 아니다. 평가용 공개 그림은 한 장이다.

### 재현

```powershell
$runner = 'target/agent-grain-nn/release/examples/grain_nn.exe'
$python = 'target/grain-nn-venv/Scripts/python.exe'   # torchvision 0.26.0+cu126 추가 설치
$data = 'target/grain-nn-synthetic-balanced/manifest.json'
& $python tools/grain_zpr19.py build-public --run target/grain-ds-test/public-samples --references "$env:USERPROFILE/Downloads/FIB-SEM 참조 마스크" --figures target/grain-ds-test/public-src
& $python tools/grain_zpr19.py tune --runner $runner --dataset $data --run target/grain-ds-test/synthetic-tune-roi --checkpoint target/grain-zpr19-models/DS.pt
& $python tools/grain_zpr19.py test --runner $runner --dataset $data --run target/grain-ds-test/synthetic-test --checkpoint target/grain-zpr19-models/DS.pt --calibration target/grain-ds-test/synthetic-tune-roi/calibration.json --pilot target/grain-nn-cuda-pilot
& $python tools/grain_zpr19.py public --runner $runner --dataset target/grain-ds-test/public-samples/manifest.json --run target/grain-ds-test/public-test --checkpoint target/grain-zpr19-models/DS.pt --calibration target/grain-ds-test/synthetic-tune-roi/calibration.json --pilot target/grain-nn-cuda-pilot
& $python tools/grain_matsam.py --runner $runner --synthetic $data --public target/grain-ds-test/public-samples/manifest.json --matsam-code target/matsam-code --checkpoint target/matsam-models/sam_vit_h_4b8939.pth --run target/grain-ds-test/matsam-run2
```

`build-public`은 Materials 14:6394 Fig.2와 Nanomaterials 16:1424 Fig.5(CC BY 4.0) 원본에서 기준 마스크 오버레이와 맞춘 위치로 m14g2_b_ion과 k5_fg를 다시 잘라 낸다. 결과 폴더의 `report.json`·`per_sample.csv`에 지표가 있고, 공개 그림별 `comparison.png`에 검출 결과 겹침 그림이 있다.
