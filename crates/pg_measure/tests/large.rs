//! 큰 지도: 해석적으로 답을 아는 정육각형 격자와의 비교, 그리고 속도 측정(평소에는 건너뛴다).

mod common;

use common::{Rng, h_line, v_line};
use pg_img::{Labels, Mask};
use pg_measure::{
    BondLine, DEFAULT_LINES_PER_DIR, DEFAULT_MIN_BRIDGE_NM, DEFAULT_MIN_RUN_PX, Dir, Scale,
    TestLine, bond_metrics, cut_labels_at_line, ecd, intercepts, split_mask_at_line, test_lines,
};

/// 정육각형 벌집 번호 지도. 이웃한 중심 사이의 거리가 `a`이고 격자를 `theta`(라디안)만큼 돌렸다.
/// 화소 중심에서 가장 가까운 격자점의 조각에 넣는다(삼각 격자의 Voronoi 조각 = 정육각형).
fn hex_map(w: usize, h: usize, a: f64, theta: f64) -> Labels {
    let (v1x, v1y) = (a * theta.cos(), a * theta.sin());
    let third = std::f64::consts::FRAC_PI_3;
    let (v2x, v2y) = (a * (theta + third).cos(), a * (theta + third).sin());
    let det = v1x * v2y - v1y * v2x;
    // 격자 색인의 범위: |u|, |v| <= (영상 대각선) / (a sin 60°). 반올림과 이웃 탐색 몫으로 3을 더한다.
    let diag = ((w * w + h * h) as f64).sqrt();
    let half = (diag / (a * third.sin())).ceil() as i64 + 3;
    let span = 2 * half;
    let mut labels = Labels::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
            // 격자 좌표 (u, v): p = u * v1 + v * v2
            let u = (px * v2y - py * v2x) / det;
            let v = (py * v1x - px * v1y) / det;
            let (iu, iv) = (u.round() as i64, v.round() as i64);
            let mut best = (f64::INFINITY, 0i64, 0i64);
            for dv in -1..=1 {
                for du in -1..=1 {
                    let (i, j) = (iu + du, iv + dv);
                    let (cx, cy) = (
                        i as f64 * v1x + j as f64 * v2x,
                        i as f64 * v1y + j as f64 * v2y,
                    );
                    let d = (cx - px) * (cx - px) + (cy - py) * (cy - py);
                    if d < best.0 {
                        best = (d, i, j);
                    }
                }
            }
            let (i, j) = (best.1 + half, best.2 + half);
            assert!(
                (0..span).contains(&i) && (0..span).contains(&j),
                "격자 색인이 범위를 벗어났습니다"
            );
            labels.set(x, y, (j * span + i + 1) as u32);
        }
    }
    labels
}

/// 격자를 돌린 각도(도). 행마다 경계의 위상이 달라지게 하려고 돌린다.
const HEX_TILT_DEG: f64 = 10.0;
/// 정육각형 격자 시험의 영상 크기와 분석 영역 `x = HEX_X0..HEX_X1`, `y = HEX_Y0..HEX_Y1`.
const HEX_W: usize = 900;
const HEX_H: usize = 700;
const HEX_X0: usize = 40;
const HEX_X1: usize = 860;
const HEX_Y0: usize = 30;
const HEX_Y1: usize = 670;

/// 정육각형 격자 위에 잡은 분석 영역 하나(시험용).
struct HexField {
    /// 영역 안에만 번호가 있는 지도(밖은 0).
    labels: Labels,
    /// 분석 영역.
    region: Mask,
    /// 영역 바로 바깥의 한 줄 테두리: "분석 영역 선이 Cu를 자른 곳".
    cut: Mask,
    /// 영역의 모든 행(가로선)과 모든 열(세로선).
    lines: Vec<TestLine>,
}

