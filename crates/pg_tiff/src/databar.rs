//! 화소만 보고 데이터 바(영상 아래에 붙은 장비 정보 띠)를 추정한다.
//!
//! FEI 데이터 바는 영상 아래에 붙은 띠다. 거의 검은(또는 균일한) 바탕에 밝은 글자와 로고가 있고,
//! 위쪽 경계는 영상 폭 전체를 가로지르는 뚜렷한 가로선이다. 이 모듈은 아래에서 위로 행 통계를 보며
//! 그런 띠를 찾는다. 장비 정보로 본 높이는 [`crate::fei::metadata_databar`]가 따로 준다.
//!
//! 판단 기준(모두 만족해야 한다):
//! 1. 맨 아래 행들의 바탕 밝기(최빈값)가 그 행들의 절반 이상을 차지한다.
//! 2. 띠 안의 행은 "바탕 아니면 글자"다: 바탕과 거의 같은 화소가 절반 이상이고, 바탕도 글자(바탕과 크게 다른
//!    밝기)도 아닌 중간 밝기 화소가 10% 이하다. 잡음이 있는 실제 영상의 행은 이 조건을 만족하지 못한다.
//! 3. 띠 위쪽 경계가 한 행에서 갈린다: 경계 아래는 90% 이상이 띠 같은 행이고, 바로 위 행들은 25% 이하다.
//! 4. 띠 높이는 영상 높이의 2~25%다.
//! 5. 띠 안에 글자처럼 잘게 끊어진 밝은 획이 있다(글자 화소 0.2~45%, 글자가 있는 행의 평균 끊김 6회 이상).
//!    어둡고 고른 절연막이나 포화된 바탕만 있는 영상을 띠로 잡지 않기 위한 조건이다.
//!
//! 위 조건으로 띠를 찾은 뒤, 경계 바로 위 1~2행이 폭 전체가 거의 한 값(최빈값 ± 2가 99% 이상)이고 그 위 영상
//! 행과 평균 밝기가 32 이상 다르면 그 행도 띠에 넣는다. 실제 FEI 데이터 바(Helios 600i·660 공개 TIFF)는 맨
//! 윗줄(ResolutionY 행)이 밝기 252인 구분선이고 장비 정보의 DatabarHeight에 그 행이 들어 있기 때문이다.
//!
//! 같은 입력에는 늘 같은 결과가 나온다.

use crate::decode::Gray8;

/// 인정하는 띠 높이의 최소 비율(영상 높이의 2%).
pub const DATABAR_MIN_PERCENT: usize = 2;
/// 인정하는 띠 높이의 최대 비율(영상 높이의 25%).
pub const DATABAR_MAX_PERCENT: usize = 25;

/// 이보다 작은 영상은 보지 않는다.
const MIN_SIDE: usize = 32;
/// 띠로 인정하는 최소 행 수.
const MIN_BAR_ROWS: usize = 4;
/// 바탕으로 보는 밝기 차이(이하).
const BACKGROUND_TOLERANCE: i32 = 2;
/// 글자로 보는 밝기 차이(이상).
const INK_DIFFERENCE: i32 = 64;
/// 경계 위쪽에서 견주는 최대 행 수.
const ABOVE_ROWS_MAX: usize = 32;

/// 데이터 바 추정 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct DatabarEstimate {
    /// 띠가 시작하는 행(0부터). 이 행부터 마지막 행까지가 띠다.
    pub top_row: usize,
    /// 띠 높이(행 수). `top_row + height`는 영상 높이와 같다.
    pub height: usize,
    /// 확신 정도(0~1). 경계가 뚜렷하고 바탕이 균일하며 글자 같은 획이 많을수록 높다.
    pub confidence: f64,
    /// 설명(한국어).
    pub note: String,
}

#[derive(Clone, Copy, Default)]
struct RowStat {
    /// 바탕과 거의 같은 화소 수.
    background: usize,
    /// 바탕과 정확히 같은 화소 수.
    exact: usize,
    /// 글자(바탕과 크게 다른) 화소 수.
    ink: usize,
    /// 글자와 글자 아닌 화소가 바뀌는 횟수.
    transitions: usize,
    /// 띠 같은 행인지.
    bar_like: bool,
}

