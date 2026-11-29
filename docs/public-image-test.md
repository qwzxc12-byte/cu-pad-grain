# 공개 그림·공개 TIFF로 해 본 시험 (2026-11-27)

## 1. 무엇을 왜 했나

회사의 실제 Cu pad 이온 영상은 이 PC에 없어서, 사용자 요청대로 인터넷에서 비슷한 사례(공개 접근 논문의 FIB 이온 채널링 그림, 장비가 직접 저장한 공개 FEI/Thermo TIFF)를 찾아 시험했다.
목적은 두 가지다. 하나는 `pg_tiff`가 실제 장비 TIFF의 장비 정보(각도·길이 단위, 데이터 바)를 바르게 읽는지 확인하는 것이고, 다른 하나는 경계 인식 흐름(`pg_filter`·`pg_edge`·`pg_segment`·`pg_measure`)이 실제 이온 영상에서 어떻게 동작하는지와 기본 설정이 적당한지 보는 것이다.
프로젝트 crate의 소스는 고치지 않았다. 시험 도구는 작업 공간 밖의 독립 crate 두 개(`harness_tiff`, `harness_img`, 외부 crate 없음, 경로 의존)로 만들었다.

이 문서에서 **사실**은 파일·실행 결과에서 직접 확인한 것이고, **해석**은 그 사실에서 끌어낸 판단이다.

## 2. 쓴 자료

### 2-1. 받은 파일이 있는 곳