/// 변의 길이(= 외접원 반지름)가 `s`화소인 정육각형 격자를 `HEX_TILT_DEG`만큼 돌려 깔고 분석 영역을 잡는다.
fn hex_field(s: f64) -> HexField {
    let all = hex_map(HEX_W, HEX_H, 3f64.sqrt() * s, HEX_TILT_DEG.to_radians());
    // 영역 밖의 번호는 0으로 지운다.
    let mut labels = Labels::new(HEX_W, HEX_H);
    let mut region = Mask::new(HEX_W, HEX_H);
    for y in HEX_Y0..HEX_Y1 {
        for x in HEX_X0..HEX_X1 {
            labels.set(x, y, all.get(x, y));
            region.set(x, y, 1);
        }
    }
    // 분석 영역 선이 Cu를 자른 것으로 표시한다: 영역 바로 바깥의 한 줄 테두리.
    let mut cut = Mask::new(HEX_W, HEX_H);
    for x in HEX_X0..HEX_X1 {
        cut.set(x, HEX_Y0 - 1, 1);
        cut.set(x, HEX_Y1, 1);
    }
    for y in HEX_Y0..HEX_Y1 {
        cut.set(HEX_X0 - 1, y, 1);
        cut.set(HEX_X1, y, 1);
    }
    let mut lines: Vec<TestLine> = (HEX_Y0..HEX_Y1).map(|y| h_line(y, y)).collect();
    lines.extend((HEX_X0..HEX_X1).map(|x| v_line(x, x)));
    HexField {
        labels,
        region,
        cut,
        lines,
    }
}

/// 변의 길이가 `s`인 정육각형 격자(`HEX_TILT_DEG` 회전)의 해석값: (가로 평균 절편, 세로 평균 절편, 넓이).
///
/// 중심 간격 a = sqrt(3) s, 넓이 A = (3 sqrt(3) / 2) s^2.
/// 한 방향의 평균 절편(평균 현 길이) = A / (그 방향에 수직인 조각의 폭)이다.
///   10° 돌리면 꼭짓점 방향은 40°, 100°, 160°, 220°, 280°, 340°.
///   가로선: 세로 폭 = 2 s sin 100° = 2 s cos 10° -> 평균 절편 = A / (2 s cos 10°)
///   세로선: 가로 폭 = 2 s |cos 160°| = 2 s cos 20° -> 평균 절편 = A / (2 s cos 20°)
fn hex_truth(s: f64) -> (f64, f64, f64) {
    let area = 1.5 * 3f64.sqrt() * s * s;
    let want_h = area / (2.0 * s * HEX_TILT_DEG.to_radians().cos());
    let want_v = area / (2.0 * s * (30.0 - HEX_TILT_DEG).to_radians().cos());
    (want_h, want_v, area)
}

