//! 영상 아래에 붙는 데이터 바: 검은 바탕에 흰 글자와 축척 막대.
//!
//! 장비가 저장한 TIFF의 데이터 바를 흉내 낸 것이다. 글자는 5x7 점 글꼴로 그리고,
//! 값은 0(바탕) 아니면 255(글자·선)뿐이다. 조건 이름 같은 시료 정보는 넣지 않는다.

/// 데이터 바에 적을 값.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DatabarInfo {
    /// 영상 폭(화소).
    pub width: usize,
    /// 데이터 바 높이(화소).
    pub height: usize,
    /// 가로 화소 크기(nm).
    pub px_nm: f64,
    /// 적어 넣을 스테이지 기울기(도).
    pub tilt_deg: f64,
}

/// 5x7 점 글꼴. 한 줄이 5비트이고 가장 왼쪽 점이 0b10000이다. 모르는 글자는 빈칸이다.
fn glyph(c: char) -> [u8; 7] {
    match c {
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        'A' => [0x0E, 0x11, 0x11, 0x11, 0x1F, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x11, 0x19, 0x15, 0x13, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x15, 0x0A],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x11, 0x0A, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '/' => [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10],
        ':' => [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00],
        '%' => [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03],
        _ => [0; 7],
    }
}

/// 그림판: 범위를 벗어난 점은 조용히 버린다.
struct Canvas {
    w: usize,
    h: usize,
    data: Vec<u8>,
}

impl Canvas {
    fn fill_rect(&mut self, x0: i64, y0: i64, x1: i64, y1: i64, clip: (i64, i64)) {
        // 그릴 범위는 [x0, x1) x [y0, y1)이고 가로는 clip = [왼쪽, 오른쪽) 안으로 자른다.
        let xa = x0.max(clip.0).max(0);
        let xb = x1.min(clip.1).min(self.w as i64);
        let ya = y0.max(0);
        let yb = y1.min(self.h as i64);
        if xa >= xb || ya >= yb {
            return;
        }
        for y in ya..yb {
            let row = y as usize * self.w;
            for v in &mut self.data[row + xa as usize..row + xb as usize] {
                *v = 255;
            }
        }
    }

    /// 글자열을 `(x, y)`를 왼쪽 위로 해서 배율 `s`로 그린다. 글자 폭은 `6 * s`다.
    fn text(&mut self, text: &str, x: i64, y: i64, s: i64, clip: (i64, i64)) {
        let mut cx = x;
        for c in text.chars() {
            let rows = glyph(c.to_ascii_uppercase());
            for (ry, bits) in rows.iter().enumerate() {
                for rx in 0..5i64 {
                    if bits & (0x10 >> rx) != 0 {
                        let px = cx + rx * s;
                        let py = y + ry as i64 * s;
                        self.fill_rect(px, py, px + s, py + s, clip);
                    }
                }
            }
            cx += 6 * s;
        }
    }
}

/// 축척 막대 길이(nm): 영상 폭의 1/5 이하에서 가장 긴 1·2·5 x 10^k.
fn scale_bar_nm(fov_nm: f64) -> f64 {
    let limit = fov_nm / 5.0;
    let mut best = 1.0;
    let mut decade = 1.0;
    for _ in 0..12 {
        for m in [1.0, 2.0, 5.0] {
            let v = m * decade;
            if v <= limit {
                best = v;
            }
        }
        decade *= 10.0;
    }
    best
}

/// 길이를 "500 NM"이나 "2 UM"처럼 적는다.
fn length_label(nm: f64) -> String {
    if nm >= 1000.0 {
        let um = nm / 1000.0;
        if (um - um.round()).abs() < 1e-9 {
            format!("{} UM", um.round() as i64)
        } else {
            format!("{um:.2} UM")
        }
    } else {
        format!("{} NM", nm.round() as i64)
    }
}

