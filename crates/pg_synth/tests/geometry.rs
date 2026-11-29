//! 기하: pad 폭·높이·옆벽 각·회전·CASE 2 눌림이 설정대로 그려진다.

mod common;

use common::{quiet, spec_with};
use pg_synth::{Case, Layout, PadSide, SynthImage, SynthSpec, WallSide, generate, material};

/// 잡음이 없고 Cu와 절연막이 밝기로 뚜렷이 갈리는 설정(barrier 없음).
fn crisp(f: impl FnOnce(&mut SynthSpec)) -> SynthSpec {
    spec_with(|s| {
        quiet(s);
        s.barrier.enabled = false;
        s.dielectric.brightness = 30.0;
        s.dielectric.bond_line.visible = false;
        s.tone.range = (110.0, 230.0);
        s.tone.min_neighbor_diff_dn = 20.0;
        s.tone.surround_min_diff_dn = 0.0;
        s.bridge.target_bif = 0.0;
        f(s);
    })
}

/// 영상의 한 행에서 밝기가 70보다 큰 화소의 가장 긴 연속 구간 `(시작, 길이)`.
fn bright_run(out: &SynthImage, y: usize) -> (usize, usize) {
    let w = out.gray8.w;
    let row = &out.gray8.data[y * w..(y + 1) * w];
    let (mut best, mut start, mut len) = ((0, 0), 0, 0);
    for (x, &v) in row.iter().enumerate() {
        if v > 70 {
            if len == 0 {
                start = x;
            }
            len += 1;
            if len > best.1 {
                best = (start, len);
            }
        } else {
            len = 0;
        }
    }
    best
}

/// Cu 마스크의 한 행에서 Cu 화소 수.
fn mask_row(out: &SynthImage, y: usize) -> usize {
    let w = out.truth.width;
    out.truth.cu_mask.data[y * w..(y + 1) * w]
        .iter()
        .filter(|&&v| v == 1)
        .count()
}

/// Cu 마스크의 한 열에서 Cu 화소의 `(첫 행, 화소 수)`.
fn mask_col(out: &SynthImage, x: usize) -> (usize, usize) {
    let w = out.truth.width;
    let mut first = usize::MAX;
    let mut n = 0;
    for y in 0..out.truth.scan_height {
        if out.truth.cu_mask.data[y * w + x] == 1 {
            if first == usize::MAX {
                first = y;
            }
            n += 1;
        }
    }
    (first, n)
}

#[test]
fn bond_face_width_matches_spec_within_one_pixel() {
    let spec = crisp(|s| {
        s.upper.width_nm = 2800.0;
        s.lower.width_nm = 3200.0;
        s.misalign_nm = 100.0;
    });
    let out = generate(&spec).unwrap();
    // 접합선은 y = 512.0이다. 바로 위 행이 위 pad의 접합면, 바로 아래 행이 아래 pad의 접합면이다.
    let line = out.truth.bond_line.unwrap();
    assert_eq!((line.y0, line.slope), (512.0, 0.0));
    for (row, width_nm) in [(511usize, 2800.0), (512usize, 3200.0)] {
        let want_px = width_nm / spec.px_nm;
        let (_, image_px) = bright_run(&out, row);
        assert!(
            (image_px as f64 - want_px).abs() <= 1.0,
            "영상 행 {row}: {image_px}px, 기대 {want_px}px"
        );
        let mask_px = mask_row(&out, row);
        assert!(
            (mask_px as f64 - want_px).abs() <= 1.0,
            "마스크 행 {row}: {mask_px}px, 기대 {want_px}px"
        );
    }
    // 위 pad 중심은 아래 pad 중심보다 100 nm = 25픽셀 오른쪽이다.
    let (up_start, up_len) = bright_run(&out, 511);
    let (low_start, low_len) = bright_run(&out, 512);
    let up_centre = up_start as f64 + 0.5 * up_len as f64;
    let low_centre = low_start as f64 + 0.5 * low_len as f64;
    assert!(
        (up_centre - low_centre - 25.0).abs() <= 1.0,
        "{up_centre} - {low_centre}"
    );
    // pad 높이: 800 nm = 200픽셀씩.
    let (first, n) = mask_col(&out, 768);
    assert_eq!((first, n), (312, 400));
}