#[test]
fn hexagon_tiling_matches_analytic_mean_intercept_and_ecd() {
    // 변의 길이 s = 24화소인 정육각형(ECD 약 43.7화소). 해석값은 `hex_truth`의 주석 참고.
    let s = 24.0f64;
    let (want_h, want_v, area) = hex_truth(s);
    let want_ecd = (4.0 * area / std::f64::consts::PI).sqrt();
    let HexField {
        labels,
        region,
        cut,
        lines,
    } = hex_field(s);
    let scale = Scale {
        px_w_nm: 1.0,
        px_h_nm: 1.0,
    };

    // 잘린 끝에 1/2 규칙을 쓰면 해석값과 1.5% 안에서 맞는다(남는 차이는 아래 시험이 따로 잰다).
    let r = intercepts(&labels, &region, Some(&cut), &scale, &lines, 1).unwrap();
    let (got_h, got_v) = (r.horizontal.mean_nm.unwrap(), r.vertical.mean_nm.unwrap());
    let (err_h, err_v) = (got_h / want_h - 1.0, got_v / want_v - 1.0);
    println!(
        "육각형 격자: 가로 {got_h:.3} (해석값 {want_h:.3}, 오차 {:+.2}%), 세로 {got_v:.3} (해석값 {want_v:.3}, 오차 {:+.2}%)",
        err_h * 100.0,
        err_v * 100.0
    );
    assert!(err_h.abs() < 0.015, "가로 평균 절편 오차 {err_h}");
    assert!(err_v.abs() < 0.015, "세로 평균 절편 오차 {err_v}");
    assert_eq!(r.horizontal.cut_ends, 2 * (HEX_Y1 - HEX_Y0) as u64);
    assert_eq!(r.vertical.cut_ends, 2 * (HEX_X1 - HEX_X0) as u64);

    // 같은 자리를 "실제 끝"으로 세면(잘린 조각을 온전한 절편으로 세면) 선마다 절편이 하나씩 늘어
    // 평균 절편이 2.5~7% 작게 나온다. 가장자리 규칙을 Cu가 잘린 곳에만 쓰는 까닭이다.
    let biased = intercepts(&labels, &region, None, &scale, &lines, 1).unwrap();
    let bias_h = biased.horizontal.mean_nm.unwrap() / want_h - 1.0;
    let bias_v = biased.vertical.mean_nm.unwrap() / want_v - 1.0;
    println!(
        "  잘린 끝을 실제 끝으로 셌을 때: 가로 {:+.2}%, 세로 {:+.2}%",
        bias_h * 100.0,
        bias_v * 100.0
    );
    assert!((-0.07..-0.025).contains(&bias_h), "가로 치우침 {bias_h}");
    assert!((-0.07..-0.025).contains(&bias_v), "세로 치우침 {bias_v}");

    // ECD: 잘리지 않은 조각은 온전한 정육각형이다. 평균 ECD는 해석값과 0.3% 안, 조각마다 넓이는 3% 안.
    let e = ecd(&labels, &region, Some(&cut), &scale).unwrap();
    assert!(e.uncut_count > 250, "온전한 조각 수 {}", e.uncut_count);
    let mean = e.mean_ecd_nm.unwrap();
    println!(
        "  평균 ECD {mean:.3} (해석값 {want_ecd:.3}, 오차 {:+.3}%), 온전한 조각 {}개",
        (mean / want_ecd - 1.0) * 100.0,
        e.uncut_count
    );
    assert!((mean / want_ecd - 1.0).abs() < 0.003);
    for g in e.grains.iter().filter(|g| !g.cut) {
        assert!(
            (g.area_px as f64 / area - 1.0).abs() < 0.03,
            "조각 {} 넓이 {}",
            g.label,
            g.area_px
        );
    }
    // cut 마스크가 없으면 가장자리에서 잘린 조각까지 평균에 들어가 평균 ECD가 작아진다.
    let e_all = ecd(&labels, &region, None, &scale).unwrap();
    assert!(e_all.uncut_count > e.uncut_count);
    assert!(e_all.mean_ecd_nm.unwrap() < mean);
}

/// 화소 격자 위에서 센 평균 절편이 연속 좌표의 값보다 얼마나 크게 나오는지의 1차 어림(상대 오차).
///
/// - `s`: 정육각형 변의 길이(화소).
/// - `delta_deg`: 시험선에 수직인 방향과 가장 가까운 꼭짓점 방향 사이의 각(가로선 10°, 세로선 20°).
/// - `line_px`: 시험선 하나의 Cu 구간 길이(화소). 양 끝이 모두 잘린 끝이다.
///
/// 까닭은 두 가지다.
/// 1. 꼭짓점 근처를 지나는 현은 꼭짓점에서 수직으로 `t`만큼 떨어진 곳에서 길이가 `c t`다
///    (`c = cot(30° - delta) + cot(30° + delta)`: 꼭짓점의 두 변이 시험선과 이루는 각이 `30° ∓ delta`).
///    길이 `l < 1`인 현은 화소 중심을 하나도 품지 못할 확률이 `1 - l`이고, 그러면 그 조각은 세어지지 않는다.
///    조각마다 위아래 꼭짓점 두 곳에서 `2 x ∫(1 - c t) dt = 1 / c`개가 사라지고,
///    조각 하나를 지나는 시험선은 `2 s cos(delta)`개이므로 절편 수가 `1 / (c x 2 s cos(delta))`만큼 준다.
/// 2. 잘린 끝에서는 첫 화소의 중심부터 보이는데 길이는 화소 가장자리부터 센다. 잘린 끝 하나에
///    0.5화소씩 길이가 더 들어가므로, 양 끝이 잘린 길이 `L`의 구간은 `1 / L`만큼 크게 나온다.
fn raster_bias_estimate(s: f64, delta_deg: f64, line_px: f64) -> f64 {
    let cot = |deg: f64| 1.0 / deg.to_radians().tan();
    let c = cot(30.0 - delta_deg) + cot(30.0 + delta_deg);
    let vanished = 1.0 / (c * 2.0 * s * delta_deg.to_radians().cos());
    vanished + 1.0 / line_px
}

