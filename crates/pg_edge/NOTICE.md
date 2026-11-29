# pg_edge 고지 (NOTICE)

이 crate의 아래 두 파일은 OpenCV가 하는 계산을 따라 Rust로 다시 쓴 것이다. OpenCV의 소스 코드를 그대로
가져온 것은 아니지만, 같은 결과를 내도록 계산 순서와 상수를 원본에서 옮겼으므로 원본의 라이선스와
저작권 표시를 여기에 적는다.

| 이 crate의 파일 | 따라 쓴 OpenCV 4.13.0 소스 | 옮긴 내용 |
| --- | --- | --- |
| `src/clahe.rs` | `modules/imgproc/src/clahe.cpp` | CLAHE(8비트): 타일 나누기와 테두리 넓히기, 히스토그램 자르기와 다시 나눠 주기, 변환표, 겹선형 보간의 연산 순서 |
| `src/canny.rs` | `modules/imgproc/src/canny.cpp` | Canny(8비트, 3x3 Sobel): 문턱값 변환, 정수 연산으로 하는 방향 판정(상수 13573, 2^15), 비최대 억제의 부등호 규칙, 이력 문턱 |

`src/sobel.rs`(3x3 Sobel의 정의대로 쓴 것)와 `src/thresholds.rs`는 OpenCV에서 옮긴 것이 아니다.

## 원본

- 이름: OpenCV (Open Source Computer Vision Library)
- 버전: 4.13.0
- 받는 곳: <https://github.com/opencv/opencv> (꼬리표 `4.13.0`), <https://opencv.org>
- 라이선스: Apache License, Version 2.0 (OpenCV 4.5.0부터 적용)
  - 전문은 이 폴더의 `LICENSE-APACHE-2.0.txt`에 영문 원문 그대로 있다.
  - <http://www.apache.org/licenses/LICENSE-2.0>

## 원본의 저작권 표시

OpenCV 4.13.0 저장소의 `COPYRIGHT` 파일:

```text
Copyright (C) 2000-2022, Intel Corporation, all rights reserved.
Copyright (C) 2009-2011, Willow Garage Inc., all rights reserved.
Copyright (C) 2009-2016, NVIDIA Corporation, all rights reserved.
Copyright (C) 2010-2013, Advanced Micro Devices, Inc., all rights reserved.
Copyright (C) 2015-2023, OpenCV Foundation, all rights reserved.
Copyright (C) 2008-2016, Itseez Inc., all rights reserved.
Copyright (C) 2019-2023, Xperience AI, all rights reserved.
Copyright (C) 2019-2022, Shenzhen Institute of Artificial Intelligence and Robotics for Society, all rights reserved.
Copyright (C) 2022-2023, Southern University of Science And Technology, all rights reserved.
Copyright (C) 2023-2025, OpenCV AI, all rights reserved.

Third party copyrights are property of their respective owners.
```

`modules/imgproc/src/clahe.cpp` 머리의 표시:

```text
Copyright (C) 2013, NVIDIA Corporation, all rights reserved.
Copyright (C) 2014, Itseez Inc., all rights reserved.
Third party copyrights are property of their respective owners.
```

`modules/imgproc/src/canny.cpp` 머리의 표시:

```text
Copyright (C) 2000, Intel Corporation, all rights reserved.
Copyright (C) 2014, Itseez Inc., all rights reserved.
Third party copyrights are property of their respective owners.
```

위 표시는 2026-11-27에 공개 저장소의 `4.13.0` 꼬리표에서 확인해 옮겨 적었다.

## 원본과 다르게 한 점 (Apache License 2.0 제4조 (b)에 따른 변경 고지)

- C++ 코드를 Rust로 다시 썼다. 8비트 한 채널 영상만 다룬다(16비트 CLAHE, 여러 채널 Canny, 5x5·7x7·Scharr
  기울기, OpenCL·IPP·SIMD 경로는 옮기지 않았다).
- 여러 스레드로 나눠 계산하지 않는다. 부른 스레드 하나에서 계산한다.
- Canny의 Sobel 기울기는 OpenCV의 필터 엔진 대신 이 crate의 `src/sobel.rs`로 구한다(값은 같다).
  크기 행을 세 줄만 돌려 쓰는 점은 원본과 같고, 이력 문턱은 강한 경계를 쌓아 두는 대신 지도를 한 번 훑으며 따라간다(결과는 같다).
- CLAHE는 넓힌 영상을 따로 만들지 않고 좌표를 접어서 읽는다(결과는 같다).
- 잘못된 입력에 예외 대신 오류 값을 돌려준다. 음수·NaN·무한대인 문턱과 clip limit은 받지 않는다.
- 정수 변환이 넘치는 아주 큰 매개변수(L1 Canny 문턱 2^31 이상, `clip limit * 타일 화소 수 / 256`이 2^31 이상)는
  원본처럼 넘치게 두지 않고 "아주 큰 값"으로 다룬다. 이 범위에서는 결과가 원본과 다르다.
- 출력 마스크의 경계 값은 255가 아니라 1이다.

## 배포할 때

이 crate가 들어간 실행 파일이나 소스를 다른 사람에게 줄 때는 이 고지와 `LICENSE-APACHE-2.0.txt`를
함께 준다(실행 파일이면 "라이선스 정보" 화면이나 함께 주는 문서에 넣는다).