#[test]
fn sidewall_angle_narrows_the_far_side() {
    let spec = crisp(|s| {
        s.upper.sidewall_deg = 80.0;
        s.lower.sidewall_deg = 90.0;
    });
    let out = generate(&spec).unwrap();
    // 위 pad: 행 312(깊이 199.5픽셀)와 행 511(깊이 0.5픽셀)의 폭 차이에서 옆벽 기울기를 구한다.
    let near = bright_run(&out, 511).1 as f64;
    let far = bright_run(&out, 312).1 as f64;
    let cot = (near - far) / (2.0 * 199.0);
    let want = 1.0 / (80.0f64).to_radians().tan();
    assert!((cot - want).abs() < 0.008, "cot {cot}, 기대 {want}");
    // 먼 쪽 면의 폭: 3000 - 2 * 798 * cot(80도) nm.
    let want_far = (3000.0 - 2.0 * 798.0 * want) / 4.0;
    assert!(
        (far - want_far).abs() <= 1.0,
        "먼 쪽 폭 {far}px, 기대 {want_far}px"
    );
    // 아래 pad는 수직 벽이라 어느 행에서나 폭이 같다.
    for row in [512usize, 600, 711] {
        assert_eq!(bright_run(&out, row).1, 750, "행 {row}");
        assert_eq!(mask_row(&out, row), 750, "행 {row}");
    }
    // 옆벽 선분의 기울기도 같다.
    for s in &out.truth.sidewalls {
        let run = (s.far.0 - s.near.0).abs();
        let rise = (s.far.1 - s.near.1).abs();
        let want = if s.pad == PadSide::Upper { want } else { 0.0 };
        assert!((run / rise - want).abs() < 1e-9);
        assert!((rise - 200.0).abs() < 1e-9);
    }
}

#[test]
fn sidewall_segments_follow_the_mask_edge() {
    let spec = spec_with(|s| {
        s.upper.sidewall_deg = 82.0;
        s.lower.sidewall_deg = 86.0;
        s.misalign_nm = -150.0;
        s.rotation_deg = 0.8;
        s.case = Case::Case2;
    });
    let out = generate(&spec).unwrap();
    let t = &out.truth;
    let w = t.width;
    for s in &t.sidewalls {
        let inward = if s.side == WallSide::Left { 1.0 } else { -1.0 };
        for k in 1..20 {
            let f = k as f64 / 20.0;
            let x = s.near.0 + (s.far.0 - s.near.0) * f;
            let y = s.near.1 + (s.far.1 - s.near.1) * f;
            let inside = ((x + inward).floor() as usize, y.floor() as usize);
            let outside = ((x - inward).floor() as usize, y.floor() as usize);
            assert_eq!(
                t.cu_mask.data[inside.1 * w + inside.0],
                1,
                "{:?} {:?} 안쪽 {inside:?}",
                s.pad,
                s.side
            );
            assert_eq!(
                t.cu_mask.data[outside.1 * w + outside.0],
                0,
                "{:?} {:?} 바깥쪽 {outside:?}",
                s.pad,
                s.side
            );
            // 옆벽 바로 밖은 barrier다.
            assert_eq!(t.barrier_mask.data[outside.1 * w + outside.0], 1);
        }
    }
}

#[test]
fn rotation_tilts_the_structure() {
    for &deg in &[1.5f64, -2.0] {
        let spec = crisp(|s| {
            s.rotation_deg = deg;
            s.dielectric.bond_line.visible = true;
            s.dielectric.bond_line.delta_dn = -20.0;
            s.dielectric.bond_line.thickness_nm = 8.0;
        });
        let out = generate(&spec).unwrap();
        let slope = deg.to_radians().tan();
        let line = out.truth.bond_line.unwrap();
        assert!((line.slope - slope).abs() < 1e-12);
        // 구조 중심(768, 512)은 그대로다.
        assert!((line.y_at(768.0) - 512.0).abs() < 1e-9);
        // 위 pad의 먼 쪽 면: 가운데에서 좌우 250픽셀 떨어진 두 열의 첫 Cu 행이 기울기만큼 다르다.
        let (y_left, _) = mask_col(&out, 518);
        let (y_right, _) = mask_col(&out, 1018);
        let measured = (y_right as f64 - y_left as f64) / 500.0;
        assert!(
            (measured - slope).abs() < 0.0045,
            "{deg}도: 기울기 {measured}, 기대 {slope}"
        );
        // 절연막 접합선(어두운 선)이 답의 직선 위에 있다.
        let w = out.gray8.w;
        for &x in &[60usize, 250, 1300, 1480] {
            let want = line.y_at(x as f64 + 0.5);
            let mut darkest = (255u8, 0usize);
            for y in 440..584 {
                let v = out.gray8.data[y * w + x];
                if v < darkest.0 {
                    darkest = (v, y);
                }
            }
            assert!(
                darkest.0 < 22,
                "x={x}: 접합선이 보이지 않는다({})",
                darkest.0
            );
            assert!(
                (darkest.1 as f64 + 0.5 - want).abs() <= 1.5,
                "x={x}: 접합선 행 {}, 기대 {want}",
                darkest.1
            );
        }
    }
}