- 받은 파일은 **프로젝트에 넣지 않았다**(저작권·출처 때문). 모두 아래 임시 폴더에 있다. 이 폴더는 재부팅·정리로 지워질 수 있다.
  `%USERPROFILE%\AppData\Local\Temp\claude\3316caf21b160097\62147bdb-d4ac-4aec-acae-5aed74471392\scratchpad\public-testdata`
  - 논문 그림: `kumar2026\`, `img_bonded\`, `img_film\`, `img_nanotwin\`, `img_ebeam\`
  - TIFF: `tiff\` (출처별 하위 폴더, 압축 파일은 `x*` 폴더에 풂)
  - 시험 결과: `results\` (`image_report.md`, `tiff_report.md`, `runs.jsonl`, `images\`, `sheets\`, `previews\` 등)
  - 시험 도구: `harness_tiff\`, `harness_img\`, 스크립트는 `scripts\`
- 받은 곳은 MDPI(pub.mdpi-res.com), Springer Nature, PMC, Zenodo, INL NRDS, EMPIAR, GitHub 공개 저장소의 시험 자료뿐이다. 실행 파일·스크립트는 받지 않았다.
- 이미 PC에 있던 참고 그림(`%USERPROFILE%\Downloads\Cu grain\samples\`)도 읽기만 하고 함께 썼다.

### 2-2. 경계 인식 시험에 쓴 그림

빔: 이온 = 캡션이나 본문에서 FIB 이온 영상으로 확인, 이온(추정) = 대비 모양과 방법 절로 추정. nm/px는 눈금 막대를 눈으로 잰 값(±10%).

| 이름(자른 그림) | 출처 주소 | 라이선스 | 빔 | 구조 | 어떻게 썼나 |
|---|---|---|---|---|---|
| k5_fg | Kumar 외 2026, Nanomaterials 16:1424 Fig.5 — https://pub.mdpi-res.com/nanomaterials/nanomaterials-16-01424/article_deploy/html/images/nanomaterials-16-01424-g005.png | CC BY 4.0 | 이온 | 미세 등축 Cu 막 | 기본 설정·설정 훑기·OpenCV 대조·논문 값(248/251 nm) 비교 |
| k2_* | 같은 논문 Fig.2 (…-g002.png) | CC BY 4.0 | 이온(추정) | blanket 막 6조건, 흐림 | 흐린 영상 시험 |
| k6_bottom(x2) | 같은 논문 Fig.6 (…-g006.png) | CC BY 4.0 | 이온 | 접합 쌍 아래 막 | 기본 설정 |
| k7_fgl_pair(x2·x3), k7_cg_fgl(x2) | 같은 논문 Fig.7 (…-g007.png) | CC BY 4.0 | 이온 | 접합 쌍 띠, 아주 미세 | 기본 설정, 확대 영향 |
| m16g7_bump | Materials 16:5822 Fig.7 — https://pub.mdpi-res.com/materials/materials-16-05822/article_deploy/html/images/materials-16-05822-g007.png | CC BY 4.0 | 이온 | 접합 pad 쌍·범프, 큰 grain | 약한 경계 시험 |
| m16g9_bump, m16g9_pad | 같은 논문 Fig.9 (…-g009.png) | CC BY 4.0 | 이온 | 쌍정 많은 범프, 약한 커튼, 언더필 공극 | 기본 설정·설정 훑기, 손 마스크 |
| sr22_c, sr22_d | Sci. Rep. 12 (2022) doi:10.1038/s41598-022-16957-y Fig.7 — https://media.springernature.com/full/springer-static/image/art%3A10.1038%2Fs41598-022-16957-y/MediaObjects/41598_2022_16957_Fig7_HTML.jpg | CC BY 4.0 | 이온 | 접합선 균열·공극, JPEG | 균열·공극 시험 |
| m14g2_b_ion, m14g2_d_ion, m14g2_b_pad | Materials 14:6394 Fig.2 — https://pub.mdpi-res.com/materials/materials-14-06394/article_deploy/html/images/materials-14-06394-g002.png | CC BY 4.0 | 이온 | Cu-Cu 범프 쌍, 바깥 절연막 | 기본 설정·OpenCV 대조, 손 마스크 |
| m14g2_c_ebeam | 같은 그림 (c) | CC BY 4.0 | 전자 | 같은 범프 | 전자빔 비교 |
| m15g7_a | Materials 15:937 Fig.7 — https://pub.mdpi-res.com/materials/materials-15-00937/article_deploy/html/images/materials-15-00937-g007.png | CC BY 4.0 | 이온 | nt-Cu 접합 막 | nt-Cu 시험·OpenCV 대조 |
| n13g3_a | Nanomaterials 13:709 Fig.3 — https://pub.mdpi-res.com/nanomaterials/nanomaterials-13-00709/article_deploy/html/images/nanomaterials-13-00709-g003.png | CC BY 4.0 | 이온 | nt-Cu 막, 아주 흐림 | 흐림·저대비 시험·OpenCV 대조 |
| m19g4_c(x2) | Materials 19:36 Fig.4 — https://pub.mdpi-res.com/materials/materials-19-00036/article_deploy/html/images/materials-19-00036-g004.png | CC BY 4.0 | 이온 | 미세 등축 Cu 박 | 설정 훑기 |
| rsos1(x2) | R. Soc. Open Sci. 11:240459 Fig.1 — https://pmc.ncbi.nlm.nih.gov/articles/instance/11387068/bin/rsos.240459.f001.jpg | CC BY 4.0 | 이온(캡션 FIB) | 미세 등축 막, JPEG | 기본 설정·설정 훑기 |
| sr15_d(x2) | Sci. Rep. 5:9734 Fig.1 — https://pmc.ncbi.nlm.nih.gov/articles/instance/4649891/bin/srep09734-f1.jpg | CC BY 4.0 | 이온 | 위아래 grain 크기가 크게 다른 접합 쌍 | 기본 설정 |
| eb18_a, eb18_b | Materials 18:3725 Fig.3 — https://pub.mdpi-res.com/materials/materials-18-03725/article_deploy/html/images/materials-18-03725-g003.png | CC BY 4.0 | 전자 | 접합 막 | 전자빔 비교(실패 확인용) |
| s_equi | `samples\fib_equiaxed_curtaining.png` (사용자가 회사 이미지와 가장 비슷하다고 한 그림) | 출처 기록 없음 | 이온 | 미세 등축, 강한 세로 커튼, 구멍 | 커튼·destripe 시험 |
| s_hsu(x2·x3), s_hsu_pad | `samples\web_hyb_hsu2023_fig3_ntcu_pads_bonded_joint.jpg` (Hsu 외, Nanomaterials 13:2448 Fig.3(c), https://pmc.ncbi.nlm.nih.gov/articles/PMC10490242/) | CC BY 4.0 | 이온 | 접합 pad 쌍 | 기본 설정·민감도. `3.png`는 이 그림과 같은 영상이라 뺐다 |
| s_rev23_b(x3) | `samples\web_hyb_review2025_fig23_bond_interface.jpg` (Nanomaterials 15:729 리뷰 Fig.23) | 공개 라이선스 아님(IOP 허락 재수록) | 이온 | 접합 계면, 저해상도 | PC 안 시험만 |
| s_juang4_aL, s_juang4_aR(x2) | `samples\web_hyb_juang2018_fig4_cu_cu_fib.png` (Juang 외, Sci. Rep. 8 (2018) doi:10.1038/s41598-018-32280-x) | CC BY 4.0 | 이온 | 큰 grain / nt-Cu 기둥 | nt-Cu 시험 |
| s_1, s_2 | `samples\1.png`, `2.png` (FEI 데이터 바가 붙은 Vion PFIB 화면) | 공개 라이선스 확인 안 됨 | 이온(Xe PFIB) | 촘촘하고 넓은 PFIB 커튼 | PC 안 시험만 |

`web_hyb_kumar2026_fig6_cu_bond_grains.webp`는 같은 그림의 무손실 PNG(Fig.6)로 바꿔 썼다. 그 밖에 찾았지만 이번 시험에 직접 쓰지 않은 후보(Materials 14:5522, 17:3245, 17:3467, Nanomaterials 14:771, 기울여 본 단면 그림 등)는 `public-testdata` 아래 같은 폴더에 있다.

### 2-3. TIFF 읽기 시험에 쓴 파일

| ID | 장비·빔 | 출처 주소 | 라이선스 | 어떻게 썼나 |
|---|---|---|---|---|
| T01 | Helios G4 PFIB, Ar 이온, StageT 32° | https://raw.githubusercontent.com/DeMarcoLab/fibsem/HEAD/fibsem/detection/test_image_2.tif | MIT | 이온 영상 각도, AutoScript 저장 구조 |
| T02 | Aquilos, Ga 이온, 20°, ScanRotation 180° | https://raw.githubusercontent.com/sklumpe/SerialFIB/HEAD/DummyImages/testimage1.tif | GPL-3.0 | 이온 영상 각도, ScanRotation 단위 |
| T03·T04·T05 | Helios Hydra CX, Xe 이온, 15.7~16° | https://nrds.inl.gov/dataset/a617_test6-7_setupimages , https://nrds.inl.gov/dataset/a617_test6-7_logimages | CC BY 4.0 | 34680 base64 XML + 34682 + 34683 |
| T05n | Hydra, 빈 FEI 태그(count 1) | 같은 logimages 기록 (slice_10_scanned_10.tif) | CC BY 4.0 | 빈 태그 음성 시험 |
| T06·T17 | Hydra 전자, 스테이지 16°, TiltCorrectionAngle 52° | 같은 INL 기록 | CC BY 4.0 | 스테이지 각과 기울기 보정 각 구분 |
| T07·T08 | Helios NanoLab 600i 전자, 45° / 수평, 79행 데이터 바, RGB | https://zenodo.org/records/20342808 | CC BY 4.0 | **데이터 바 글자와 원문값 대조**, RGB, 화소 데이터 바 |
| T09 | Helios G4 PFIB CXe 전자, 19.3°, TiltCorrectionAngle 56° | https://raw.githubusercontent.com/kit-data-manager/tomo_mapper/HEAD/tests/sampleData/images/SEM_Image-SliceImage-001.tif | Apache-2.0 | 34680 base64 XML |
| T10 | Aquilos 전자, 20° | https://ftp.ebi.ac.uk/empiar/world_availability/10847/data/2020-08-04_17_04_11_1_0_mode_0.tif | CC0 | AutoScript 저장, 큰 파일 |
| Helios 660 ×2, navcam ×3 | Helios NanoLab 660 전자 8·16비트, Nav-Cam(IRBeam) | https://raw.githubusercontent.com/hyperspy/rosettasciio/main/rsciio/tests/data/tiff/tiff_FEI_Helios.zip | GPL-3.0 | 29·39행 바, IRBeam, 숫자 아닌 값 |
| Scios ×3, Quanta | Scios 2, Quanta FEG 전자 | https://github.com/datasophos/NexusLIMS/tree/main/tests/unit/files | MIT | DatabarHeight=0인데 140행 큰 파일, 59행 바 |
| 1.png·2.png·3.png·fib_equiaxed_curtaining 회색 TIFF 사본 | 참고 그림 | `samples\` | 위 표와 같음 | 화소 데이터 바 추정만(장비 정보 없음) |

## 3. TIFF 장비 정보에서 확인한 것

### 3-1. 사실

- 25개 파일 모두 `pg_tiff`의 parse·read_fei·decode가 성공했다. 크기·비트 수, [Beam] Beam·StageT·StageTa·TiltCorrectionAngle·ScanRotation·PixelWidth·HFW·DatabarHeight 원문값과 34682 원문 줄 번호가 tifffile과 모두 같다. 6.8MB 파일도 decode 3.5ms, 데이터 바 추정 4ms로 느린 곳이 없다.
- 잘라 낸 사본 21개와 [Stage] 구역을 덮어쓴 사본 3개에서 panic이 없었고, 모두 한국어 오류로 끝났다. [Stage]가 망가진 사본은 빔 구역 StageTa로 기울기를 다시 잡았다.
- **각도 단위 증거**: T07 데이터 바에 `tilt 45 °`와 `HFW 20.7 µm`이 찍혀 있고(`results\previews\T07_0d_LeftGrain_003_bottom.png`에서 직접 확인), 같은 파일의 [Stage] StageT=0.785392(라디안이면 45.000°), [EBeam] HFW=2.072e-005(미터)다.
- 다른 장비 값도 라디안으로 읽으면 딱 떨어진다: 0.279251=16.000°, 0.349066=20.000°, 0.558473=32.00°, 0.907571=52.000°, 0.977384=56.000°, ScanRotation 3.14159=180°, 6.1638=353°. 수평 스테이지는 0이 아니라 6.54498e-006으로 저장된다.
- 25개 모두 [Stage] StageT와 빔 구역의 StageTa가 같은 문자열이다.
- 모든 파일에서 PixelWidth × ResolutionX = HFW(차이 0.0003% 이하). PixelWidth는 3.3e-09~3.6e-07 m.
- 참고 그림 `1.png`(Vion PFIB 이온 화면)의 데이터 바에는 `tilt 52 °`가 도로 찍혀 있다. 장비 정보가 없는 PNG라 원문값과 잇지는 못한다.
- **구역·키 이름**: [Beam] Beam은 이온 `IBeam`, 전자 `EBeam`, Nav-Cam `IRBeam`. 빔 구역은 [IBeam]/[EBeam]이고 [IBeam] Source는 `Ga LMIS`, `Xenon`, `Argon`. 이온 영상의 [IBeam] TiltCorrectionIsOn·TiltCorrectionAngle은 `no`가 아니라 **빈 문자열**이다. 전자 영상은 `TiltCorrectionIsOn=no`. 데이터 바 높이는 [PrivateFei] DatabarHeight.
- **태그 구성**: xT 화면 저장 파일은 INI가 파일 끝 쪽, AutoScript 저장 파일(T01·T02·T10)은 IFD가 8바이트 위치이고 INI가 약 150바이트 위치에 있다. xT 14.5(Hydra, PFIB CXe) 파일의 34680은 INI가 아니라 base64로 인코딩한 XML 한 줄(`77u/PD94…`로 시작, 약 81~88KB)이고, 34683은 XML이다. 34680에 INI가 든 원본은 하나도 못 찾았다.
- **데이터 바**: xT 화면 저장 파일 4종에서 TIFF 높이 − [Image] ResolutionY = DatabarHeight(29·39·59·79행). Scios 2 한 장은 DatabarHeight=0인데 차이가 140행이다(`pg_tiff`는 140을 씀). AutoScript·Slice&View 저장 파일은 바가 없고 DatabarHeight가 비었거나 0이다. **데이터 바가 붙은 이온 영상 TIFF는 하나도 못 찾았다.** 실제 바 맨 윗줄(ResolutionY 행)은 폭 전체가 252인 밝은 구분선이다(T07·T08·Helios 660).
- T07·T08은 RGB 3채널 8비트로 저장돼 있고 세 채널이 같다. `pg_tiff`는 `rgb_is_gray=true`로 바르게 회색으로 바꾼다.
- **CASE 판별**: 이온 영상 5장(32°, 20°, 15.7~16°)은 모두 "두 CASE와 다름", 전자 영상은 "이온빔 아님", Nav-Cam과 빈 태그는 "판단 불가"로 나왔다. T06은 스테이지 16°인데 TiltCorrectionAngle이 52°이며, `pg_tiff`는 StageT를 써서 52°로 잘못 잡지 않았다. **스테이지 52°나 0°로 찍은 이온 TIFF는 공개 자료에서 찾지 못했다.**

### 3-2. 해석

- StageT·StageTa·TiltCorrectionAngle·ScanRotation이 라디안이라는 것은 xT 5.5(Helios 600i)에서 **확정**(바 글자와 원문값이 직접 맞음), xT 13~20(Aquilos, PFIB, Hydra, Scios 2)에서 **확정에 가까운 유력**이다. 이온 영상(Beam=IBeam)의 StageT도 라디안일 가능성이 높지만, tilt 칸이 있는 바가 붙은 이온 TIFF가 없어 **잠정**으로 둔다.
- 길이(PixelWidth·HFW)가 미터라는 것은 **확정**이다. `pg_tiff`의 nm/px 환산은 맞다.
- `pg_tiff`의 각도 규칙(|값| ≤ 1.1이면 라디안)은 25개 파일과 모두 맞는다. 이론상 도로 저장된 1° 미만 값(예: 0.9076°)은 52°로 읽혀 CASE 1로 잘못 갈 수 있으므로, StageT·StageTa·바 글자를 함께 보여 주는 지금 방식을 유지하는 것이 좋다.
- CASE 판별 중 실제 파일로 검증된 것은 "두 CASE와 다름", "이온빔 아님", "판단 불가" 경로뿐이다. CASE 1·CASE 2 경로는 회사 TIFF로 확인해야 한다.

### 3-3. pg_tiff가 틀린 곳 (소스는 고치지 않음)

| # | 무엇 | 재현 | 권하는 고침 |
|---|---|---|---|
| 1 | `databar::estimate_databar`가 실제 데이터 바 맨 윗줄의 밝은 구분선을 빼서 1행 모자란다(T07: `top_row=1025 height=78`, 메타는 79). 장비 정보 없이 화소 추정만으로 자르면 영상 맨 아래에 밝은 가로선 1행이 남는다. 합성 `sample_fei_tiff`의 바에는 구분선이 없어 단위 시험이 못 잡는다. | `harness_tiff`로 `public-testdata\tiff\zenodo_mg\T07_0d_LeftGrain_003.tif`(또는 T08)를 읽는다. tifffile로 보면 1024행이 평균 252, 100% 같은 값이다. RosettaSciIO `FEI-Helios-Ebeam-8bits.tif`도 442행에 같은 구분선이 있다. | 경계를 찾은 뒤 바로 위 1~2행이 폭 전체가 거의 한 값(최빈값 비율 ≥ 0.99)이고 위 영상 행과 크게 다르면 바에 넣는다. 먼저 합성 바 맨 위에 밝은 1행을 넣어 실패하는 시험부터 만든다. |
| 2 | `fei::detect_kind`가 34680(과 34682)을 내용과 상관없이 INI로 분류한다. base64 XML 한 줄이 `=`로 끝나면 base64 전체가 키인 "구역 없는 항목" 1개로 들어간다. 값은 34682를 먼저 읽어 맞게 나오지만, 34682 없이 이런 34680만 있으면 "FEI 태그 있음" 뒤에 "알려진 항목 없음"이 된다. | `harness_tiff`로 T03·T05·T09·T17을 읽으면 `블록#0 태그 34680(FEI_SFEG) kind=INI … 구역 1개: (구역 없음:1항목)`. T04·T06은 구역 0개. | 이름 있는 구역과 항목이 있을 때만 INI로 본다. `PD94`/`77u/PD94`로 시작하면 "base64 XML"로 표시한다. has_fei_tag는 INI 블록이 실제로 있을 때만 참으로 둔다. |
| 3 | FEI 태그가 있지만 비었을 때(count 1) "알려진 항목을 하나도 읽지 못했습니다. 태그 원문을 확인해 주세요."가 나온다. 확인할 원문이 없다. Auto Slice&View 슬라이스 영상에서 흔하다. | `harness_tiff`로 `public-testdata\tiff\inl\T05n_slice_10_scanned_10.tif`를 읽는다(34682·34683 모두 ASCII×1, FEI 블록 0개). | 빈 태그를 따로 가려 "FEI 장비 정보 태그가 비어 있습니다(Slice&View 슬라이스 영상 등). 같은 세션의 다른 영상 값이나 nm/px 직접 입력을 쓰세요."로 안내한다. |