/// 데이터 바를 그린다.
///
/// 받는 것: 폭, 높이, 화소 크기, 적을 기울기.
/// 돌려주는 것: `height * width`개의 화소(행 우선). 높이가 9화소보다 낮으면 글자 없이
/// 검은 띠만 돌려준다.
pub(crate) fn render_databar(info: &DatabarInfo) -> Vec<u8> {
    let (w, h) = (info.width, info.height);
    let mut canvas = Canvas {
        w,
        h,
        data: vec![0u8; w * h],
    };
    if h < 9 || w < 8 {
        return canvas.data;
    }
    let hi = h as i64;
    let wi = w as i64;
    let two_rows = h >= 18;
    let s = if two_rows {
        (hi / 24).max(1)
    } else {
        (hi / 12).max(1)
    };
    let fov_nm = info.px_nm * w as f64;
    let mag = 1.27e8 / fov_nm.max(1e-9); // 화면 폭 127 mm 기준 배율
    let mag_text = if mag >= 10_000.0 {
        format!("{} {:03} X", (mag / 1000.0) as i64, (mag as i64) % 1000)
    } else {
        format!("{} X", mag.round() as i64)
    };
    let cells: [(&str, String); 6] = [
        ("HV", "30.00 KV".to_string()),
        ("CURR", "80 PA".to_string()),
        ("MAG", mag_text),
        ("HFW", length_label(fov_nm)),
        ("TILT", format!("{:.1} DEG", info.tilt_deg)),
        ("DET", "ICE".to_string()),
    ];
    let slots = cells.len() as i64 + 2; // 축척 칸은 두 칸 폭
    let cell_w = (wi / slots).max(1);
    let (label_y, value_y) = if two_rows {
        (hi / 2 - 8 * s, hi / 2 + s)
    } else {
        (0, (hi - 7 * s) / 2)
    };
    for (k, (label, value)) in cells.iter().enumerate() {
        let x0 = k as i64 * cell_w;
        let clip = (x0 + s, x0 + cell_w - s);
        if two_rows {
            canvas.text(label, x0 + 2 * s, label_y.max(0), s, clip);
        }
        canvas.text(value, x0 + 2 * s, value_y, s, clip);
        // 칸 사이의 세로 선.
        canvas.fill_rect(x0 + cell_w - 1, 0, x0 + cell_w, hi, (0, wi));
    }
    // 축척 막대와 길이.
    let x0 = cells.len() as i64 * cell_w;
    let clip = (x0 + s, wi - s);
    let bar_nm = scale_bar_nm(fov_nm);
    let bar_px = (bar_nm / info.px_nm).round() as i64;
    let avail = (wi - x0 - 4 * s).max(1);
    let bar_px = bar_px.clamp(1, avail);
    let bx = x0 + 2 * s;
    let text = length_label(bar_nm);
    if two_rows {
        canvas.text(&text, bx, label_y.max(0), s, clip);
        let by = value_y + 2 * s;
        canvas.fill_rect(bx, by, bx + bar_px, by + 2 * s, clip);
        canvas.fill_rect(bx, by - 2 * s, bx + s.max(1), by + 4 * s, clip);
        canvas.fill_rect(
            bx + bar_px - s.max(1),
            by - 2 * s,
            bx + bar_px,
            by + 4 * s,
            clip,
        );
    } else {
        canvas.text(&text, bx, value_y, s, clip);
    }
    canvas.data
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nice_scale_lengths() {
        assert_eq!(scale_bar_nm(6144.0), 1000.0);
        assert_eq!(scale_bar_nm(3000.0), 500.0);
        assert_eq!(scale_bar_nm(1100.0), 200.0);
        assert_eq!(scale_bar_nm(60_000.0), 10_000.0);
        assert_eq!(length_label(500.0), "500 NM");
        assert_eq!(length_label(1000.0), "1 UM");
        assert_eq!(length_label(6144.0), "6.14 UM");
    }

    #[test]
    fn databar_is_black_with_white_marks() {
        let info = DatabarInfo {
            width: 1536,
            height: 79,
            px_nm: 4.0,
            tilt_deg: 52.0,
        };
        let bar = render_databar(&info);
        assert_eq!(bar.len(), 1536 * 79);
        assert!(bar.iter().all(|&v| v == 0 || v == 255));
        let white = bar.iter().filter(|&&v| v == 255).count();
        let frac = white as f64 / bar.len() as f64;
        assert!(frac > 0.02 && frac < 0.35, "흰 화소 비율 {frac}");
        // 축척 막대 길이는 1 um = 250픽셀이다: 그 길이의 흰 가로 줄이 있다.
        let mut longest = 0;
        for y in 0..79 {
            let mut run = 0;
            for x in 0..1536 {
                if bar[y * 1536 + x] == 255 {
                    run += 1;
                    longest = longest.max(run);
                } else {
                    run = 0;
                }
            }
        }
        assert_eq!(longest, 250);
    }

    #[test]
    fn tiny_databars_do_not_panic() {
        for (w, h) in [
            (1, 1),
            (7, 30),
            (40, 8),
            (40, 9),
            (64, 17),
            (64, 18),
            (320, 20),
            (5000, 300),
        ] {
            let bar = render_databar(&DatabarInfo {
                width: w,
                height: h,
                px_nm: 19.2,
                tilt_deg: 0.0,
            });
            assert_eq!(bar.len(), w * h);
        }
        let empty = render_databar(&DatabarInfo {
            width: 0,
            height: 10,
            px_nm: 4.0,
            tilt_deg: 0.0,
        });
        assert!(empty.is_empty());
    }

    #[test]
    fn unknown_characters_are_blank() {
        assert_eq!(glyph('?'), [0; 7]);
        assert_eq!(glyph(' '), [0; 7]);
        assert_ne!(glyph('A'), [0; 7]);
    }
}
