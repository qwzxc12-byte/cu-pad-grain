//! 통합 시험용 합성 자료: 고정 시드 난수, Voronoi 지도, 경계 훼손 도구.
//!
//! 시험 파일마다 따로 컴파일되므로 쓰지 않는 함수가 생길 수 있다.
#![allow(dead_code)]

use pg_img::{Gray8, Image, Labels, Mask};
use pg_segment::boundary_mask;

/// 고정 시드 난수(splitmix64). 같은 시드면 어디서나 같은 수열이 나온다.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// `0..n` 범위의 수(`n`은 1 이상).
    pub fn below(&mut self, n: u32) -> u32 {
        (((self.next_u64() >> 32) * n as u64) >> 32) as u32
    }

    /// `[0, 1)` 범위의 수.
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// 합성 장면 하나.
pub struct Scene {
    /// 참 번호 지도(래스터 순 번호, 영역 밖은 0).
    pub truth: Labels,
    /// 조각 수.
    pub n: u32,
    /// 조각마다 밝기가 고른 영상.
    pub intensity: Gray8,
    /// 조각별 밝기(`values[번호]`, 0번은 영역 밖).
    pub values: Vec<u8>,
    /// 참 경계(오른쪽·아래 이웃과 번호가 다른 화소). OpenCV Canny가 이상적인 계단 경계에서 내는 위치와 같다.
    pub edges: Mask,
    /// 분석 영역.
    pub region: Mask,
}

/// 서로 `min_dist` 이상 떨어진 무작위 점(다트 던지기). `tries`번 던져서 들어가는 만큼 넣는다.
pub fn spaced_sites(
    w: usize,
    h: usize,
    min_dist: f64,
    tries: u32,
    rng: &mut Rng,
) -> Vec<(f64, f64)> {
    let mut sites: Vec<(f64, f64)> = Vec::new();
    for _ in 0..tries {
        let p = (rng.unit() * w as f64, rng.unit() * h as f64);
        let ok = sites.iter().all(|s| {
            let (dx, dy) = (s.0 - p.0, s.1 - p.1);
            dx * dx + dy * dy >= min_dist * min_dist
        });
        if ok {
            sites.push(p);
        }
    }
    sites
}

/// 화소마다 가장 가까운 점의 번호(1부터)를 적은 Voronoi 지도. 점이 수백 개 이하일 때 쓴다.
pub fn voronoi(w: usize, h: usize, sites: &[(f64, f64)]) -> Labels {
    let mut data = vec![0u32; w * h];
    for y in 0..h {
        for x in 0..w {
            let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
            let mut best = (f64::INFINITY, 0u32);
            for (i, s) in sites.iter().enumerate() {
                let d = (s.0 - px) * (s.0 - px) + (s.1 - py) * (s.1 - py);
                if d < best.0 {
                    best = (d, i as u32 + 1);
                }
            }
            data[y * w + x] = best.1;
        }
    }
    Image { w, h, data }
}

/// 격자 칸마다 점 하나를 흔들어 놓고 만든 Voronoi 지도. 조각이 수천 개인 큰 영상용이다.
/// `jitter`는 칸 크기에 대한 흔들림 폭(0~1)이다. 화소마다 둘레 5x5 칸의 점만 견주면 된다.
pub fn voronoi_grid(w: usize, h: usize, cell: usize, jitter: f64, rng: &mut Rng) -> Labels {
    let (gw, gh) = (w.div_ceil(cell), h.div_ceil(cell));
    let mut sites = Vec::with_capacity(gw * gh);
    for gy in 0..gh {
        for gx in 0..gw {
            let jx = 0.5 + jitter * (rng.unit() - 0.5);
            let jy = 0.5 + jitter * (rng.unit() - 0.5);
            sites.push((
                (gx as f64 + jx) * cell as f64,
                (gy as f64 + jy) * cell as f64,
            ));
        }
    }
    let mut data = vec![0u32; w * h];
    for y in 0..h {
        let gy = (y / cell) as i64;
        for x in 0..w {
            let gx = (x / cell) as i64;
            let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
            let mut best = (f64::INFINITY, 0u32);
            for cy in (gy - 2).max(0)..=(gy + 2).min(gh as i64 - 1) {
                for cx in (gx - 2).max(0)..=(gx + 2).min(gw as i64 - 1) {
                    let i = cy as usize * gw + cx as usize;
                    let s = sites[i];
                    let d = (s.0 - px) * (s.0 - px) + (s.1 - py) * (s.1 - py);
                    if d < best.0 {
                        best = (d, i as u32 + 1);
                    }
                }
            }
            data[y * w + x] = best.1;
        }
    }
    Image { w, h, data }
}