결함은 아니지만 알아 둘 것: 화소 데이터 바 추정은 출판 그림을 줄인 화면(1.png·2.png)에서 바를 못 찾는다(바 행의 바탕 비율 0.47~0.5). 장비가 저장한 TIFF에는 해당하지 않는다.

## 4. 경계 인식 시험 결과

### 4-1. 방법

- 흐름: [destripe] → non-local means(7, 21, h) → CLAHE(clip 2.0, 타일 = round(길이/256)) → Canny(`thresholds_from_sensitivity`) → `segment_grains` → 방향별 시험선 64개 → 절편(최소 구간 4화소) → ECD.
- 기본 설정: `denoise_h` 8, `edge_sensitivity` 60(Canny 44.8/112), `min_grain_area_px` 20, `merge_weak` 켬, `destripe_strength` 0.
- 자른 그림 23장 + 확대판 8장 = 31장, 실행 393회. 실행마다 경계(빨간 선)를 겹친 그림과 Canny 그림을 남겼다. 정답 경계는 없어서 겹친 그림을 눈으로 보고 판단했다.

### 4-2. 사실: OpenCV와 같음

- k5_fg(765x207), m14g2_b_ion(737x320), n13g3_a(860x620), m15g7_a(1600x790)에서 Rust NLM·CLAHE·Canny 출력이 cv2 4.13.0의 `fastNlMeansDenoising`·`createCLAHE`·`Canny(L1)`과 **0화소 다르다**(`results\cv_compare.txt`).
- `cv_compare.txt` 앞부분에 n13g3_a Canny가 8499화소 다르다고 나온 첫 실행이 남아 있는데, 이는 시험 도구의 python PGM 읽기 버그(첫 자료 바이트가 공백 값이면 머리를 잘못 자름) 때문이었고 고친 뒤 다시 돌린 결과는 0화소다. 프로젝트 crate의 문제가 아니다.