fn row_stat(row: &[u8], background: i32) -> RowStat {
    let mut stat = RowStat::default();
    let mut previous_ink = false;
    for &v in row {
        let difference = (i32::from(v) - background).abs();
        if difference <= BACKGROUND_TOLERANCE {
            stat.background += 1;
        }
        if difference == 0 {
            stat.exact += 1;
        }
        let ink = difference >= INK_DIFFERENCE;
        if ink {
            stat.ink += 1;
        }
        if ink != previous_ink {
            stat.transitions += 1;
        }
        previous_ink = ink;
    }
    let width = row.len();
    stat.bar_like = stat.background * 2 >= width && (stat.background + stat.ink) * 10 >= width * 9;
    stat
}

/// 8비트 회색 영상 아래쪽에서 데이터 바를 찾는다. 못 찾으면 `None`.
pub fn estimate_databar(image: &Gray8) -> Option<DatabarEstimate> {
    let (width, height) = (image.width, image.height);
    if width < MIN_SIDE || height < MIN_SIDE {
        return None;
    }
    let pixels = image.data.get(..width.checked_mul(height)?)?;
    let min_rows = (height * DATABAR_MIN_PERCENT)
        .div_ceil(100)
        .max(MIN_BAR_ROWS);
    let max_rows = height * DATABAR_MAX_PERCENT / 100;
    if max_rows < min_rows {
        return None;
    }

    // 1) 바탕 밝기: 맨 아래 min_rows행의 최빈값(같은 횟수면 어두운 쪽).
    let mut histogram = [0_usize; 256];
    for &v in &pixels[(height - min_rows) * width..] {
        histogram[usize::from(v)] += 1;
    }
    let background = histogram
        .iter()
        .enumerate()
        .max_by_key(|&(value, &count)| (count, std::cmp::Reverse(value)))
        .map(|(value, _)| value as i32)?;

    // 2) 아래쪽 행들의 통계. 후보 띠의 최대 높이에 경계 위쪽 비교용 행을 더한 만큼만 본다.
    let first_row = height.saturating_sub(max_rows + ABOVE_ROWS_MAX);
    let stats: Vec<RowStat> = (first_row..height)
        .map(|y| row_stat(&pixels[y * width..(y + 1) * width], background))
        .collect();
    let stat = |y: usize| &stats[y - first_row];
    // 맨 아래 행들이 띠 같지 않으면 더 볼 것이 없다.
    let bottom_like = (height - min_rows..height)
        .filter(|&y| stat(y).bar_like)
        .count();
    if bottom_like * 10 < min_rows * 9 {
        return None;
    }
    // bar_like의 누적 합: prefix[i] = stats[..i] 가운데 띠 같은 행 수.
    let mut prefix = Vec::with_capacity(stats.len() + 1);
    prefix.push(0_usize);
    for s in &stats {
        prefix.push(prefix[prefix.len() - 1] + usize::from(s.bar_like));
    }
    let like_between = |from: usize, to: usize| prefix[to - first_row] - prefix[from - first_row];

    // 3) 위쪽 경계 찾기: 경계 아래와 위의 "띠 같은 행" 비율 차이가 가장 큰 행.
    let mut best: Option<(f64, usize, f64, f64)> = None;
    for rows in min_rows..=max_rows {
        let top = height - rows;
        if top == 0 || top <= first_row || !stat(top).bar_like || stat(top - 1).bar_like {
            continue;
        }
        let above_rows = (rows / 2).clamp(4, ABOVE_ROWS_MAX).min(top - first_row);
        let inside = like_between(top, height) as f64 / rows as f64;
        let above = like_between(top - above_rows, top) as f64 / above_rows as f64;
        let score = inside - above;
        // 점수가 같으면 먼저 찾은(낮은) 띠를 유지한다.
        if best.is_none_or(|(best_score, ..)| score > best_score) {
            best = Some((score, top, inside, above));
        }
    }
    let (_, top, inside, above) = best?;
    if inside < 0.9 || above > 0.25 {
        return None;
    }
    let rows = height - top;

    // 4) 글자 같은 획이 있는지.
    let band = &stats[top - first_row..];
    let band_pixels = rows * width;
    let ink: usize = band.iter().map(|s| s.ink).sum();
    if ink * 1000 < band_pixels * 2 || ink * 100 > band_pixels * 45 {
        return None;
    }
    let ink_rows: Vec<&RowStat> = band.iter().filter(|s| s.ink > 0).collect();
    if ink_rows.len() < 2 {
        return None;
    }
    let transitions: usize = ink_rows.iter().map(|s| s.transitions).sum();
    let mean_transitions = transitions as f64 / ink_rows.len() as f64;
    if mean_transitions < 6.0 {
        return None;
    }

    // 5) 확신 정도: 경계의 뚜렷함 50%, 바탕의 균일함 30%, 글자다움 20%.
    let background_pixels: usize = band.iter().map(|s| s.background).sum();
    let exact_pixels: usize = band.iter().map(|s| s.exact).sum();
    let uniform = if background_pixels == 0 {
        0.0
    } else {
        exact_pixels as f64 / background_pixels as f64
    };
    let text_like = (mean_transitions / 20.0).min(1.0);
    let confidence = (0.5 * (inside - above) + 0.3 * uniform + 0.2 * text_like).clamp(0.0, 1.0);
    let confidence = (confidence * 1000.0).round() / 1000.0;

    // 6) 띠 맨 윗줄의 구분선: 실제 FEI 데이터 바는 ResolutionY 행이 폭 전체가 한 값(252)인 밝은 줄이다.
    //    그 줄은 바탕과 달라 위의 경계 찾기에서 빠지므로, 경계 바로 위 1~2행이 거의 한 값이고 그 위 영상 행과
    //    크게 다르면 띠에 넣는다.
    let separator = separator_rows(pixels, width, top, first_row)
        .filter(|&(lines, _)| rows + lines <= max_rows);
    let (top, rows) = match separator {
        Some((lines, _)) => (top - lines, rows + lines),
        None => (top, rows),
    };
    let separator_note = match separator {
        Some((lines, value)) => {
            format!(" 맨 위 {lines}행은 폭 전체가 밝기 {value}인 구분선이라 띠에 넣었습니다.")
        }
        None => String::new(),
    };
    let percent = rows as f64 * 100.0 / height as f64;
    Some(DatabarEstimate {
        top_row: top,
        height: rows,
        confidence,
        note: format!(
            "아래 {rows}행(영상 높이의 {percent:.1}%)이 균일한 바탕(밝기 {background})에 글자 같은 획이 있는 띠로 보입니다. 띠는 {top}행에서 시작합니다(0부터 셈).{separator_note}"
        ),
    })
}

