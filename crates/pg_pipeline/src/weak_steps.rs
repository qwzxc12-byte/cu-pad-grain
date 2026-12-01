//! ROI 안에서 반복 관측한 약한 밝기 단차에만 8비트 출력 범위를 더 배정한다.

use pg_img::{Gray8, Mask};

#[derive(Clone, Copy)]
struct Block {
    mean: f32,
    variance: f32,
}

// 3×3 화소 전체가 ROI에 들어오는 블록만 표본으로 쓴다.
fn block(image: &Gray8, roi: &Mask, x: usize, y: usize) -> Option<Block> {
    let mut sum = 0u32;
    let mut squares = 0u32;
    for row in y..y + 3 {
        if roi.row(row)[x..x + 3].contains(&0) {
            return None;
        }
        for &pixel in &image.row(row)[x..x + 3] {
            let value = u32::from(pixel);
            sum += value;
            squares += value * value;
        }
    }
    Some(Block {
        mean: sum as f32 / 9.0,
        variance: (9 * squares - sum * sum) as f32 / 81.0,
    })
}

#[derive(Clone, Copy, Default)]
struct Votes {
    count: usize,
    gap_sum: f64,
}

fn collect_votes(line: [Option<Block>; 4], bins: &mut [Votes; 256]) {
    let [Some(outer_a), Some(a), Some(b), Some(outer_b)] = line else {
        return;
    };
    let gap = (a.mean - b.mean).abs();
    // 양쪽 안에서도 밝기가 계속 변하는 경사면과 불균일한 블록은 제외한다.
    let drift = (a.mean - outer_a.mean).abs().max((b.mean - outer_b.mean).abs());
    if !(2.0..=16.0).contains(&gap)
        || 3.0 * drift > gap
        || 4.0 * a.variance.max(b.variance) > gap * gap
    {
        return;
    }
    let midpoint = ((a.mean + b.mean) * 0.5).round() as usize;
    bins[midpoint].count += 1;
    bins[midpoint].gap_sum += f64::from(gap);
}

fn tone_curve(votes: &[Votes; 256]) -> [u8; 256] {
    let mut candidates = Vec::new();
    for (level, bin) in votes.iter().enumerate() {
        if bin.count == 0 {
            continue;
        }
        let nearby = &votes[level.saturating_sub(1)..=(level + 1).min(255)];
        let count: usize = nearby.iter().map(|v| v.count).sum();
        if count >= 3 {
            let gap = nearby.iter().map(|v| v.gap_sum).sum::<f64>() / count as f64;
            candidates.push((level, count, gap));
        }
    }
    candidates.sort_by_key(|&(level, count, _)| (std::cmp::Reverse(count), level));

    let mut lut = std::array::from_fn(|i| i as u8);
    let mut occupied = [false; 256];
    for (level, _, gap) in candidates {
        let middle = level as f64;
        let half_gap = gap / 2.0;
        let boost = gap.min(8.0);
        let radius = half_gap + 2.0 * boost;
        let first = (middle - radius).floor().max(0.0) as usize;
        let last = (middle + radius).ceil().min(255.0) as usize;
        if occupied[first..=last].contains(&true) {
            continue;
        }
        occupied[first..=last].fill(true);
        // 양쪽 평균 사이에서는 명암 기울기를 키우고 바깥에서는 원래 값으로 완만하게 복귀한다.
        // 양끝 어깨의 기울기는 1/2이고 구간끼리 겹치지 않아 밝기 순서가 뒤집히지 않는다.
        for (offset, mapped) in lut[first..=last].iter_mut().enumerate() {
            let input = (first + offset) as f64;
            let distance = (input - middle).abs();
            let weight = (distance / half_gap)
                .min((radius - distance) / (radius - half_gap))
                .max(0.0);
            let change = (input - middle).signum() * boost * weight;
            *mapped = (input + change).round().clamp(0.0, 255.0) as u8;
        }
    }
    lut
}

/// 크기를 확인한 CLAHE 영상과 ROI를 받는다. 변환표 하나를 써서 같은 밝기는 어디서나 같은 값으로 옮긴다.
pub(crate) fn enhance(image: &mut Gray8, roi: &Mask) {
    let cols = image.w / 3;
    let rows = image.h / 3;
    if cols == 0 || rows == 0 {
        return;
    }
    // 네 블록 길이의 단면만 쓰므로 영상 폭에 비례하는 네 줄만 보관한다.
    let mut recent: [Vec<Option<Block>>; 4] = std::array::from_fn(|_| Vec::with_capacity(cols));
    let mut votes = [Votes::default(); 256];
    for y in 0..rows {
        recent.rotate_left(1);
        recent[3].clear();
        for x in 0..cols {
            recent[3].push(block(image, roi, 3 * x, 3 * y));
        }
        let [a, b, c, d] = &recent;
        for w in d.windows(4) {
            collect_votes([w[0], w[1], w[2], w[3]], &mut votes);
        }
        if y < 3 {
            continue;
        }
        for x in 0..cols {
            collect_votes([a[x], b[x], c[x], d[x]], &mut votes);
        }
        for x in 0..cols.saturating_sub(3) {
            collect_votes([a[x], b[x + 1], c[x + 2], d[x + 3]], &mut votes);
            collect_votes([a[x + 3], b[x + 2], c[x + 1], d[x]], &mut votes);
        }
    }
    let lut = tone_curve(&votes);
    for pixel in &mut image.data {
        *pixel = lut[usize::from(*pixel)];
    }
}
