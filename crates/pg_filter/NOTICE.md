# 제3자 저작권·라이선스 고지 (pg_filter)

## 무엇이 OpenCV에서 왔나

`src/nlm.rs`는 OpenCV 4.13.0의 `cv::fastNlMeansDenoising`(8비트 1채널)의 동작을 따라 Rust로 다시 쓴 것이다.
C++ 코드를 그대로 옮기지는 않았다. 결과가 화소 단위로 같아지도록 아래 계산 규칙을 그대로 따랐다.

- 가장자리 채우기(`BORDER_REFLECT_101`)와 창 크기 다루는 법(짝수는 다음 홀수)
- template 거리(제곱 차의 합)를 2의 거듭제곱으로 나누어 표 번호로 쓰는 근사
- 가중치 표(정수 고정소수점, `cvRound`, 문턱보다 작은 가중치는 0)
- 가중 평균의 정수 나눗셈 반올림

따른 원본 파일(OpenCV 4.13.0, `modules/photo/src/`)

- `denoising.cpp`
- `fast_nlmeans_denoising_invoker.hpp`
- `fast_nlmeans_denoising_invoker_commons.hpp`

원본과 다른 점: 계산 순서(이동량마다 대칭인 두 화소에 함께 더하기, 조각 단위 병렬 처리)와 지수 함수 구현이 다르다.
결과는 같다(`tests/nlm_reference.rs`가 OpenCV 4.13 출력과 화소 단위로 비교한다).

이 crate의 나머지(`src/exact_exp.rs`, `src/blur.rs`, `src/destripe.rs`)는 OpenCV에서 온 것이 아니다.
`tests/fixtures/`의 기준 출력은 `tools/gen_nlm_reference.py`가 OpenCV(`opencv-python` 4.13)를 돌려 만든 숫자이며,
OpenCV의 코드나 자료를 담고 있지 않다.

## OpenCV의 라이선스

- 프로젝트: OpenCV (Open Source Computer Vision Library), <https://opencv.org>, <https://github.com/opencv/opencv>
- 라이선스: Apache License, Version 2.0 (OpenCV 4.5.0부터). 전문은 이 폴더의 `LICENSE-APACHE-2.0.txt`에 있다.

OpenCV 4.13.0의 `COPYRIGHT` 파일 내용(원문 그대로)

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

위 세 원본 파일의 머리에 있는 고지(원문 그대로. "icvers"도 원문의 표기다)

```text
  IMPORTANT: READ BEFORE DOWNLOADING, COPYING, INSTALLING OR USING.

  By downloading, copying, installing or using the software you agree to this license.
  If you do not agree to this license, do not download, install,
  copy or use the software.


                        Intel License Agreement
                For Open Source Computer Vision Library

 Copyright (C) 2000, Intel Corporation, all rights reserved.
 Third party copyrights are property of their respective icvers.

 Redistribution and use in source and binary forms, with or without modification,
 are permitted provided that the following conditions are met:

   * Redistribution's of source code must retain the above copyright notice,
     this list of conditions and the following disclaimer.

   * Redistribution's in binary form must reproduce the above copyright notice,
     this list of conditions and the following disclaimer in the documentation
     and/or other materials provided with the distribution.

   * The name of Intel Corporation may not be used to endorse or promote products
     derived from this software without specific prior written permission.

 This software is provided by the copyright holders and contributors "as is" and
 any express or implied warranties, including, but not limited to, the implied
 warranties of merchantability and fitness for a particular purpose are disclaimed.
 In no event shall the Intel Corporation or contributors be liable for any direct,
 indirect, incidental, special, exemplary, or consequential damages
 (including, but not limited to, procurement of substitute goods or services;
 loss of use, data, or profits; or business interruption) however caused
 and on any theory of liability, whether in contract, strict liability,
 or tort (including negligence or otherwise) arising in any way out of
 the use of this software, even if advised of the possibility of such damage.
```

## 배포할 때 할 일

이 crate가 들어간 실행 파일을 다른 사람에게 줄 때는 이 파일과 `LICENSE-APACHE-2.0.txt`를 함께 주거나,
프로그램의 라이선스 안내(화면이나 문서)에 같은 내용을 넣는다.

## 이 고지의 출처

- `LICENSE-APACHE-2.0.txt`: 이 PC에 설치된 `opencv-python` 4.13.0.92의 `LICENSE-3RD-PARTY.txt`에서 OpenCV에 해당하는
  Apache License 2.0 전문을 그대로 떼어 낸 것이다.
- `COPYRIGHT` 내용과 원본 파일 머리의 고지: OpenCV 저장소의 4.13.0 태그에서 읽어 옮겼다. 배포 전에 원본과 한 번 더 대조한다.
