//! 통합 테스트가 함께 쓰는 도우미.
#![allow(dead_code)]

use pg_img::{Labels, Mask};
use pg_measure::{Dir, TestLine};

/// 글자 그림으로 번호 지도와 영역 마스크를 만든다.
/// `.`은 영역 밖(번호 0), `a`~`z`는 번호 1~26, `A`~`Z`는 번호 27~52다.
/// 모든 줄의 길이가 같아야 한다.
pub fn map_from(rows: &[&str]) -> (Labels, Mask) {
    let h = rows.len();
    let w = rows[0].len();
    let mut labels = Labels::new(w, h);
    let mut region = Mask::new(w, h);
    for (y, row) in rows.iter().enumerate() {
        assert_eq!(row.len(), w, "{y}번째 줄의 길이가 다릅니다");
        for (x, ch) in row.bytes().enumerate() {
            let label = match ch {
                b'.' => 0,
                b'a'..=b'z' => u32::from(ch - b'a') + 1,
                b'A'..=b'Z' => u32::from(ch - b'A') + 27,
                other => panic!("모르는 글자: {}", other as char),
            };
            if label != 0 {
                labels.set(x, y, label);
                region.set(x, y, 1);
            }
        }
    }
    (labels, region)
}

/// 글자의 번호(`a` = 1).
pub fn label_of(ch: char) -> u32 {
    match ch {
        'a'..='z' => ch as u32 - 'a' as u32 + 1,
        'A'..='Z' => ch as u32 - 'A' as u32 + 27,
        _ => panic!("모르는 글자: {ch}"),
    }
}

/// `[x0, x1) x [y0, y1)`만 1인 마스크.
pub fn rect_mask(w: usize, h: usize, x0: usize, y0: usize, x1: usize, y1: usize) -> Mask {
    let mut m = Mask::new(w, h);
    for y in y0..y1 {
        for x in x0..x1 {
            m.set(x, y, 1);
        }
    }
    m
}

/// 가로 시험선.
pub fn h_line(pos: usize, order: usize) -> TestLine {
    TestLine {
        dir: Dir::Horizontal,
        pos,
        order,
    }
}

/// 세로 시험선.
pub fn v_line(pos: usize, order: usize) -> TestLine {
    TestLine {
        dir: Dir::Vertical,
        pos,
        order,
    }
}

/// 시험선 위치만 뽑는다.
pub fn positions(lines: &[TestLine]) -> Vec<usize> {
    lines.iter().map(|l| l.pos).collect()
}

/// 두 실수가 상대 오차 1e-12 안에서 같은지 본다.
#[track_caller]
pub fn assert_close(got: f64, want: f64) {
    let tol = 1e-12 * want.abs().max(f64::MIN_POSITIVE);
    assert!(
        (got - want).abs() <= tol,
        "값이 다릅니다: 얻은 값 {got:?}, 기대 값 {want:?}, 차이 {:e}",
        (got - want).abs()
    );
}

/// `Option<f64>`이 값이 있고 상대 오차 1e-12 안에서 같은지 본다.
#[track_caller]
pub fn assert_some_close(got: Option<f64>, want: f64) {
    match got {
        Some(v) => assert_close(v, want),
        None => panic!("값이 없습니다(기대 값 {want:?})"),
    }
}

/// 두 실수 목록이 길이가 같고 원소마다 상대 오차 1e-12 안에서 같은지 본다.
#[track_caller]
pub fn assert_all_close(got: &[f64], want: &[f64]) {
    assert_eq!(got.len(), want.len(), "길이가 다릅니다: {got:?} / {want:?}");
    for (g, w) in got.iter().zip(want) {
        assert_close(*g, *w);
    }
}

/// 넓이(화소 수)와 화소 넓이(nm^2)로 ECD(nm)를 식 그대로 계산한다: `sqrt(4 x 넓이 / pi)`.
pub fn ecd_of(area_px: f64, px_area_nm2: f64) -> f64 {
    (4.0 * area_px * px_area_nm2 / std::f64::consts::PI).sqrt()
}

/// 테스트용 고정 시드 난수(splitmix64). 같은 시드면 언제나 같은 수열이 나온다.
pub struct Rng(pub u64);

impl Rng {
    /// 다음 64비트 값.
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// `[0, 1)`의 실수.
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// `0..n`의 정수.
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }
}

/// 무작위 씨앗 `seeds`개로 `[x0, x1) x [y0, y1)`을 Voronoi 조각으로 나눈 번호 지도와 영역 마스크.
/// 화소 중심에서 가장 가까운 씨앗의 번호(1부터)를 준다. 거리가 같으면 번호가 작은 쪽이다.
pub fn voronoi_rect(
    w: usize,
    h: usize,
    rect: (usize, usize, usize, usize),
    seeds: usize,
    rng: &mut Rng,
) -> (Labels, Mask) {
    let (x0, y0, x1, y1) = rect;
    let pts: Vec<(f64, f64)> = (0..seeds)
        .map(|_| {
            let sx = x0 as f64 + rng.unit() * (x1 - x0) as f64;
            let sy = y0 as f64 + rng.unit() * (y1 - y0) as f64;
            (sx, sy)
        })
        .collect();
    let mut labels = Labels::new(w, h);
    let mut region = Mask::new(w, h);
    for y in y0..y1 {
        for x in x0..x1 {
            let (cx, cy) = (x as f64 + 0.5, y as f64 + 0.5);
            let mut best = 0usize;
            let mut best_d = f64::INFINITY;
            for (i, &(sx, sy)) in pts.iter().enumerate() {
                let d = (sx - cx) * (sx - cx) + (sy - cy) * (sy - cy);
                if d < best_d {
                    best_d = d;
                    best = i;
                }
            }
            labels.set(x, y, best as u32 + 1);
            region.set(x, y, 1);
        }
    }
    (labels, region)
}