/// 번호를 래스터 순서로 다시 매긴다. `(지도, 영역 수)`를 돌려준다. 0은 0으로 남는다.
pub fn relabel_raster(labels: &Labels) -> (Labels, u32) {
    let max = labels.data.iter().copied().max().unwrap_or(0) as usize;
    let mut map = vec![0u32; max + 1];
    let mut next = 0u32;
    let data = labels
        .data
        .iter()
        .map(|&l| {
            if l == 0 {
                return 0;
            }
            if map[l as usize] == 0 {
                next += 1;
                map[l as usize] = next;
            }
            map[l as usize]
        })
        .collect();
    (
        Image {
            w: labels.w,
            h: labels.h,
            data,
        },
        next,
    )
}

/// 번호 지도와 분석 영역으로 장면을 만든다. 조각 밝기는 `lo..=hi`에서 무작위로 고른다.
pub fn scene_from(labels: &Labels, region: &Mask, lo: u8, hi: u8, rng: &mut Rng) -> Scene {
    let masked: Labels = Image {
        w: labels.w,
        h: labels.h,
        data: labels
            .data
            .iter()
            .zip(&region.data)
            .map(|(&l, &r)| if r != 0 { l } else { 0 })
            .collect(),
    };
    let (truth, n) = relabel_raster(&masked);
    let mut values = vec![0u8; n as usize + 1];
    for v in values.iter_mut().skip(1) {
        *v = lo + rng.below((hi - lo) as u32 + 1) as u8;
    }
    let intensity = paint(&truth, &values);
    let edges = boundary_mask(&truth, false).expect("경계 마스크");
    Scene {
        truth,
        n,
        intensity,
        values,
        edges,
        region: region.clone(),
    }
}

/// 조각별 밝기로 영상을 칠한다.
pub fn paint(labels: &Labels, values: &[u8]) -> Gray8 {
    Image {
        w: labels.w,
        h: labels.h,
        data: labels.data.iter().map(|&l| values[l as usize]).collect(),
    }
}

/// 영상 전체가 분석 영역인 Voronoi 장면(점 사이 최소 간격 `min_dist`).
pub fn voronoi_scene(w: usize, h: usize, min_dist: f64, seed: u64) -> Scene {
    let mut rng = Rng::new(seed);
    let sites = spaced_sites(w, h, min_dist, 4000, &mut rng);
    let labels = voronoi(w, h, &sites);
    scene_from(&labels, &Mask::filled(w, h, 1), 40, 220, &mut rng)
}

/// 경계 화소의 `fraction` 이상을 짧은 구간으로 지운다. 지운 비율을 돌려준다.
///
/// 무작위로 고른 경계 화소를 가운데로 한 변 `2r + 1`(r은 1 또는 2)인 창 안의 경계 화소를 모두 지운다.
/// 그러면 길이 3~5 화소쯤의 틈이 생긴다.
pub fn erase_gaps(edges: &Mask, fraction: f64, rng: &mut Rng) -> (Mask, f64) {
    let (w, h) = (edges.w, edges.h);
    let mut out = edges.clone();
    let all: Vec<usize> = (0..w * h).filter(|&i| edges.data[i] != 0).collect();
    let total = all.len();
    let mut erased = 0usize;
    while (erased as f64) < fraction * total as f64 {
        let c = all[rng.below(total as u32) as usize];
        let (cx, cy) = ((c % w) as i64, (c / w) as i64);
        let r = 1 + rng.below(2) as i64;
        for y in (cy - r).max(0)..=(cy + r).min(h as i64 - 1) {
            for x in (cx - r).max(0)..=(cx + r).min(w as i64 - 1) {
                let i = y as usize * w + x as usize;
                if out.data[i] != 0 {
                    out.data[i] = 0;
                    erased += 1;
                }
            }
        }
    }
    (out, erased as f64 / total as f64)
}

