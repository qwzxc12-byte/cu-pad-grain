//! 접합면 지표(BIF·GPD)의 물리적 참값.
//!
//! 계획서 "접합면 지표"의 BIF는 "양쪽 pad에 걸친 grain"이 차지하는 접합선 길이의 비율이다.
//! 합성 이미지의 답에서 "걸친 grain"은 실제 접합면(`Truth::bond_interface_px`)을 넘은 grain
//! (`GrainRecord::spans_bond`, `Truth::bridges`)이다. 접합면에 물결이 있으면 grain 구조 전체가 접합면 둘레에서
//! 함께 휘므로, 답 번호 지도를 직선 접합선(`Truth::bond_line`)에 그대로 대고 "바로 위아래 번호가 같으면 다리"로
//! 재면 물결 때문에 직선 너머로 1~2행 나온 조각까지 다리로 센다(이 모듈에서는 '직선 기준 답 지도' 값이라 부른다).
//! 이 조각은 걸치지 않은 grain에도, 걸친 grain의 넘김 구간 바깥에도 생긴다.
//!
//! 여기서는 계산을 새로 짜지 않고 분석 흐름과 같은 측정 함수(`pg_pipeline::measure_labels`, 속은
//! `pg_measure::bond_metrics`)를 그대로 쓴다. 다른 점은 넣는 번호 지도뿐이다.
//! 1. 걸치지 않은 grain이 직선 위아래에 모두 화소를 가지면, 직선 아래쪽 화소에 새 번호를 준다.
//!    그러면 그 grain은 직선 위아래 번호가 달라 다리 후보가 되지 않는다. 한쪽 pad 안의 화소 집합은 그대로라
//!    pad별 넓이·ECD는 바뀌지 않는다.
//! 2. (실제 접합면 자료가 있을 때) 걸친 grain도 그 열에서 실제 접합면을 넘지 않았으면(실제 접합면 바로 위와
//!    바로 아래 화소가 둘 다 그 grain이 아니면), 그 열에서 직선과 실제 접합면 사이에 놓인 그 grain의 화소
//!    (물결 때문에 직선 너머로 나온 화소)에 새 번호를 준다(grain마다, 직선의 쪽마다 하나). 그러면 다리는 걸친 grain이
//!    실제 접합면을 넘은 열에서만 생긴다.
//! 3. void(`Truth::void_mask`) 화소는 직선 위쪽과 아래쪽에 각각 따로 새 번호 하나씩을 준다. void는 Cu 마스크
//!    안이므로 겹침 구간(분모)에는 그대로 들어가고, 위아래 번호가 달라 다리로는 세지 않는다
//!    (계획서: "겹침 구간 안의 void는 분모에 넣는다"). 걸친 grain의 깊이와 넓이에서도 void 화소는 빠진다.
//!
//! 나머지 규칙은 모두 같다: 같은 직선 접합선 위에서 재고, 최소 다리 폭(`min_bridge_width_nm`), 절연막과 맞닿은
//! 열은 분모에서 뺌, 깊이는 물리 좌표에서 직선에 수직으로 화소의 먼 쪽 모서리까지, 반대쪽은 그 grain의 넓이가
//! 작은 쪽. GPD의 분모 `D_max`(위아래 pad 평균 ECD 중 큰 값)는 새 번호가 ECD에 섞이지 않게 직선 기준 답 지도로
//! 잰 값을 쓴다. 참값에는 "걸친 grain 최소 깊이"(`Settings::bridge_min_depth_px`)를 적용하지 않는다(언제나 0).
//!
//! 견주어 볼 값으로 1과 3만 적용한 값(grain 단위로만 거른 BIF, [`BondTruth::bif_grain_level`])도 낸다.
//!
//! 쓰는 법:
//!
//! ```no_run
//! use pg_eval::bond_truth::{bond_truth, truth_regions};
//! use pg_pipeline::Settings;
//! use pg_synth::{Case, Layout, Preset, SynthSpec, generate};
//!
//! let spec = SynthSpec::preset(Preset::Normal, Layout::Bonded, Case::Case1, 7, 768, 512);
//! let s = generate(&spec).unwrap();
//! let regions = truth_regions(&s.truth);
//! let bt = bond_truth(&s.truth, &regions, &Settings::default(), None).unwrap().unwrap();
//! println!("BIF 참값 {:?}, 직선 기준 답 지도 {:?}", bt.bif, bt.straight.bif.value);
//! ```