### 4-3. 사실: 그림별 판단(기본 설정)

| 그림 | 영역 수 | 평균 절편(px) | 판단 | 주된 문제 |
|---|---|---|---|---|
| k5_fg | 264 | 20.8 | 그럴듯함 | 밝기 차 작은 이웃 몇 쌍 합침, 이어 붙인 이음매 가로선 1곳. 쌍정 띠 살아 있음 |
| m14g2_b_ion | 320 | 23.2 | 그럴듯함 | 얇은 쌍정 띠 일부 조각, 접합선 가로선 |
| m16g9_bump | 275 | 24.1 | 대체로 그럴듯함 | 왼쪽 흐린 grain 여럿 합침 |
| rsos1 | 2380 | 8.6 | 그럴듯함 | JPEG 영향 약간 |
| k6_bottom_x2, k7_cg_fgl_x2 | 362, 656 | 42.1, 28.9 | 그럴듯함 | - |
| k7_fgl_pair(원본, x3) | 1596, 1722 | 7.8, 7.1(원본 px) | 대체로 그럴듯함 | 너무 미세해 판단 어려움, JPEG 덩어리 |
| m16g7_bump | 67 | 51.2 | 덜 나뉨 | 약한 경계 여럿 빠짐 |
| sr22_d | 29 | 61.9 | 덜 나뉨 | 넓은 회색 영역이 여러 grain을 합침 |
| s_hsu_x3 | 94 | 41.8 | 덜 나뉨 | 아래 pad의 넓은 pancake grain끼리 합침. 접합선은 경계로 잡힘(맞음) |
| sr22_c | 38 | 71.8 | 실패 | 접합선 균열·공극이 작은 grain 여럿으로 잡힘 |
| s_equi | 215 | 22.2 | 실패(커튼) | 커튼 줄이 세로 경계로 많이 잡힘, 구멍마다 작은 고리 |
| s_1, s_2 (PFIB) | 660, 416 | 9.2, 12.3 | 실패 | 촘촘한 커튼 따라 세로 조각 |
| s_rev23_b_x3 | 41 | 48.3 | 실패(저대비) | 심한 과병합 |
| n13g3_a | 2 | - | 실패(흐림) | Canny 경계 0.1%, 경계가 하나도 안 잡힘 |
| m15g7_a, s_juang4_aR (nt-Cu) | 456, 431 | 47.1, 16.3 | 실패 | 쌍정 많은 기둥은 쌍정 띠가 가로 조각으로 잘려 절편을 정함. 기둥 경계는 대부분 놓침 |
| sr15_d_x2 | 588 | 17.6 | 부분 실패 | 아래 쌍정층 덩어리로 쪼개짐, 표면 요철이 작은 고리 |
| m16g9_pad, m14g2_b_pad, s_hsu_pad (손 마스크) | 518, 644, 186 | 33.3, 22.3, 15.5 | 마스크만 맞으면 범프 쪽은 그럴듯 | FIB 손상 얼룩 조각, 글자가 마스크 안에 들어옴 |
| eb18_a, eb18_b, m14g2_c_ebeam (전자빔) | 99, 21, 7 | 101, 549, 639 | 기대대로 실패 | eb18_b에 watershed가 그린 곧은 가로·세로·대각선 가짜 경계 |