/// 가짜 경계 조각을 `count`개 뿌린다. 길이 `min_len..=max_len` 화소의 가로·세로·대각선 선분이다.
pub fn add_fake_edges(edges: &Mask, count: u32, min_len: u32, max_len: u32, rng: &mut Rng) -> Mask {
    let (w, h) = (edges.w as i64, edges.h as i64);
    let mut out = edges.clone();
    let dirs = [(1i64, 0i64), (0, 1), (1, 1), (1, -1)];
    for _ in 0..count {
        let (mut x, mut y) = (rng.below(w as u32) as i64, rng.below(h as u32) as i64);
        let (dx, dy) = dirs[rng.below(4) as usize];
        let len = min_len + rng.below(max_len - min_len + 1);
        for _ in 0..len {
            if x >= 0 && y >= 0 && x < w && y < h {
                out.data[(y * w + x) as usize] = 1;
            }
            x += dx;
            y += dy;
        }
    }
    out
}

/// 두 조각 사이의 경계 화소만 지운 경계 마스크. 다른 조각과의 경계이기도 한 화소는 남긴다.
pub fn erase_boundary_between(scene: &Scene, a: u32, b: u32) -> Mask {
    let (w, h) = (scene.truth.w, scene.truth.h);
    let t = &scene.truth.data;
    let mut out = scene.edges.clone();
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if out.data[i] == 0 {
                continue;
            }
            let right = if x + 1 < w { t[i + 1] } else { t[i] };
            let down = if y + 1 < h { t[i + w] } else { t[i] };
            let pair = |p: u32, q: u32| (p == a && q == b) || (p == b && q == a);
            let only_ab = |q: u32| q == t[i] || pair(t[i], q);
            if (pair(t[i], right) || pair(t[i], down)) && only_ab(right) && only_ab(down) {
                out.data[i] = 0;
            }
        }
    }
    out
}

/// 맞닿은 조각 쌍과 그 공유 경계 길이(4이웃 화소 쌍 수)를 긴 것부터 돌려준다.
pub fn adjacent_pairs(labels: &Labels) -> Vec<((u32, u32), u32)> {
    let (w, h) = (labels.w, labels.h);
    let t = &labels.data;
    let mut pairs: Vec<(u32, u32)> = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            for j in [
                if x + 1 < w { Some(i + 1) } else { None },
                if y + 1 < h { Some(i + w) } else { None },
            ]
            .into_iter()
            .flatten()
            {
                if t[i] != 0 && t[j] != 0 && t[i] != t[j] {
                    pairs.push((t[i].min(t[j]), t[i].max(t[j])));
                }
            }
        }
    }
    pairs.sort_unstable();
    let mut out: Vec<((u32, u32), u32)> = Vec::new();
    for p in pairs {
        match out.last_mut() {
            Some(last) if last.0 == p => last.1 += 1,
            _ => out.push((p, 1)),
        }
    }
    out.sort_by(|x, y| y.1.cmp(&x.1).then(x.0.cmp(&y.0)));
    out
}

/// 번호별 넓이(`areas[번호]`).
pub fn areas(labels: &Labels) -> Vec<u32> {
    let max = labels.data.iter().copied().max().unwrap_or(0) as usize;
    let mut a = vec![0u32; max + 1];
    for &l in &labels.data {
        a[l as usize] += 1;
    }
    a
}