use pg_img::{Labels, Mask};
use pg_measure::{Bridge, StraddleGrain, split_mask_at_line};
use pg_pipeline::{BondLine, BondResult, Regions, Settings, measure_labels};
use pg_synth::Truth;

/// 물리적 참값을 내는 데 필요한 입력(합성 이미지가 아니어도 손으로 만든 지도로 시험할 수 있게 따로 둔다).
#[derive(Debug, Clone, Copy)]
pub struct BondTruthInput<'a> {
    /// 답 번호 지도(접합선으로 자르기 전, 걸친 grain은 한 번호). 영역 안 번호는 1 이상.
    pub labels: &'a Labels,
    /// 분석 영역(전체 Cu와, 있으면 위·아래 pad 마스크).
    pub regions: &'a Regions,
    /// 직선 접합선(화소 가장자리 좌표계).
    pub line: BondLine,
    /// 실제 접합면을 넘은 grain의 번호(순서·중복 상관없음).
    pub spanning: &'a [u32],
    /// void 마스크(선택). 0이 아니면 void.
    pub void_mask: Option<&'a Mask>,
    /// 열마다 실제 접합면의 화소 y(선택, 열 중심에서 잰 값). 있으면 모듈 문서의 2번 규칙을 적용한다.
    pub interface_px: Option<&'a [f64]>,
    /// 화소 폭(nm).
    pub px_w_nm: f64,
    /// 화소 높이(nm). CASE 2의 세로 보정이 들어간 값.
    pub px_h_nm: f64,
}

/// 접합면 지표의 물리적 참값과, 견주어 볼 직선 기준 답 지도 값.
#[derive(Debug, Clone, PartialEq)]
pub struct BondTruth {
    /// BIF 참값 = 다리 폭의 합 / 겹침 길이(0~1). 겹침 구간이 없으면 `None`.
    pub bif: Option<f64>,
    /// GPD 참값 = 걸친 grain 깊이의 평균 / `D_max`. 걸친 grain이 없거나 `D_max`가 없으면 `None`.
    pub gpd: Option<f64>,
    /// BIF 분자(nm).
    pub bridge_length_nm: f64,
    /// BIF 분모(nm).
    pub overlap_length_nm: f64,
    /// 다리 열 수의 합.
    pub bridge_cols: usize,
    /// 겹침 구간의 열 수.
    pub overlap_cols: usize,
    /// 걸친 grain 깊이의 평균(nm).
    pub mean_depth_nm: Option<f64>,
    /// GPD 분모 `D_max`(nm): 직선 기준 답 지도로 잰 위아래 pad 평균 ECD 중 큰 값.
    pub d_max_nm: Option<f64>,
    /// 실제로 쓴 최소 다리 폭(nm).
    pub min_bridge_nm: f64,
    /// 다리 목록(왼쪽부터). 번호는 답 번호 지도의 번호다.
    pub bridges: Vec<Bridge>,
    /// 걸친 grain이지만 폭이 최소 다리 폭보다 좁아 세지 않은 후보.
    pub narrow_candidates: Vec<Bridge>,
    /// 다리가 있는 걸친 grain(번호 오름차순). 깊이는 void 화소와 물결 조각을 뺀 값이다.
    pub straddlers: Vec<StraddleGrain>,
    /// 비교용: 모듈 문서의 1·3번 규칙만 적용한 BIF(걸친 grain이면 넘김 구간 밖 물결 조각도 다리로 센다).
    /// 실제 접합면 자료가 없으면 [`BondTruth::bif`]와 같다.
    pub bif_grain_level: Option<f64>,
    /// 답에서 실제 접합면을 넘은 grain 수.
    pub spanning_grains: usize,
    /// 실제 접합면을 넘었지만 직선 접합선 위에 최소 폭 이상의 다리가 없는 grain(번호 오름차순).
    pub spanning_without_bridge: Vec<u32>,
    /// 직선 기준 답 지도에서는 다리였지만 걸치지 않은 grain이라 뺀 다리(왼쪽부터).
    pub excluded_bridges: Vec<Bridge>,
    /// 직선 기준 답 지도에서 걸친 grain의 다리 열이었지만 그 열에서는 그 grain이 실제 접합면을 넘지 않은 열 수
    /// (넘김 구간 밖 물결 조각, 2번 규칙으로 뺀 열). 실제 접합면 자료가 없으면 `None`.
    pub bulge_cols: Option<usize>,
    /// 겹침 구간 가운데 직선 바로 위나 바로 아래 화소가 void인 열 수(분모에 들어 있다).
    pub void_overlap_cols: usize,
    /// 직선 기준 답 지도에서 걸친 grain의 다리 열이었지만 직선 바로 위나 아래가 void라 다리에서 뺀 열 수.
    pub void_bridge_cols: usize,
    /// 직선 기준 답 지도 값(예전 참값): 답 번호 지도를 그대로 같은 계산에 넣은 결과(걸친 grain 최소 깊이 0).
    pub straight: BondResult,
}