직접 열어 본 그림에서 덧붙인 관찰(정리 담당):
- `k5_fg__def_overlay.png`, `rsos1__def_overlay.png`: 경계가 grain 윤곽을 잘 따라가고, k5의 평행 쌍정 띠도 따로 남아 있다.
- `s_equi__ds1_overlay.png`: 기본(`s_equi__def_overlay.png`)보다 세로 가짜 경계가 크게 줄었지만, 오른쪽 가장자리의 밝은 커튼 몇 줄은 아직 세로 경계로 남는다.
- `m15g7_a__def_overlay.png`: 쌍정이 거의 없는 밝은 기둥은 기둥 윤곽이 세로 경계로 잡힌 곳도 있다. 쌍정이 촘촘한 기둥은 쌍정 띠마다 가로 조각이 생겨, "기둥 경계를 놓친다"기보다 "쌍정이 grain을 대신한다"에 가깝다.
- `eb18_b__def_overlay.png`: 접합선의 공극은 작은 고리로 잡히고, 공극 사이를 잇는 접합선과 함께 받침 없는 곧은 대각선·세로선이 그려진다.
- `n13g3_a__s90_overlay.png`(민감도 90): 어두운 덩어리를 따라 경계가 생겨 쓸 만해 보이지만, 밝기가 고른 곳을 가르는 선도 몇 개 있다.