#[test]
fn raster_bias_of_mean_intercept_grows_as_grains_get_smaller() {
    // 번호 지도가 참값 그대로여도, 화소 격자 위에서 센 평균 절편은 연속 좌표의 해석값보다 조금 크다.
    // 조각이 작을수록 커지므로(대략 크기에 반비례) 크기를 재서 적어 두고, 위의 어림과 맞는지 본다.
    // 판정용 합성 이미지의 참값을 연속 좌표로 정하면 이 차이가 그대로 오차로 보인다.
    let scale = Scale {
        px_w_nm: 1.0,
        px_h_nm: 1.0,
    };
    let (len_h, len_v) = ((HEX_X1 - HEX_X0) as f64, (HEX_Y1 - HEX_Y0) as f64);
    let mut prev = (0.0f64, 0.0f64);
    for s in [24.0f64, 12.0, 6.0] {
        let f = hex_field(s);
        let (want_h, want_v, area) = hex_truth(s);
        let r = intercepts(&f.labels, &f.region, Some(&f.cut), &scale, &f.lines, 1).unwrap();
        let err_h = r.horizontal.mean_nm.unwrap() / want_h - 1.0;
        let err_v = r.vertical.mean_nm.unwrap() / want_v - 1.0;
        let est_h = raster_bias_estimate(s, HEX_TILT_DEG, len_h);
        let est_v = raster_bias_estimate(s, 30.0 - HEX_TILT_DEG, len_v);
        println!(
            "화소 격자 치우침: 변 {s}화소(ECD {:.1}화소) 가로 {:+.2}% (어림 {:+.2}%), 세로 {:+.2}% (어림 {:+.2}%)",
            (4.0 * area / std::f64::consts::PI).sqrt(),
            err_h * 100.0,
            est_h * 100.0,
            err_v * 100.0,
            est_v * 100.0
        );
        // 조각이 작아질수록 커진다.
        assert!(err_h > prev.0 && err_v > prev.1, "변 {s}: {err_h}, {err_v}");
        prev = (err_h, err_v);
        // 어림과 0.1%p 안에서 맞는다: 위의 두 가지 말고 다른 치우침은 없다는 뜻이다.
        assert!(
            (err_h - est_h).abs() < 1e-3,
            "변 {s} 가로: 잰 값 {err_h}, 어림 {est_h}"
        );
        assert!(
            (err_v - est_v).abs() < 1e-3,
            "변 {s} 세로: 잰 값 {err_v}, 어림 {est_v}"
        );
    }
}

/// 접합선을 넘어 반대쪽 pad로 들어간 "혀" 모양 영역 하나(연속 좌표로 정한 참값).
struct Tongue {
    /// 이 영역을 차지하는 grain의 번호.
    label: u32,
    /// 가로 범위 `[x0, x1)`(화소 가장자리 좌표).
    x0: f64,
    x1: f64,
    /// 접합선에 수직으로 잰 깊이(nm).
    depth_nm: f64,
    /// 아래 pad 쪽으로 내려간 것이면 참, 위 pad 쪽으로 올라간 것이면 거짓.
    down: bool,
}