/// 합성 이미지 답의 분석 영역(Cu 마스크와 위·아래 pad 마스크).
pub fn truth_regions(t: &Truth) -> Regions {
    let r = Regions::new(t.cu_mask.clone());
    match (&t.upper_mask, &t.lower_mask) {
        (Some(u), Some(l)) => r.with_parts(u.clone(), l.clone()),
        _ => r,
    }
}

/// 답에서 실제 접합면을 넘은 grain의 번호(`GrainRecord::spans_bond`, 오름차순).
pub fn spanning_labels(t: &Truth) -> Vec<u32> {
    t.grains
        .iter()
        .filter(|g| g.spans_bond)
        .map(|g| g.label)
        .collect()
}

/// `spans_bond` 집합과 넘김 목록(`Truth::bridges`)의 번호 집합이 다른 개수(대칭차). 0이어야 정상이다.
pub fn spanning_mismatch(t: &Truth) -> usize {
    let mut a = spanning_labels(t);
    let mut b: Vec<u32> = t.bridges.iter().map(|r| r.label).collect();
    a.sort_unstable();
    a.dedup();
    b.sort_unstable();
    b.dedup();
    let only_a = a.iter().filter(|l| b.binary_search(l).is_err()).count();
    let only_b = b.iter().filter(|l| a.binary_search(l).is_err()).count();
    only_a + only_b
}

/// 합성 이미지 답으로 접합면 지표의 물리적 참값을 낸다. 접합 쌍이 아니면 `Ok(None)`.
///
/// 받는 것: 답, 분석 영역(보통 [`truth_regions`]), 설정(시험선 수·최소 구간·최소 다리 폭만 쓴다),
/// 비교 묶음의 가장 큰 화소 크기(nm, 없으면 이 이미지의 가로 화소 크기).
/// 오류: 측정이 실패했을 때(한국어 설명 글자).
pub fn bond_truth(
    t: &Truth,
    regions: &Regions,
    settings: &Settings,
    group_max_px_nm: Option<f64>,
) -> Result<Option<BondTruth>, String> {
    let Some(l) = t.bond_line else {
        return Ok(None);
    };
    let spanning = spanning_labels(t);
    let input = BondTruthInput {
        labels: &t.labels,
        regions,
        line: BondLine {
            y0: l.y0,
            slope: l.slope,
        },
        spanning: &spanning,
        void_mask: Some(&t.void_mask),
        interface_px: t.bond_interface_px.as_deref(),
        px_w_nm: t.px_w_nm,
        px_h_nm: t.px_h_nm,
    };
    physical_bond(&input, settings, group_max_px_nm).map(Some)
}

