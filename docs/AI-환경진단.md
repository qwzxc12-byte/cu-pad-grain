# Cu grain 0.4.32 AI 실행 환경

> 이 문서의 명령과 화면은 0.4.32용이다. [현재 배포판과 실행 기준](../README.md)을 먼저 확인한다.

## 이 PC에서 확인하기

분석기와 학습 화면을 열면 상단의 **AI 진단 중**이 **R3 환경 정상** 또는 **AI 환경 확인 필요**로 바뀝니다. 버튼을 누르면 Python 경로와 버전, 전처리 실행 파일, 필수 패키지, GPU 계산, R3 DS 가중치와 병합 설정을 확인할 수 있습니다. 환경을 수정한 뒤 **다시 진단**을 누릅니다. 두 화면은 같은 실행 세션의 검사 결과를 공유합니다. 자동 진단은 영상을 읽거나 학습을 시작하지 않습니다. 기본 Canny 분석은 Python 없이도 쓸 수 있습니다.

실제 모델까지 점검하려면 실행 파일이 있는 폴더에서 다음 명령을 실행합니다.

```powershell
.\Cu-grain-training-0.4.32.cmd check
```

이 검사는 합성 영상을 전처리하고 R3 DS의 경계 확률을 계산합니다. 문턱 0.4로 영역 쌍을 병합한 뒤 결과의 크기와 ROI 일치 여부를 확인합니다. 기본 DS와 보정 가중치도 GPU에서 불러와 추론합니다. GPU가 없으면 R3의 CPU 검사 결과를 따로 보여 줄 수 있지만 CUDA 점검은 실패로 남습니다. 학습용 데이터와 모델 가중치는 변경하지 않습니다.

분석 화면에서 예시 이미지를 열고 ROI를 확인한 뒤 경계 검출 방법으로 **R3 DS + 영역 쌍 병합 (0.4)**, 가중치로 **r3-ds384.pt**를 고릅니다. 분석 후 보고서의 분석 조건에서 모델과 SHA-256을 확인합니다. 환경 진단은 모델의 실측 정확도를 평가하지 않습니다.

## 전용 환경 위치와 재구성

프로그램은 환경 변수 `CU_GRAIN_PYTHON`에 지정된 절대 경로를 먼저 확인합니다. 이 변수가 없으면 실행 파일 옆의 `python-env\Scripts\python.exe`를 우선 사용합니다. 개발용 환경 및 PATH는 그다음에 확인합니다. 진단이 예상과 다른 Python을 가리키면 실행한 터미널에서 해당 변수를 확인하세요.

이 PC의 개발 폴더에는 `dist\python-base`와 `dist\python-env`를 함께 둡니다. 가상환경에는 절대 경로가 있으므로 다른 위치로 옮길 때는 새로 구성합니다. 일반 배포 ZIP에는 Python 본체, 가상환경, GPU 드라이버가 포함되지 않습니다.

새 배포 폴더에서 승인된 CPython 3.12 64비트와 NVIDIA 드라이버를 준비합니다. 환경이 이미 있으면 설치 스크립트는 덮어쓰지 않습니다. 실행 예시의 경로를 해당 PC에 맞게 바꿉니다.

**오프라인 설치**는 `tools\requirements-cu128.txt`에 고정한 Windows용 휠 20종을 준비한 뒤 실행합니다.

```powershell
.\tools\setup_cu_python.ps1 -Python 'D:\Python312\python.exe' -Wheelhouse 'D:\wheels'
```

**온라인 설치**는 PyPI와 PyTorch 공식 배포처에서 공개 의존성을 내려받도록 승인된 환경에서만 실행합니다.

```powershell
.\tools\setup_cu_python.ps1 -Python 'D:\Python312\python.exe' -Online
```

설치 스크립트는 환경 생성 후 패키지 의존성을 점검하고 전체 진단을 실행합니다. 실행 파일을 여는 동작이나 자동 진단은 패키지를 설치하지 않습니다.

| 실패 항목 | 확인할 내용 |
|---|---|
| Python | 전용 환경의 실행 파일과 원래 Python 경로, CU_GRAIN_PYTHON 지정 여부 |
| 전처리 | 같은 폴더의 cu-grain-preprocess-0.4.32.exe |
| 필수 패키지 | 표시된 패키지 이름, 버전, DLL 로딩 여부. scikit-image는 skimage로 불러옵니다. |
| GPU 연산 | NVIDIA 드라이버, CUDA용 PyTorch, GPU 메모리 사용 상황 |
| R3 가중치 | cu-ds-model/checkpoints/r3-ds384.pt 원본 및 모델 지문 |
| 기본 DS | cu-ds-model/DS.pt와 best-head.pt 조합 |