#[test]
fn synthetic_bonded_pair_matches_geometric_truth() {
    // 계획서 완료 기준: "접합면 지표는 합성 접합 쌍에서 BIF 오차 2%p, GPD 오차 0.05 이하다
    // (위아래 중 큰 평균 ECD가 64픽셀 이상일 때)". 여기서는 번호 지도가 참값 그대로일 때
    // 화소 격자 위의 계산이 연속 좌표의 참값과 얼마나 맞는지 본다.
    //
    // 도형(연속 좌표, 1400 x 800 영상)
    //   접합선 y = 385.3 + 0.02 x, 화소 4 x 5 nm(세로가 더 긴 CASE 2 같은 화소)
    //   pad 쌍: x = 100..1300, 위 pad는 y = 100부터 접합선까지, 아래 pad는 접합선부터 y = 700까지
    //   위 pad의 grain: 폭 150인 기둥 8개(번호 1~8), x = 100 + 150 i 에서 시작
    //   아래 pad의 grain: 폭 150인 기둥을 40만큼 밀어 놓은 9개(번호 101~109), 경계는 x = 210, 360, ...
    //   -> 기둥만 있으면 접합선 위아래의 번호가 모든 열에서 다르다(다리 없음).
    //   혀: 위 grain 2, 5, 7이 아래로, 아래 grain 108이 위로 넘어가 있다. 위 grain 3은 6화소 폭으로만 넘어간다.
    let (w, h) = (1400usize, 800usize);
    let line = BondLine {
        y0: 385.3,
        slope: 0.02,
    };
    let scale = Scale {
        px_w_nm: 4.0,
        px_h_nm: 5.0,
    };
    let tongues = [
        Tongue {
            label: 2,
            x0: 270.3,
            x1: 360.8,
            depth_nm: 120.0,
            down: true,
        },
        Tongue {
            label: 5,
            x0: 720.4,
            x1: 780.9,
            depth_nm: 200.0,
            down: true,
        },
        Tongue {
            label: 7,
            x0: 1020.2,
            x1: 1140.7,
            depth_nm: 60.0,
            down: true,
        },
        Tongue {
            label: 3,
            x0: 470.3,
            x1: 476.3,
            depth_nm: 100.0,
            down: true,
        },
        Tongue {
            label: 108,
            x0: 1160.6,
            x1: 1210.1,
            depth_nm: 150.0,
            down: false,
        },
    ];
    // 접합선에서 세로로 1화소 떨어지면 수직 거리는 px_h x px_w / sqrt(px_w^2 + (slope x px_h)^2) nm다.
    let col_len = (4.0f64 * 4.0 + (0.02 * 5.0) * (0.02 * 5.0)).sqrt();
    let nm_per_row = 5.0 * 4.0 / col_len;

    // 화소 중심이 어느 도형에 드는지로 번호를 정한다.
    let mut labels = Labels::new(w, h);
    let mut pair = Mask::new(w, h);
    for y in 100..700 {
        for x in 100..1300 {
            let (cx, cy) = (x as f64 + 0.5, y as f64 + 0.5);
            let off = cy - line.y_at(cx); // 접합선에서 아래로 잰 세로 거리(화소)
            let mut label = if off < 0.0 {
                1 + ((cx - 100.0) / 150.0).floor() as u32
            } else {
                101 + ((cx - 60.0) / 150.0).floor() as u32
            };
            for t in &tongues {
                let rows = t.depth_nm / nm_per_row;
                let inside = if t.down {
                    (0.0..rows).contains(&off)
                } else {
                    off < 0.0 && -off <= rows
                };
                if inside && (t.x0..t.x1).contains(&cx) {
                    label = t.label;
                }
            }
            labels.set(x, y, label);
            pair.set(x, y, 1);
        }
    }
    let (upper, lower) = split_mask_at_line(&pair, &line).unwrap();
    let m = bond_metrics(
        &labels,
        &upper,
        &lower,
        None,
        &line,
        &scale,
        DEFAULT_MIN_BRIDGE_NM,
    )
    .unwrap();

    // --- 참값 ---
    // BIF: 다리 폭의 합 / 겹침 폭. 접합선을 따라 잰 길이는 가로 폭에 같은 배율이 곱해지므로 가로 폭의 비와 같다.
    //   다리 = 폭 40 nm 이상인 혀: 90.5 + 60.5 + 120.5 + 49.5 = 321 화소. 6화소 혀(24 nm)는 다리가 아니다.
    let true_bif = (90.5 + 60.5 + 120.5 + 49.5) / 1200.0;
    // 깊이: 다리가 있는 grain 넷의 혀 깊이.
    let true_depths = [(2u32, 120.0), (5, 200.0), (7, 60.0), (108, 150.0)];
    // 넓이(화소^2): 기둥은 사다리꼴이고 혀는 평행사변형(가로 폭 x 세로 두께)이다.
    let tongue_area = |t: &Tongue| (t.x1 - t.x0) * (t.depth_nm / nm_per_row);
    let overlap = |a0: f64, a1: f64, b0: f64, b1: f64| (a1.min(b1) - a0.max(b0)).max(0.0);
    let mut upper_areas = Vec::new();
    for i in 0..8 {
        let (xa, xb) = (100.0 + 150.0 * i as f64, 250.0 + 150.0 * i as f64);
        let mut area = (xb - xa) * (line.y_at((xa + xb) / 2.0) - 100.0);
        // 위로 올라온 혀가 차지한 만큼 뺀다.
        for t in tongues.iter().filter(|t| !t.down) {
            area -= overlap(xa, xb, t.x0, t.x1) * (t.depth_nm / nm_per_row);
        }
        upper_areas.push(area);
    }
    let mut lower_areas = Vec::new();
    for j in 0..9 {
        let xa = (60.0 + 150.0 * j as f64).max(100.0);
        let xb = (210.0 + 150.0 * j as f64).min(1300.0);
        let mut area = (xb - xa) * (700.0 - line.y_at((xa + xb) / 2.0));
        for t in tongues.iter().filter(|t| t.down) {
            area -= overlap(xa, xb, t.x0, t.x1) * (t.depth_nm / nm_per_row);
        }
        lower_areas.push(area);
    }
    // 혀는 반대쪽 pad에서 따로 한 조각이 된다(접합선에서 자른 뒤의 조각).
    upper_areas.extend(tongues.iter().filter(|t| !t.down).map(tongue_area));
    lower_areas.extend(tongues.iter().filter(|t| t.down).map(tongue_area));
    assert_eq!((upper_areas.len(), lower_areas.len()), (9, 13));
    let mean_ecd = |areas: &[f64]| {
        let px_area = 4.0 * 5.0;
        areas
            .iter()
            .map(|a| (4.0 * a * px_area / std::f64::consts::PI).sqrt())
            .sum::<f64>()
            / areas.len() as f64
    };
    let (true_upper, true_lower) = (mean_ecd(&upper_areas), mean_ecd(&lower_areas));
    let true_d_max = true_upper.max(true_lower);
    let true_gpd = (120.0 + 200.0 + 60.0 + 150.0) / 4.0 / true_d_max;
    // 이 시험의 전제: 큰 쪽 평균 ECD가 64화소 이상(가장 큰 화소 5 nm 기준으로도).
    assert!(true_d_max / 5.0 >= 64.0);

    // --- 견주기 ---
    println!(
        "합성 접합 쌍: BIF {:.4} (참값 {true_bif:.4}), GPD {:.4} (참값 {true_gpd:.4}), D_max {:.1} nm (참값 {true_d_max:.1})",
        m.bif.unwrap(),
        m.gpd.unwrap(),
        m.d_max_nm.unwrap()
    );
    assert_eq!(m.overlap_cols, 1200);
    assert_eq!(m.bridges.len(), 4);
    assert_eq!(m.narrow_candidates.len(), 1);
    assert_eq!(m.narrow_candidates[0].label, 3);
    // 계획서의 합격선(BIF 2%p, GPD 0.05)과, 실제로 나오는 훨씬 작은 오차(BIF 0.5%p, GPD 0.01).
    let bif_err = m.bif.unwrap() - true_bif;
    let gpd_err = m.gpd.unwrap() - true_gpd;
    assert!(bif_err.abs() <= 0.02 && gpd_err.abs() <= 0.05);
    assert!(bif_err.abs() < 0.005, "BIF 오차 {bif_err}");
    assert!(gpd_err.abs() < 0.01, "GPD 오차 {gpd_err}");
    // 걸친 grain마다: 반대쪽과 깊이. 깊이는 화소의 먼 쪽 모서리까지 재므로 참값과 0.6행 안에서 맞는다.
    assert_eq!(m.straddlers.len(), 4);
    for (s, (label, depth)) in m.straddlers.iter().zip(true_depths) {
        assert_eq!(s.label, label);
        let want_side = if label == 108 {
            pg_measure::Side::Upper
        } else {
            pg_measure::Side::Lower
        };
        assert_eq!(s.opposite, want_side);
        let err_rows = (s.depth_nm - depth) / nm_per_row;
        println!(
            "  grain {label}: 깊이 {:.2} nm (참값 {depth}, 차이 {err_rows:+.2}행)",
            s.depth_nm
        );
        assert!(
            err_rows.abs() <= 0.6,
            "grain {label} 깊이 차이 {err_rows}행"
        );
    }
    // 평균 ECD는 참값과 0.5% 안.
    assert_eq!((m.upper_ecd_count, m.lower_ecd_count), (9, 13));
    assert!((m.upper_mean_ecd_nm.unwrap() / true_upper - 1.0).abs() < 0.005);
    assert!((m.lower_mean_ecd_nm.unwrap() / true_lower - 1.0).abs() < 0.005);
    assert!((m.d_max_nm.unwrap() / true_d_max - 1.0).abs() < 0.005);
    // ECD 합과 개수로 평균을 다시 낼 수 있다(조건 단위 집계용).
    assert_eq!(
        m.upper_mean_ecd_nm,
        Some(m.upper_ecd_sum_nm / m.upper_ecd_count as f64)
    );
    assert_eq!(
        m.lower_mean_ecd_nm,
        Some(m.lower_ecd_sum_nm / m.lower_ecd_count as f64)
    );
}

