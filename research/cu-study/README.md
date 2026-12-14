# Cu Grain 비교 연구 안내

가장 빠른 방법은 [오프라인 첫 화면](../../target/cu-study/reports/index.html)을 여는 것이다. 첫 화면에서 기존 회귀 사진, 새 논문 3편, 기존 논문의 추가 그림을 전환해 같은 출처에서 비교할 수 있다. 웹 서버, 로그인, 외부 API가 필요 없다. 별도 보고서 ZIP을 사용한다면 먼저 전체를 한 폴더에 풀고 index.html을 연다.

- [질문 20개에 대한 답변](RESULTS.md)에서 모델 구조, 라벨을 줄이는 방법, 과병합·과분할과 실제 적용 판단까지 확인할 수 있다.
- [최종 채택 판정](v37/RESULTS.md)에는 정확도, 약경계, 허위 검출, 작은 결정립 누락, 측정 오차와 장치 속도 조건을 모았다.
- [논문 출처에 따른 차이](v37/SOURCES.md)에는 기존 7편과 추가 3편에서 초기 R3와 0.4.33의 순위가 뒤바뀐 정도가 있다. [검수 범위](blind/README.md)와 [단일 판독의 한계](QUALITY.md)를 함께 확인한다.

## 어디부터 볼까

| 궁금한 점 | 화면 | 해설과 수치 |
| --- | --- | --- |
| 초기 R3에서 얼마나 올랐나 | [공개 사진 25타일](../../target/cu-study/reports/0.4.37.html) | [초기 성능](BASELINE.md) · [회귀 시험](v37/PRIMARY.md) · [민감도](v37/SENSITIVITY.md) |
| 새 출처도 같은가 | [추가 12타일](../../target/cu-study/reports/0.4.37-extra.html) | [구역별 평가](v37/SUPPLEMENT.md) · [과검출과 누락](v37/ERRORS.md) |
| 두 점이 잘못 연결됐나 | [점쌍 406개](../../target/cu-study/reports/0.4.37-pairs.html) | [과병합과 과분할](v37/CONTACTS.md) · [기존 병합기](CONTACTS.md) |
| 촬영 조건이 바뀌면 어떤가 | [150개 변형 비교](../../target/cu-study/reports/0.4.37-stress.html) | [동일 시야 변형](v37/STABILITY.md) · [검출기 실제 사례](v37/CAMERA.md) |
| 같은 위치도 검출기에 따라 다른가 | [동일 시야 6개 입력](../../target/cu-study/reports/0.4.37-camera.html) | [예측 구역과 경로](v37/CAMERA.md) · [비교 한계](paired/README.md) |
| CNN을 바꿀 필요가 있나 | [구조 8종](../../target/cu-study/reports/0.4.34.html) | [개발과 속도](v34/RESULTS.md) · [최종 구조 비교](v37/ARCHITECTURE.md) |
| 정답이 없는 사진은 어디에 쓰나 | [비지도](../../target/cu-study/reports/0.4.35-unlabeled.html) · [학습법](../../target/cu-study/reports/0.4.35.html) | [지도·반지도·자기지도](v37/LEARNING.md) · [비지도](v37/UNSUPERVISED.md) · [합성 전이](v35/TRANSFER.md) |
| 라벨 작업을 줄일 수 있나 | [학습 곡선](../../target/cu-study/reports/0.4.37-labels.html) | [10~100%](v37/BUDGET.md) · [표본 구성](v35/COMPOSITION.md) · [임시 라벨의 오류](v35/PSEUDO.md) |
| 여러 목표를 함께 학습하면 어떤가 | [현미경 사진](../../target/cu-study/reports/0.4.36-photo.html) · [합성](../../target/cu-study/reports/0.4.36.html) | [사진 보조 출력](v36/PHOTO.md) · [합성 학습 비교](v36/RESULTS.md) · [병합기 재학습](v36/REFIT.md) |
| 작은 결정립과 크기 분포를 잘 재나 | [신규 합성 108시야](../../target/cu-study/reports/0.4.37-sim.html) | [3개 세트 시험](v37/SYNTHETIC.md) · [측정 결과](v37/MEASUREMENT.md) · [초소형 한계](v37/SMALL.md) |

## 관측 단위와 해석

1. **실사 경계 점수**는 같은 논문에서 2 px 이내 적중을 합산한 F1의 논문별 평균이다. 일대일은 시야별 평균이다. 서로 다른 시험 단위를 합쳐 평균을 만들지 않았다.
2. **관계 판독**은 두 지점의 번호를 확인하는 국소 검증이다. 별도 명시가 없으면 각 점의 중심을 사용한다. 내부 띠와 확대 구역은 별도로 둔다.
3. **크기·형상·개수**의 절대 오차는 전체 번호와 스케일이 있는 합성 이미지에 한해서 산출했다. 실제 공개 사진의 전 영역에 해당하는 현미경 측정값은 미확인이다. [지표 정의](METRICS.md) · [크기 구간](SIZE-STRATA.md)
4. 연구 단계별 화면에는 개발 성적과 시험 성적이 따로 있다. 최종 선택은 평가 전 정한 [고정 절차](v37/plan.md)와 [채택 조건](PROTOCOL.md)을 따른다. 최고 시드와 새 시험에서 관측한 순위를 근거로 모델을 바꾸지 않았다.

## 장비와 운영

현재 Cu Grain의 학습·모델 추론·성능 평가는 GPU만 사용한다. 0.4.37은 RTX 4050 Laptop에서 일반 사진 36회와 고해상도 2회를 확인했다. 중단한 CPU 부분 측정은 비교에서 제외했다. 이전의 CPU 검증과 모의 전환 중 발생한 수치 차이는 기록에 남아 있다.

- [프로그램 호환성·이전 가중치 복구](v37/COMPATIBILITY.md), [실행 시간·메모리](v37/OPERATION.md), [학습 이력과 계산량](v37/RUNS.md)
- [회사에서 수집할 자료](local/field-plan.md), [오프라인 연구용 학습과 검수 절차](local/README.md)
- [기존 0.4.33 검증](../../docs/0.4.33-검증-결과.md), [문헌과 사용 조건](LITERATURE.md), [로컬 재현 명령](REPLAY.md)

이 연구는 0.4.33을 먼저 끝낸 다음 0.4.34~37을 별도 폴더에서 실행했다. 0.4.34 이후 버전명은 실험 단계다. 운영 프로그램이나 사용자 설정을 교체하지 않았다. 보고서 묶음에는 실행 파일, 학습 가중치, 훈련 원본, 원시 체크포인트를 포함하지 않는다. 오프라인 비교에 필요한 공개 사진의 검수용 잘라낸 부분과 합성 시야는 각 HTML에 들어 있다. 출처와 이용 조건은 해당 화면의 판독 기준에서 확인할 수 있다.