### 4-4. 사실: 설정을 움직였을 때의 경향

| 그림 | h 4→25 (민감도 60) | 민감도 40→75 (h 8) | 최소 넓이 5→80 | 합치기 끔 |
|---|---|---|---|---|
| k5_fg | 17.7 → 28.3 (+60%) | 23.6 → 18.9 | 20.5 → 21.8 | 20.1 |
| m14g2_b_ion | 20.6 → 33.5 | 26.4 → 21.2 | 22.8 → 24.6 | 22.3 |
| m16g9_bump | 20.6 → 46.6 | 29.2 → 22.2 | 22.9 → 25.5 | 23.0 |
| m19g4_c | 14.0 → 45.5 (+225%) | 23.9 → 15.6 | 18.4 → 19.4 | 17.6 |
| m15g7_a | 40.7 → 105.6 | 66.8 → 37.7 | 46.8 → 47.5 | 42.1 |
| rsos1 | 7.3 → 12.7 | 9.1 → 8.1 | 8.4 → 10.0 | 8.6 |
| s_equi | 14.5 → 39.3 | 24.6 → 20.0 | 21.7 → 24.6 | 21.1 |

(값은 평균 절편, 화소)

- `denoise_h`가 결과를 가장 크게 바꾼다(평균 절편 60~225%). 그림의 잡음이 σ 0.2~1.4 DN밖에 안 되는데도 h 25에서는 약한 경계와 얇은 쌍정 띠가 먼저 뭉개진다.
- `edge_sensitivity`는 그다음(대체로 ±20%). `min_grain_area_px`와 `merge_weak`는 평균 절편을 몇 %만 바꾼다. 다만 최소 넓이 80은 평균 ECD를 25~50% 키운다.
- 흐리거나 대비가 낮은 그림은 민감도 85~90이 필요했다: n13g3_a 영역 2 → 215(민감도 90), 100에서는 1674(잡음까지 grain). s_rev23_b_x3 41 → 96, m16g7 67 → 118(85).
- 그럴듯한 Canny 높은 문턱은 그림마다 43~112(약 2.6배)로 다르다. CLAHE 뒤 기울기 백분위(G90·G99)로 나눠도 폭이 줄지 않았다(높은 문턱/G90 = 0.36~0.9).
- `destripe_strength` 1은 s_equi에서 커튼 경계를 대부분 없앴다(영역 215 → 163). PFIB s_1·s_2는 위쪽만 나아졌다(660 → 562).
- 받침 없는 곧은 가짜 경계: eb18_b(기본), sr22_d(민감도 85), n13g3_a(민감도 75). 약한 경계 합치기 조건이 "받침 < 0.35 **그리고** 밝기 차 < 8 DN"(`weak_support` 0.35, `weak_contrast` 8)이라 밝기 차가 8 DN을 넘으면 받침이 0이어도 남는다.
- 확대: 원본 px로 바꾼 평균 절편은 k7_fgl_pair 7.8 / x2 7.4 / x3 7.1, s_hsu 14.0 / x2 14.2 / x3 13.9로 거의 같다. 문턱을 배율로 나누면 영역 수가 두 배로 늘었다(과분할).
- 전자빔: 민감도 95 + h 4로 올리면 대비가 거의 없는 eb18_a에서 3746개 영역이 나온다.
- 견고성: 1x1, 3x2, 1x300, 한 가지 값 64x64, 빈 마스크, 8 px 바둑판에서 panic 없음. 다시 돌린 결과와 경계 그림 해시가 같다(스레드 수 자동만 시험).