/// 격자 칸마다 씨앗 하나를 칸 가운데 절반 안에 흩어 놓은 Voronoi 번호 지도(큰 영상용).
/// 씨앗이 칸의 가운데 절반 안에 있으므로 화소마다 둘레 3 x 3 칸의 씨앗만 보면 가장 가까운 씨앗을 찾는다.
fn jittered_voronoi(w: usize, h: usize, cell: usize, rng: &mut Rng) -> Labels {
    let (gw, gh) = (w.div_ceil(cell), h.div_ceil(cell));
    let seeds: Vec<(f64, f64)> = (0..gw * gh)
        .map(|i| {
            let (gx, gy) = (i % gw, i / gw);
            let sx = (gx as f64 + 0.25 + 0.5 * rng.unit()) * cell as f64;
            let sy = (gy as f64 + 0.25 + 0.5 * rng.unit()) * cell as f64;
            (sx, sy)
        })
        .collect();
    let mut labels = Labels::new(w, h);
    for y in 0..h {
        let gy = y / cell;
        for x in 0..w {
            let gx = x / cell;
            let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
            let mut best = (f64::INFINITY, 0usize);
            for ny in gy.saturating_sub(1)..(gy + 2).min(gh) {
                for nx in gx.saturating_sub(1)..(gx + 2).min(gw) {
                    let i = ny * gw + nx;
                    let (sx, sy) = seeds[i];
                    let d = (sx - px) * (sx - px) + (sy - py) * (sy - py);
                    if d < best.0 {
                        best = (d, i);
                    }
                }
            }
            labels.set(x, y, best.1 as u32 + 1);
        }
    }
    labels
}

