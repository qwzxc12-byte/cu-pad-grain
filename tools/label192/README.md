# label192 도구

0.4.29부터는 train, tune, test 용도를 분할 이름에 표시합니다. train+train_add, company_tune, test+test_add처럼 같은 용도끼리 묶으세요. 원본·논문·시야·Die가 다른 분할과 겹치면 실행이 중단됩니다. sweep192.py는 검증에서 선택한 문턱으로만 최종 평가하며 결과의 test 배열에는 선택된 값 하나만 남깁니다. 기존 test_at_default 필드는 더 이상 생성하지 않습니다.

192 px 타일에 Cu 결정립 경계를 중심선으로 라벨링하고, DS U-Net을 학습·평가하는 도구입니다. 0.4.26의 공개 데이터셋(Cu-grain-label192-dataset.zip)과 최고 가중치(label192-real109.pt)를 이 도구로 만들었습니다.

회사에서 LLM 에이전트로 추가 학습 데이터를 만들 때는 사람용 안내 회사-LLM-학습데이터-지침.md(배포 ZIP 최상위, 저장소의 docs 폴더)를 먼저 읽고, LLM에게는 이 폴더의 COMPANY.md를 따르게 합니다.

| 파일 | 내용 |
|---|---|
| COMPANY.md | 총괄 에이전트 작업 순서(영상 추가, 라벨링·검수 분배, 품질 점검, 학습, 검증, 보고) |
| GUIDE.md | 라벨러 에이전트 지침 |
| REVIEW.md | 검수 에이전트 지침 |
| company192.py | 회사 영상 추가(Die 단위 분할 강제), 타일 배정(claim), 상태·품질 점검 |
| label192.py | 타일 확대 보기(view), 설계 파일을 경계 마스크로 변환(render) |
| train192.py | 192 px 실제·합성 타일 학습, tune 분할로 epoch 선택 |
| eval192.py, compare192.py, sweep192.py | 평가, Die·논문 단위 부트스트랩 비교, tune으로 임계값 선택 |
| calibrate192.py, synth192.py | 라벨 통계 측정과 합성 영상 생성(선택) |
| arch192.py, chain192.py, common192.py | 다른 구조 정의, S→R 연속 학습, 공용 함수 |

모든 명령은 작업 폴더를 환경 변수 CU_LABEL192_WORKSPACE로 받습니다. 전처리 실행 파일과 DS 가중치는 저장소의 dist 폴더나 배포 ZIP 폴더에서 자동으로 찾고, 다른 곳에 있으면 CU_GRAIN_RUNNER와 CU_GRAIN_MODEL_DIR로 지정합니다.