#[test]
fn case2_squashes_height_by_sin_52() {
    let make = |case: Case| {
        crisp(|s| {
            s.case = case;
            s.grain.twin_fraction = 0.0;
            s.upper.sidewall_deg = 84.0;
        })
    };
    let one = generate(&make(Case::Case1)).unwrap();
    let two = generate(&make(Case::Case2)).unwrap();
    let k = (52.0f64).to_radians().sin();
    assert_eq!(two.truth.px_w_nm, 4.0);
    assert!((two.truth.px_h_nm - 4.0 / k).abs() < 1e-9);
    assert_eq!(one.truth.px_h_nm, 4.0);
    // 가운데 열의 Cu 높이(위아래 pad 합쳐 1600 nm).
    let (_, h1) = mask_col(&one, 768);
    let (_, h2) = mask_col(&two, 768);
    assert_eq!(h1, 400);
    assert!((h2 as f64 - 400.0 * k).abs() <= 1.0, "CASE 2 높이 {h2}px");
    // 가로는 같다(접합면 바로 위·아래 행).
    for (r1, r2) in [(511usize, 511usize), (512, 512)] {
        let w1 = bright_run(&one, r1).1 as i64;
        let w2 = bright_run(&two, r2).1 as i64;
        assert!(
            (w1 - w2).abs() <= 1,
            "행 {r1}: CASE 1 {w1}px, CASE 2 {w2}px"
        );
        assert!((w1 - 750).abs() <= 1);
    }
    // 같은 물리 자리의 grain은 같은 부모 조각이다(세로만 눌렸다).
    assert_eq!(one.truth.grains.len(), two.truth.grains.len());
    let w = one.truth.width;
    let mut checked = 0;
    let mut same = 0;
    for y2 in (360..664).step_by(7) {
        for x in (400..1136).step_by(11) {
            let l2 = two.truth.labels.data[y2 * w + x];
            if l2 == 0 {
                continue;
            }
            let y1 = 512.0 + (y2 as f64 + 0.5 - 512.0) / k;
            let l1 = one.truth.labels.data[y1.floor() as usize * w + x];
            if l1 == 0 {
                continue;
            }
            checked += 1;
            if one.truth.grains[l1 as usize - 1].parent == two.truth.grains[l2 as usize - 1].parent
            {
                same += 1;
            }
        }
    }
    assert!(checked > 1500);
    assert!(same as f64 >= 0.97 * checked as f64, "{same}/{checked}");
}

#[test]
fn centre_fraction_moves_the_structure() {
    let spec = crisp(|s| {
        s.center_frac = (0.3, 0.7);
        s.width = 1200;
        s.height = 900;
        s.px_nm = 6.0;
    });
    let out = generate(&spec).unwrap();
    let t = &out.truth;
    let (mut x0, mut x1, mut y0, mut y1) = (usize::MAX, 0, usize::MAX, 0);
    for y in 0..t.scan_height {
        for x in 0..t.width {
            if t.cu_mask.data[y * t.width + x] == 1 {
                x0 = x0.min(x);
                x1 = x1.max(x + 1);
                y0 = y0.min(y);
                y1 = y1.max(y + 1);
            }
        }
    }
    let cx = 0.5 * (x0 + x1) as f64;
    let cy = 0.5 * (y0 + y1) as f64;
    assert!((cx - 0.3 * 1200.0).abs() <= 1.0, "중심 x {cx}");
    assert!((cy - 0.7 * 900.0).abs() <= 1.0, "중심 y {cy}");
    assert!(((x1 - x0) as f64 - 3000.0 / 6.0).abs() <= 1.0);
    assert!(((y1 - y0) as f64 - 1600.0 / 6.0).abs() <= 1.0);
}