/// 열 `x`에서 실제 접합면 바로 아래 행(화소 중심이 실제 접합면보다 아래인 첫 행, 0 이상 `h` 이하).
fn interface_row(yi: f64, h: usize) -> usize {
    let t = (yi - 0.5).ceil();
    if t.is_nan() || t <= 0.0 {
        0
    } else if t >= h as f64 {
        h
    } else {
        t as usize
    }
}

/// 열 `x`에서 실제 접합면을 넘은 grain: 실제 접합면 바로 위와 바로 아래 화소의 번호가 같으면 그 번호.
fn crossing_at(labels: &Labels, x: usize, row: usize) -> Option<u32> {
    let (w, h) = (labels.w, labels.h);
    if row == 0 || row >= h {
        return None;
    }
    let a = labels.data[(row - 1) * w + x];
    let b = labels.data[row * w + x];
    (a != 0 && a == b).then_some(a)
}

/// 새 번호를 하나씩 내준다.
struct Fresh {
    next: u32,
}

impl Fresh {
    fn take(&mut self) -> Result<u32, String> {
        let v = self.next;
        self.next = v
            .checked_add(1)
            .ok_or_else(|| "새 번호가 너무 많다".to_string())?;
        Ok(v)
    }
}

/// 모듈 문서의 규칙대로 새 번호를 준 지도를 만든다. `column_level`이 거짓이면 2번 규칙을 건너뛴다.
fn relabel(
    labels: &Labels,
    split: &[usize],
    is_spanning: &dyn Fn(u32) -> bool,
    void: Option<&[u8]>,
    interface: Option<&[f64]>,
    table_len: usize,
) -> Result<Labels, String> {
    let (w, h) = (labels.w, labels.h);
    let lab = &labels.data;
    let is_void = |i: usize| void.is_some_and(|v| v[i] != 0);
    let mut has_up = vec![false; table_len];
    let mut has_lo = vec![false; table_len];
    let mut any_void = false;
    for (i, &l) in lab.iter().enumerate() {
        if l == 0 {
            continue;
        }
        if is_void(i) {
            any_void = true;
            continue;
        }
        let (x, y) = (i % w, i / w);
        if y < split[x] {
            has_up[l as usize] = true;
        } else {
            has_lo[l as usize] = true;
        }
    }
    let max_label =
        u32::try_from(table_len.saturating_sub(1)).map_err(|_| "번호가 너무 크다".to_string())?;
    let mut fresh = Fresh {
        next: max_label
            .checked_add(1)
            .ok_or_else(|| "새 번호가 너무 많다".to_string())?,
    };

    // 1) 걸치지 않은 grain: 직선 아래쪽 화소에 새 번호.
    let mut new_lower = vec![0u32; table_len];
    for l in 1..table_len {
        if has_up[l] && has_lo[l] && !is_spanning(l as u32) {
            new_lower[l] = fresh.take()?;
        }
    }
    let mut data = lab.clone();
    for (i, d) in data.iter_mut().enumerate() {
        let l = *d;
        if l == 0 || is_void(i) {
            continue;
        }
        let (x, y) = (i % w, i / w);
        if y >= split[x] && new_lower[l as usize] != 0 {
            *d = new_lower[l as usize];
        }
    }

    // 2) 걸친 grain이 그 열에서 실제 접합면을 넘지 않았으면, 직선과 실제 접합면 사이의 화소에 새 번호.
    if let Some(yi) = interface {
        // (번호, 쪽)마다 하나: 2 x 번호 + (위 0 / 아래 1).
        let mut bulge = vec![0u32; table_len.saturating_mul(2)];
        for x in 0..w {
            let s = split[x];
            let r = interface_row(yi[x], h);
            let cross = crossing_at(labels, x, r);
            for y in s.min(r)..s.max(r) {
                let i = y * w + x;
                let l = lab[i];
                if l == 0 || is_void(i) || !is_spanning(l) || cross == Some(l) {
                    continue;
                }
                let slot = 2 * l as usize + usize::from(y >= s);
                if bulge[slot] == 0 {
                    bulge[slot] = fresh.take()?;
                }
                data[i] = bulge[slot];
            }
        }
    }

    // 3) void: 직선 위쪽과 아래쪽에 하나씩.
    if any_void {
        let (vu, vl) = (fresh.take()?, fresh.take()?);
        for (i, d) in data.iter_mut().enumerate() {
            if lab[i] == 0 || !is_void(i) {
                continue;
            }
            let (x, y) = (i % w, i / w);
            *d = if y < split[x] { vu } else { vl };
        }
    }
    Ok(Labels { w, h, data })
}