/// 구분선으로 보는 최대 행 수.
const SEPARATOR_MAX_ROWS: usize = 2;
/// 구분선 행에서 최빈값(± [`BACKGROUND_TOLERANCE`])이 차지해야 하는 최소 비율(천분율).
const SEPARATOR_MODE_PER_MILLE: usize = 990;
/// 구분선과 그 위 영상 행의 평균 밝기 차이가 이 값 이상이어야 "크게 다르다"고 본다.
const SEPARATOR_MIN_DIFFERENCE: f64 = 32.0;

/// 행이 거의 한 값이면 그 값(최빈값, 같은 횟수면 어두운 쪽)을 돌려준다.
fn uniform_value(row: &[u8]) -> Option<u8> {
    let mut histogram = [0_usize; 256];
    for &v in row {
        histogram[usize::from(v)] += 1;
    }
    let mode = histogram
        .iter()
        .enumerate()
        .max_by_key(|&(value, &count)| (count, std::cmp::Reverse(value)))
        .map(|(value, _)| value)?;
    let low = mode.saturating_sub(BACKGROUND_TOLERANCE as usize);
    let high = (mode + BACKGROUND_TOLERANCE as usize).min(255);
    let near: usize = histogram[low..=high].iter().sum();
    (near * 1000 >= row.len() * SEPARATOR_MODE_PER_MILLE).then_some(mode as u8)
}

/// 행의 화소와 `value`의 평균 밝기 차이.
fn mean_difference(row: &[u8], value: u8) -> f64 {
    if row.is_empty() {
        return 0.0;
    }
    let total: u64 = row.iter().map(|&v| u64::from(v.abs_diff(value))).sum();
    total as f64 / row.len() as f64
}