### 4-5. 사실과 해석: 논문 값 비교 (Kumar 2026 Fig.5)

- 사실: 논문은 평균 grain 크기 Grain IQ 248 nm, EBSD 251 nm. 우리 값(6.6 nm/px로 환산): 기본 개수 평균 ECD(잘리지 않은 grain) 139 nm, 평균 절편 137 nm, h 15에서 159 nm, h 15 + 최소 넓이 80 + 잘린 grain 포함 200 nm, 넓이 가중 평균 ECD 288~333 nm.
- 해석: 논문 값은 우리 개수 평균과 넓이 가중 평균 사이에 있다. 개수 평균이 작은 까닭으로 (1) 쌍정 띠를 grain으로 센 것, (2) 높이 207 px(grain 5~6개)인 좁은 띠에서 잘린 grain을 빼면 큰 grain이 많이 빠지는 치우침, (3) 줄인 그림이라 작은 grain·얇은 쌍정이 뭉개진 것이 꼽힌다. 논문의 평균 정의(쌍정 포함 여부, 최소 크기, 테두리 grain 처리)는 본문에서 찾지 못해 비교는 대략적이다.

### 4-6. 대표 그림

모두 `%USERPROFILE%\AppData\Local\Temp\claude\3316caf21b160097\62147bdb-d4ac-4aec-acae-5aed74471392\scratchpad\public-testdata\results\` 아래.

- 잘 된 것: `images\k5_fg__def_overlay.png`, `images\rsos1__def_overlay.png`, `images\m16g9_bump__def_overlay.png`, `images\s_equi__ds1_overlay.png`
- 실패한 것: `images\s_equi__def_overlay.png`(커튼), `images\s_1__def_overlay.png`(PFIB 커튼), `images\n13g3_a__def_overlay.png`(경계 없음), `images\n13g3_a__s90_overlay.png`(민감도 90으로 회복), `images\m15g7_a__def_overlay.png`(nt-Cu), `images\eb18_b__def_overlay.png`(곧은 가짜 경계), `images\sr22_c__def_overlay.png`(균열 조각)
- 설정 격자: `sheets\grid_k5.png`, `sheets\grid_m16g9.png`, `sheets\grid_m15g7.png`, `sheets\grid_n13.png`
- 데이터 바: `previews\T07_0d_LeftGrain_003_bottom.png`
- 모든 실행 기록: `runs.jsonl`(393줄)

## 5. 권고

### 5-1. 기본 설정

- 기본값(`denoise_h` 8, `edge_sensitivity` 60, `min_grain_area_px` 20, `merge_weak` 켬, `destripe_strength` 0)은 그대로 둔다. 대비가 뚜렷한 이온 영상에서 그럴듯했고 바꿀 근거가 없다.
- h는 가장 민감한 설정인데, 논문 그림은 잡음이 σ 0.2~3 DN로 원본과 달라 이 시험으로는 정할 수 없다. 원본 TIFF에서 잡음 σ(Immerkaer 방법 등)를 재서 h를 제안하는 기능을 검토하고, 회사 원본으로 다시 맞춘다.
- 분석 영역의 Canny 경계가 약 2%보다 적으면 "경계가 거의 잡히지 않았습니다. 경계 민감도를 85~90으로 올려 보세요."를 보여 준다. 대비가 낮은 영상(밝기 σ 약 12 DN 미만)에서 민감도를 95 이상으로 올리면 "잡음이 grain으로 잡힐 수 있습니다" 경고를 낸다.
- 받침이 거의 없는(약 0.1 미만) watershed 경계는 밝기 차와 상관없이 합치는 규칙을 더하거나 고급 설정으로 연다.
- destripe는 기본 끔을 유지하되, 세로로 길고 곧은 경계가 많으면 켜라고 안내한다.
- 공극·구멍·접합선 균열은 grain 통계에서 뺀다(작고 아주 어둡거나 밝은 영역을 거르거나 따로 찾기).
- 결과 옆에 grain 정의(쌍정 포함 여부, 최소 넓이, 잘린 grain 제외)를 적고, 잘린 grain 포함 평균이나 넓이 가중 평균 ECD도 함께 낸다. nt-Cu용으로 쌍정 띠를 모 grain에 합치는 선택이나 기둥 폭 따로 재기를 검토한다.

### 5-2. 합성 이미지 생성기(`pg_synth`)

실제 그림에서 보였지만 합성 생성기가 만들지 않는 생김새:
- 기둥 grain을 가득 채운 폭 2~10 px 평행 쌍정 띠(nt-Cu). 기둥 경계는 흐리고 쌍정 경계는 뚜렷하게.
- 촘촘하고 넓은(폭 수~수십 px) 밝은 PFIB 커튼, 구멍 아래로 늘어진 커튼 꼬리.
- 밝은 가장자리가 있는 구멍·공극, 접합선을 따라 늘어선 공극과 균열.
- FIB 손상·재증착 얼룩, 표면 요철 무늬, grain 안 밝기 기울기.
- 밝기 차가 몇 DN뿐인 이웃 grain 쌍.
- 경계 폭 4~6 px 흐림, JPEG 덩어리, 이어 붙인 영상의 이음매.
- 절연막만큼 어두운 grain(마스크 오류 유발).
- 윗면이 함께 보이는 비스듬한 단면(CASE 2식).
- 데이터 바 맨 윗줄의 밝은 구분선 1행(결함 1의 시험용).

### 5-3. pad 찾기(`pg_pad`)

- 손으로 잡은 Cu 마스크로 돌렸을 때만 범프 쪽 결과가 그럴듯했다. 마스크가 틀리면 바로 결과가 틀리므로, pad 찾기는 다음 경우를 시험에 넣는다: 절연막만큼 어두운 grain이 pad 가장자리에 있는 경우(m14g2_b_pad), 그림 글자·눈금 막대가 pad 위에 겹친 경우, 위 RDL의 FIB 손상 얼룩, 언더필 공극(m16g9), 윗면이 함께 보이는 비스듬한 단면(Materials 15:937 Fig.4, Sci. Rep. 2018 28812 Fig.1).
- 한 장에 pad 쌍이 여러 개 있는 입력(Materials 18:5152 Fig.1(c), 전자 영상)도 후보로 받아 두었다.

### 5-4. 확인 exe·CASE 판별

- `pg_tiff` 결함 1~3을 고친다(3-3 표). 고치기 전에 합성 fixture로 실패하는 시험을 먼저 만든다: 바 맨 위 밝은 구분선, 34680 base64 XML + 34682 + 34683, 비어 있는 count 1 FEI 태그, IFD가 8바이트 위치인 AutoScript 파일, RGB FEI 영상, 숫자가 아닌 값이 든 IRBeam 파일. 받은 파일은 프로젝트에 복사하지 않는다.
- CASE 1(52°)·CASE 2(0°) 경로는 실제 이온 TIFF로 아직 확인되지 않았다. 확인 exe를 회사 PC에서 돌릴 때 [Stage] StageT, [IBeam] StageTa, 데이터 바의 tilt 글자 세 가지를 함께 적어 달라고 사용자에게 부탁한다.
- 스테이지 각과 TiltCorrectionAngle은 다르다(T06: 16° 대 52°). CASE 판별은 지금처럼 StageT(없으면 StageTa)로만 한다.
- 화면 캡처나 문서에서 가져온 그림은 화소 데이터 바 추정이 실패하므로 바 높이를 손으로 넣는 방법을 둔다.

## 6. 한계

- 논문 그림은 줄이고 압축한 것(PNG·JPEG)이라 회사 원본 TIFF와 다르다. 잡음이 σ 0.2~3 DN로 매우 작고, 작은 grain·얇은 쌍정이 뭉개져 있으며, 글자·화살표·눈금 막대가 겹쳐 있다. h 값과 잡음 관련 판단은 이 시험으로 정할 수 없다.
- 정답 경계가 없어 판단은 눈으로 했다. EBSD 정답이 있는 그림(Materials 16:5822 Fig.7·8)과 수치 정답이 있는 그림(Kumar Fig.5)도 정의가 달라 대략적으로만 견줬다.
- nm/px는 눈금 막대를 눈으로 잰 값(±10%)이고, `fib_equiaxed_curtaining.png`는 눈금이 없어 nm 결과가 없다.
- 어느 그림의 캡션에도 촬영 기울기(CASE 1·2)가 적혀 있지 않다.
- 공개 TIFF 중 스테이지 52°·0° 이온 영상, 데이터 바가 붙은 이온 영상, 금속 시료의 Ga FIB 채널링 원본은 하나도 없었다. 이온 TIFF 5장은 모두 cryo·Slice&View용 장비의 것이다. RosettaSciIO·NexusLIMS 파일은 화소가 시험용이거나 0이라 화소 데이터 바 시험에는 T07·T08만 쓸 수 있었다.
- s_rev23_b와 1.png·2.png는 공개 라이선스가 아니어서 이 PC 안 시험에만 썼다. 공개 문서나 fixture에 넣지 않는다.
- 결정성은 같은 스레드 수(자동)로 다시 돌려 보기만 했고, 스레드 수를 바꾼 비교는 하지 않았다.
- Hugging Face의 AutoLamella 자료(이온 영상 포함)는 허용된 받는 곳 목록에 없어 확인하지 않았다. 쓰려면 사용자 확인이 필요하다.