/// 모듈 문서의 규칙으로 물리적 참값을 낸다.
///
/// 오류: 크기가 서로 맞지 않을 때, 번호가 화소 수보다 클 때(새 번호를 줄 표를 입력 크기에 비례하게 잡기 위해),
/// 새 번호가 `u32`를 넘을 때, 측정이 실패했을 때.
pub fn physical_bond(
    input: &BondTruthInput<'_>,
    settings: &Settings,
    group_max_px_nm: Option<f64>,
) -> Result<BondTruth, String> {
    let labels = input.labels;
    let (w, h) = (labels.w, labels.h);
    let n = labels.data.len();
    if w == 0 || h == 0 || w.checked_mul(h) != Some(n) {
        return Err("번호 지도의 크기가 올바르지 않다".to_string());
    }
    let same = |m: &Mask| m.w == w && m.h == h && m.data.len() == n;
    if !same(&input.regions.full) {
        return Err("분석 영역과 번호 지도의 크기가 다르다".to_string());
    }
    if let Some(v) = input.void_mask
        && !same(v)
    {
        return Err("void 마스크와 번호 지도의 크기가 다르다".to_string());
    }
    if let Some(f) = input.interface_px
        && f.len() != w
    {
        return Err("실제 접합면 자료의 길이가 영상 폭과 다르다".to_string());
    }
    let line = input.line;
    line.validate()
        .map_err(|e| format!("접합선이 올바르지 않다: {e}"))?;
    let max_label = labels.data.iter().copied().max().unwrap_or(0);
    let table_len = usize::try_from(max_label)
        .ok()
        .and_then(|m| m.checked_add(1))
        .filter(|&m| m <= n.saturating_add(1))
        .ok_or_else(|| "번호가 화소 수보다 크다".to_string())?;

    // 참값에는 걸친 grain 최소 깊이를 쓰지 않는다.
    let s0 = Settings {
        bridge_min_depth_px: 0,
        ..settings.clone()
    };
    let measure = |map: &Labels, what: &str| -> Result<BondResult, String> {
        let m = measure_labels(
            map,
            input.regions,
            Some(&line),
            input.px_w_nm,
            input.px_h_nm,
            &s0,
            group_max_px_nm,
        )
        .map_err(|e| format!("{what} 측정 실패: {e}"))?;
        m.bond
            .ok_or_else(|| format!("{what} 측정에 접합면 결과가 없다"))
    };

    // 직선 기준 답 지도(예전 참값).
    let straight = measure(labels, "직선 기준 답 지도")?;

    let mut spanning: Vec<u32> = input.spanning.to_vec();
    spanning.sort_unstable();
    spanning.dedup();
    let is_spanning = |l: u32| spanning.binary_search(&l).is_ok();
    let split: Vec<usize> = (0..w).map(|x| line.split_row(x, h)).collect();
    let void = input.void_mask.map(|m| m.data.as_slice());

    // 물리적 참값 지도(1·2·3번 규칙)와 비교용 지도(1·3번 규칙).
    let phys_map = relabel(
        labels,
        &split,
        &is_spanning,
        void,
        input.interface_px,
        table_len,
    )?;
    let phys = measure(&phys_map, "물리적 참값 지도")?;
    drop(phys_map);
    let bif_grain_level = if input.interface_px.is_some() {
        let g = relabel(labels, &split, &is_spanning, void, None, table_len)?;
        measure(&g, "grain 단위 비교 지도")?.bif.value
    } else {
        phys.bif.value
    };
    let pm = &phys.metrics;
    let gpd = match (pm.mean_depth_nm, straight.metrics.d_max_nm) {
        (Some(depth), Some(d)) if d > 0.0 => Some(depth / d),
        _ => None,
    };

    // 진단 값.
    let excluded_bridges: Vec<Bridge> = straight
        .metrics
        .bridges
        .iter()
        .filter(|b| !is_spanning(b.label))
        .cloned()
        .collect();
    let spanning_without_bridge: Vec<u32> = spanning
        .iter()
        .copied()
        .filter(|&l| pm.straddlers.iter().all(|s| s.label != l))
        .collect();
    // 직선 기준 답 지도에서 걸친 grain의 다리였던 열: 그 grain의 번호(아니면 0).
    let mut straight_bridge = vec![0u32; w];
    for b in &straight.metrics.bridges {
        if is_spanning(b.label) {
            for c in straight_bridge
                .iter_mut()
                .take(b.x_end.min(w))
                .skip(b.x_start)
            {
                *c = b.label;
            }
        }
    }
    let bulge_cols = input.interface_px.map(|yi| {
        (0..w)
            .filter(|&x| {
                let l = straight_bridge[x];
                l != 0 && crossing_at(labels, x, interface_row(yi[x], h)) != Some(l)
            })
            .count()
    });

    // 분석 흐름과 같은 방법으로 위·아래 pad 마스크를 만든다.
    let full = &input.regions.full;
    let (up, _) = split_mask_at_line(input.regions.upper.as_ref().unwrap_or(full), &line)
        .map_err(|e| format!("위 pad 마스크: {e}"))?;
    let (_, lo) = split_mask_at_line(input.regions.lower.as_ref().unwrap_or(full), &line)
        .map_err(|e| format!("아래 pad 마스크: {e}"))?;
    let (mut void_overlap_cols, mut void_bridge_cols) = (0usize, 0usize);
    if let Some(v) = void {
        for (x, &s) in split.iter().enumerate() {
            if s == 0 || s >= h {
                continue;
            }
            let (a, b) = ((s - 1) * w + x, s * w + x);
            if up.data[a] != 0 && lo.data[b] != 0 && (v[a] != 0 || v[b] != 0) {
                void_overlap_cols += 1;
                if straight_bridge[x] != 0 {
                    void_bridge_cols += 1;
                }
            }
        }
    }

    Ok(BondTruth {
        bif: pm.bif,
        gpd,
        bridge_length_nm: pm.bridge_length_nm,
        overlap_length_nm: pm.overlap_length_nm,
        bridge_cols: pm.bridge_cols,
        overlap_cols: pm.overlap_cols,
        mean_depth_nm: pm.mean_depth_nm,
        d_max_nm: straight.metrics.d_max_nm,
        min_bridge_nm: phys.min_bridge_nm,
        bridges: pm.bridges.clone(),
        narrow_candidates: pm.narrow_candidates.clone(),
        straddlers: pm.straddlers.clone(),
        bif_grain_level,
        spanning_grains: spanning.len(),
        spanning_without_bridge,
        excluded_bridges,
        bulge_cols,
        void_overlap_cols,
        void_bridge_cols,
        straight,
    })
}