#[test]
fn single_pad_layout() {
    let spec = crisp(|s| {
        s.layout = Layout::Single;
        s.single.width_nm = 2400.0;
        s.single.height_nm = 600.0;
        s.single.sidewall_deg = 85.0;
        s.protective.thickness_nm = 400.0;
        s.protective.brightness = 160.0;
        s.protective.above_brightness = 10.0;
        s.center_frac = (0.5, 0.5);
    });
    let out = generate(&spec).unwrap();
    let t = &out.truth;
    let w = t.width;
    let line = t.surface_line.unwrap();
    // pad 높이 600 nm = 150픽셀이 영상 가운데(512)에 오므로 윗면은 y = 437이다.
    assert!((line.y0 - 437.0).abs() < 1e-9 && line.slope == 0.0);
    let (first, n) = mask_col(&out, 768);
    assert_eq!((first, n), (437, 150));
    // 윗면 폭 2400 nm = 600픽셀.
    assert!((mask_row(&out, 437) as i64 - 600).abs() <= 1);
    // 윗면 바로 위는 영상 전체 폭이 보호층이고, 보호층 두께는 400 nm = 100픽셀이다.
    assert!(
        t.material.data[436 * w..437 * w]
            .iter()
            .all(|&m| m == material::PROTECTIVE)
    );
    let prot_rows = (0..t.scan_height)
        .filter(|&y| t.material.data[y * w + 5] == material::PROTECTIVE)
        .count();
    assert!((prot_rows as i64 - 100).abs() <= 1, "보호층 {prot_rows}행");
    assert!(t.material.data[..w].iter().all(|&m| m == material::ABOVE));
    // 무늬를 껐으므로 보호층과 그 위 배경은 설정한 밝기 그대로다.
    assert_eq!(out.gray8.data[400 * w + 100], 160);
    assert_eq!(out.gray8.data[100 * w + 100], 10);
    assert_eq!(out.gray8.data[700 * w + 100], 30);
    // 접합 쌍에만 있는 것은 없다.
    assert!(t.bond_line.is_none() && t.upper_mask.is_none() && t.bridges.is_empty());
}

#[test]
fn barrier_wraps_sidewalls_and_far_side_only() {
    let spec = spec_with(|s| {
        quiet(s);
        s.barrier.thickness_nm = 24.0;
        s.barrier.brightness = 240.0;
        s.misalign_nm = 400.0;
        s.bridge.target_bif = 0.0;
    });
    let out = generate(&spec).unwrap();
    let t = &out.truth;
    let w = t.width;
    // 옆벽: 가운데 높이 행에서 Cu 양옆의 barrier 폭은 24 / sin(85도) nm = 6.02픽셀.
    for row in [400usize, 620] {
        let r = &t.barrier_mask.data[row * w..(row + 1) * w];
        let n = r.iter().filter(|&&v| v == 1).count();
        assert!((12..=14).contains(&n), "행 {row}: barrier {n}화소");
    }
    // 먼 쪽 면: 가운데 열에서 위아래 6픽셀씩.
    let col: usize = (0..t.scan_height)
        .filter(|&y| t.barrier_mask.data[y * w + 768] == 1)
        .count();
    assert_eq!(col, 12);
    // 어긋난 구간(Cu가 반대쪽 절연막과 맞닿는 접합면)에는 barrier가 없다.
    // 위 pad는 오른쪽으로 50픽셀, 아래 pad는 왼쪽으로 50픽셀 나와 있다.
    let x_right = 768 + 375 + 25; // 위 pad만 있는 구간의 가운데
    assert_eq!(t.cu_mask.data[511 * w + x_right], 1);
    assert_eq!(t.material.data[512 * w + x_right], material::DIELECTRIC);
    let x_left = 768 - 375 - 25;
    assert_eq!(t.cu_mask.data[512 * w + x_left], 1);
    assert_eq!(t.material.data[511 * w + x_left], material::DIELECTRIC);
    // barrier 안쪽 화소는 설정한 밝기다.
    let mut seen = 0;
    for y in 1..t.scan_height - 1 {
        for x in 1..w - 1 {
            let all = (y - 1..=y + 1)
                .all(|yy| (x - 1..=x + 1).all(|xx| t.barrier_mask.data[yy * w + xx] == 1));
            if all {
                assert_eq!(out.gray8.data[y * w + x], 240);
                seen += 1;
            }
        }
    }
    assert!(seen > 1000);
    // barrier를 끄면 마스크가 비고 Cu 마스크는 그대로다.
    let mut off = spec.clone();
    off.barrier.enabled = false;
    let bare = generate(&off).unwrap();
    assert!(bare.truth.barrier_mask.data.iter().all(|&v| v == 0));
    assert_eq!(bare.truth.cu_mask.data, t.cu_mask.data);
}