/// 함수를 여러 번 돌려 가장 짧은 시간(ms)을 돌려준다.
fn best_ms<T>(repeat: usize, mut run: impl FnMut() -> T) -> (f64, T) {
    let mut best = f64::INFINITY;
    let mut last = None;
    for _ in 0..repeat {
        let start = std::time::Instant::now();
        let value = run();
        best = best.min(start.elapsed().as_secs_f64() * 1e3);
        last = Some(value);
    }
    (best, last.expect("한 번 이상 돌려야 합니다"))
}

/// 속도 측정. 평소 테스트에서는 건너뛴다. 재려면
/// `cargo test -p pg_measure --release --test large -- --ignored --nocapture`
#[test]
#[ignore = "속도 측정용: --ignored --nocapture 로 따로 돌린다"]
fn speed_on_3072x2048() {
    let (w, h) = (3072usize, 2048usize);
    let mut rng = Rng(3072 * 2048);
    let all = jittered_voronoi(w, h, 40, &mut rng);
    // 접합 쌍: x = 200..2872, y = 150..1900, 접합선은 살짝 기운 y = 1020 + 0.004 x.
    let mut labels = Labels::new(w, h);
    let mut pair = Mask::new(w, h);
    for y in 150..1900 {
        for x in 200..2872 {
            labels.set(x, y, all.get(x, y));
            pair.set(x, y, 1);
        }
    }
    let line = BondLine {
        y0: 1020.0,
        slope: 0.004,
    };
    let scale = Scale {
        px_w_nm: 5.0,
        px_h_nm: 5.0,
    };
    let repeat = 7;

    let (t_split, (upper, lower)) = best_ms(repeat, || split_mask_at_line(&pair, &line).unwrap());
    let (t_lines, lines) = best_ms(repeat, || {
        let mut lines = test_lines(&upper, Dir::Horizontal, DEFAULT_LINES_PER_DIR);
        lines.extend(test_lines(&upper, Dir::Vertical, DEFAULT_LINES_PER_DIR));
        lines
    });
    let (t_int, r) = best_ms(repeat, || {
        intercepts(&labels, &upper, None, &scale, &lines, DEFAULT_MIN_RUN_PX).unwrap()
    });
    let (t_ecd, e) = best_ms(repeat, || ecd(&labels, &upper, None, &scale).unwrap());
    let (t_ecd_cut, _) = best_ms(repeat, || {
        ecd(&labels, &upper, Some(&lower), &scale).unwrap()
    });
    let (t_bond, m) = best_ms(repeat, || {
        bond_metrics(
            &labels,
            &upper,
            &lower,
            None,
            &line,
            &scale,
            DEFAULT_MIN_BRIDGE_NM,
        )
        .unwrap()
    });
    let (t_cut, cut) = best_ms(repeat, || cut_labels_at_line(&labels, &line).unwrap());

    println!(
        "속도 측정: {w} x {h} 영상, 위 pad의 조각 {}개, {repeat}번 가운데 가장 빠른 값",
        e.grains.len()
    );
    println!("  split_mask_at_line        {t_split:8.2} ms");
    println!("  test_lines (64 + 64)      {t_lines:8.2} ms");
    println!("  intercepts (시험선 {}개)  {t_int:8.2} ms", lines.len());
    println!("  ecd (cut 없음)            {t_ecd:8.2} ms");
    println!("  ecd (cut 있음)            {t_ecd_cut:8.2} ms");
    println!("  bond_metrics              {t_bond:8.2} ms");
    println!("  cut_labels_at_line        {t_cut:8.2} ms");
    println!(
        "  (참고) 위 pad 평균 절편 {:.1} nm, 평균 ECD {:.1} nm, BIF {:.3}, GPD {:.3}, 자른 조각 {}개",
        r.mean_nm.unwrap(),
        e.mean_ecd_nm.unwrap(),
        m.bif.unwrap(),
        m.gpd.unwrap(),
        cut.pieces.len()
    );
    // 결과가 말이 되는지만 본다(시간은 판정하지 않는다).
    assert_eq!(lines.len(), 128);
    assert!(r.mean_nm.is_some() && m.gpd.is_some());
    // 같은 입력을 다시 넣으면 비트까지 같은 결과가 나온다.
    assert_eq!(
        r,
        intercepts(&labels, &upper, None, &scale, &lines, DEFAULT_MIN_RUN_PX).unwrap()
    );
    assert_eq!(e, ecd(&labels, &upper, None, &scale).unwrap());
    assert_eq!(
        m,
        bond_metrics(
            &labels,
            &upper,
            &lower,
            None,
            &line,
            &scale,
            DEFAULT_MIN_BRIDGE_NM
        )
        .unwrap()
    );
}