/// 띠의 위쪽 경계(`top`) 바로 위에 있는 구분선 행 수와 그 밝기. 없으면 `None`.
///
/// 경계 바로 위로 거의 한 값인 행이 1~2행 이어지고, 그 위 행(영상)이 그 값과 평균
/// [`SEPARATOR_MIN_DIFFERENCE`] 이상 다를 때만 구분선으로 본다. 고른 행이 3행 이상 이어지면 영상의 일부
/// (포화된 곳 등)로 보고 넣지 않는다.
fn separator_rows(
    pixels: &[u8],
    width: usize,
    top: usize,
    first_row: usize,
) -> Option<(usize, u8)> {
    let row = |y: usize| pixels.get(y * width..(y + 1) * width);
    let mut run = 0_usize;
    let mut value = 0_u8;
    // 고른 행이 몇 행 이어지는지 SEPARATOR_MAX_ROWS + 1행까지 센다.
    while run <= SEPARATOR_MAX_ROWS {
        let y = top.checked_sub(run + 1).filter(|&y| y > first_row)?;
        match uniform_value(row(y)?) {
            Some(v) if run == 0 || v.abs_diff(value) <= BACKGROUND_TOLERANCE as u8 => {
                value = if run == 0 { v } else { value };
                run += 1;
            }
            _ => break,
        }
    }
    if run == 0 || run > SEPARATOR_MAX_ROWS {
        return None;
    }
    let above = row(top - run - 1)?;
    (mean_difference(above, value) >= SEPARATOR_MIN_DIFFERENCE).then_some((run, value))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::SplitMix64;

    /// 잡음이 있는 영상(밝기 `base` ± `noise`)을 만든다.
    fn noisy(width: usize, height: usize, base: u8, noise: u32, seed: u64) -> Gray8 {
        let mut rng = SplitMix64::new(seed);
        let data = (0..width * height)
            .map(|_| {
                let delta = rng.below(2 * noise + 1) as i32 - noise as i32;
                (i32::from(base) + delta).clamp(0, 255) as u8
            })
            .collect();
        Gray8 {
            width,
            height,
            data,
        }
    }

    /// 아래 `rows`행을 `background` 바탕에 글자 같은 막대가 있는 띠로 덮는다.
    fn add_bar(image: &mut Gray8, rows: usize, background: u8, ink: u8) {
        let top = image.height - rows;
        for y in top..image.height {
            for x in 0..image.width {
                let in_text_rows = (y - top) >= rows / 4 && (y - top) < rows * 3 / 4;
                let glyph = in_text_rows
                    && (x / 3) % 2 == 0
                    && x > image.width / 10
                    && x < image.width * 9 / 10;
                image.data[y * image.width + x] = if glyph { ink } else { background };
            }
        }
    }

    #[test]
    fn finds_a_black_bar_with_bright_text_at_the_exact_row() {
        for (w, h, rows) in [
            (256, 192, 12),
            (640, 480, 40),
            (768, 547, 35),
            (1024, 1094, 70),
        ] {
            let mut image = noisy(w, h, 120, 40, 7);
            add_bar(&mut image, rows, 0, 255);
            let found =
                estimate_databar(&image).unwrap_or_else(|| panic!("{w}x{h}에서 띠를 찾지 못함"));
            assert_eq!((found.top_row, found.height), (h - rows, rows), "{w}x{h}");
            assert!(found.confidence > 0.8, "{w}x{h}: {}", found.confidence);
            assert!(found.note.contains(&format!("{rows}행")));
        }
    }

    /// 띠 맨 위 `lines`행을 폭 전체가 `value`인 구분선으로 덮는다(실제 FEI 데이터 바의 252 구분선).
    fn add_separator(image: &mut Gray8, rows: usize, lines: usize, value: u8) {
        let top = image.height - rows;
        for v in &mut image.data[top * image.width..(top + lines) * image.width] {
            *v = value;
        }
    }

    #[test]
    fn bright_separator_rows_on_top_of_the_bar_belong_to_the_bar() {
        // T07(Helios 600i): 1536x1103, 바 79행, 맨 윗줄(1024행)이 252.
        for (w, h, rows, lines) in [
            (1536, 1103, 79, 1),
            (640, 480, 40, 1),
            (640, 480, 40, 2),
            (512, 471, 29, 1),
        ] {
            let mut image = noisy(w, h, 110, 40, 21);
            add_bar(&mut image, rows, 0, 255);
            add_separator(&mut image, rows, lines, 252);
            let found = estimate_databar(&image).unwrap_or_else(|| panic!("{w}x{h} 찾지 못함"));
            assert_eq!(
                (found.top_row, found.height),
                (h - rows, rows),
                "{w}x{h} 구분선 {lines}행"
            );
            assert!(found.note.contains("구분선"), "{}", found.note);
            assert!(found.confidence > 0.8, "{}", found.confidence);
        }
        // 구분선 값이 위 영상과 비슷하면(밝은 영상 위의 밝은 줄) 끼워 넣지 않는다.
        let mut bright = noisy(640, 480, 252, 1, 22);
        add_bar(&mut bright, 40, 0, 255);
        add_separator(&mut bright, 40, 1, 252);
        let found = estimate_databar(&bright).unwrap();
        assert_eq!((found.top_row, found.height), (441, 39));
        // 세 줄 이상 고른 줄이 이어지면 구분선이 아니라 영상의 일부로 본다.
        let mut thick = noisy(640, 480, 110, 40, 23);
        add_bar(&mut thick, 40, 0, 255);
        add_separator(&mut thick, 43, 3, 252);
        let found = estimate_databar(&thick).unwrap();
        assert_eq!((found.top_row, found.height), (440, 40));
    }

    #[test]
    fn finds_a_uniform_non_black_bar_with_dark_text() {
        let mut image = noisy(400, 300, 100, 30, 3);
        add_bar(&mut image, 30, 250, 10);
        let found = estimate_databar(&image).unwrap();
        assert_eq!((found.top_row, found.height), (270, 30));
    }

    #[test]
    fn plain_noisy_images_have_no_bar() {
        // 밝기가 고르게 퍼진 영상, 어두운 영상, 밝은 영상.
        for (base, noise) in [(128_u8, 100_u32), (120, 40), (30, 6), (40, 3), (230, 10)] {
            let image = noisy(512, 384, base, noise, u64::from(base));
            assert_eq!(estimate_databar(&image), None, "base {base} noise {noise}");
        }
    }

    #[test]
    fn dark_dielectric_at_the_bottom_is_not_a_bar() {
        // 아래쪽 15%가 어두운 절연막(잡음 있음)인 영상.
        let (w, h) = (512, 400);
        let mut image = noisy(w, h, 150, 40, 11);
        let lower = noisy(w, h, 35, 6, 12);
        let top = h - 60;
        image.data[top * w..].copy_from_slice(&lower.data[top * w..]);
        assert_eq!(estimate_databar(&image), None);

        // 잡음이 전혀 없는(포화된) 검은 바탕이어도 글자가 없으면 띠가 아니다.
        let mut flat = noisy(w, h, 150, 40, 13);
        for v in &mut flat.data[top * w..] {
            *v = 0;
        }
        assert_eq!(estimate_databar(&flat), None);

        // 포화된 검은 바탕에 넓은 밝은 구조물(끊김이 적음)이 있어도 띠가 아니다.
        let mut structure = flat.clone();
        for y in top + 10..top + 40 {
            for x in 100..300 {
                structure.data[y * w + x] = 220;
            }
        }
        assert_eq!(estimate_databar(&structure), None);
    }

    #[test]
    fn bars_outside_the_allowed_height_range_are_rejected() {
        // 30%는 너무 크고, 1%는 너무 작다.
        let mut tall = noisy(400, 400, 120, 40, 5);
        add_bar(&mut tall, 120, 0, 255);
        assert_eq!(estimate_databar(&tall), None);
        let mut thin = noisy(400, 400, 120, 40, 5);
        add_bar(&mut thin, 3, 0, 255);
        assert_eq!(estimate_databar(&thin), None);
        // 경계의 2%와 25%는 인정한다.
        let mut edge = noisy(400, 400, 120, 40, 5);
        add_bar(&mut edge, 100, 0, 255);
        assert_eq!(estimate_databar(&edge).map(|e| e.height), Some(100));
        let mut small = noisy(400, 400, 120, 40, 5);
        add_bar(&mut small, 8, 0, 255);
        assert_eq!(estimate_databar(&small).map(|e| e.height), Some(8));
    }

    #[test]
    fn degenerate_inputs_return_none() {
        let empty = Gray8 {
            width: 0,
            height: 0,
            data: Vec::new(),
        };
        assert_eq!(estimate_databar(&empty), None);
        let tiny = Gray8 {
            width: 8,
            height: 8,
            data: vec![0; 64],
        };
        assert_eq!(estimate_databar(&tiny), None);
        // 길이가 모자란 버퍼.
        let short = Gray8 {
            width: 100,
            height: 100,
            data: vec![0; 50],
        };
        assert_eq!(estimate_databar(&short), None);
        // 전부 같은 값.
        let flat = Gray8 {
            width: 100,
            height: 100,
            data: vec![0; 10_000],
        };
        assert_eq!(estimate_databar(&flat), None);
    }

    #[test]
    fn result_is_deterministic() {
        let mut image = noisy(640, 480, 120, 40, 99);
        add_bar(&mut image, 40, 0, 255);
        assert_eq!(estimate_databar(&image), estimate_databar(&image));
    }
}
