//! 통합 테스트가 함께 쓰는 도우미: 기준 자료 읽기, 고정 시드 난수, 그림 문자열 마스크.
//!
//! 테스트 파일마다 따로 컴파일되므로 쓰지 않는 함수가 있어도 경고하지 않게 한다.
#![allow(dead_code)]

use pg_img::geom::{Polygon, Pt};
use pg_img::{Image, Mask};
use std::path::PathBuf;

/// `tests/fixtures/<name>`을 글자로 읽는다. 파일이 없으면 만드는 방법을 알려 주며 멈춘다.
pub fn fixture(name: &str) -> String {
    let path: PathBuf = [env!("CARGO_MANIFEST_DIR"), "tests", "fixtures", name]
        .iter()
        .collect();
    match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) => panic!(
            "기준 자료 {}을 읽지 못했습니다({e}). `python tools/gen_img_fixtures.py`로 다시 만들 수 있습니다.",
            path.display()
        ),
    }
}

/// 기준 자료의 줄을 차례로 읽는다. 빈 줄과 `#` 설명 줄은 건너뛴다.
pub struct Lines<'a> {
    inner: std::iter::Enumerate<std::str::Lines<'a>>,
    /// 방금 읽은 줄의 번호(1부터). 오류 메시지에 쓴다.
    pub line_no: usize,
}

impl<'a> Lines<'a> {
    pub fn new(text: &'a str) -> Lines<'a> {
        Lines {
            inner: text.lines().enumerate(),
            line_no: 0,
        }
    }

    /// 다음 줄. 끝이면 `None`.
    pub fn next_line(&mut self) -> Option<&'a str> {
        for (i, line) in self.inner.by_ref() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            self.line_no = i + 1;
            return Some(line);
        }
        None
    }

    /// 다음 줄. 끝이면 멈춘다.
    pub fn line(&mut self) -> &'a str {
        match self.next_line() {
            Some(l) => l,
            None => panic!("기준 자료가 {}번째 줄 뒤에서 끝났습니다", self.line_no),
        }
    }

    /// 다음 줄을 빈칸으로 나눈 토막들. 첫 토막이 `key`가 아니면 멈춘다. 첫 토막은 빼고 돌려준다.
    pub fn keyed(&mut self, key: &str) -> Vec<&'a str> {
        let line = self.line();
        let mut toks = line.split_whitespace();
        let first = toks.next();
        assert_eq!(
            first,
            Some(key),
            "{}번째 줄: '{key}'를 기대했는데 '{line}'",
            self.line_no
        );
        toks.collect()
    }

    /// `h`줄의 '0'/'1' 마스크를 읽는다.
    pub fn mask(&mut self, w: usize, h: usize) -> Mask {
        let mut data = Vec::with_capacity(w * h);
        for _ in 0..h {
            let row = self.line();
            assert_eq!(row.len(), w, "{}번째 줄: 마스크 행의 길이", self.line_no);
            data.extend(row.bytes().map(|b| u8::from(b == b'1')));
        }
        Mask::from_vec(w, h, data).unwrap()
    }

    /// `h`줄의 16진수 화소(화소마다 `digits`자리)를 읽는다.
    pub fn hex_pixels(&mut self, w: usize, h: usize, digits: usize) -> Vec<u32> {
        let mut data = Vec::with_capacity(w * h);
        for _ in 0..h {
            let row = self.line();
            assert_eq!(
                row.len(),
                w * digits,
                "{}번째 줄: 화소 행의 길이",
                self.line_no
            );
            for k in 0..w {
                data.push(u32::from_str_radix(&row[k * digits..(k + 1) * digits], 16).unwrap());
            }
        }
        data
    }

    /// `n`줄의 "x비트 y비트" 점을 읽는다.
    pub fn points(&mut self, n: usize) -> Vec<Pt> {
        (0..n)
            .map(|_| {
                let toks: Vec<&str> = self.line().split_whitespace().collect();
                assert_eq!(toks.len(), 2, "{}번째 줄: 점 좌표 두 개", self.line_no);
                Pt::new(bits(toks[0]), bits(toks[1]))
            })
            .collect()
    }
}

/// 16진수 16자리로 적힌 배정밀도 비트를 실수로.
pub fn bits(tok: &str) -> f64 {
    assert_eq!(
        tok.len(),
        16,
        "실수 비트는 16진수 16자리여야 합니다: '{tok}'"
    );
    f64::from_bits(u64::from_str_radix(tok, 16).unwrap())
}

/// 정수 토막 하나.
pub fn int(tok: &str) -> usize {
    tok.parse()
        .unwrap_or_else(|_| panic!("정수가 아닙니다: '{tok}'"))
}

/// 두 값이 상대 오차(값이 작으면 절대 오차) `tol` 안에서 같은지.
pub fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol * 1.0f64.max(a.abs()).max(b.abs())
}

/// 그림 문자열('#'는 1, 그 밖은 0)로 마스크를 만든다.
pub fn mask_from_art(rows: &[&str]) -> Mask {
    let w = rows[0].len();
    let data: Vec<u8> = rows
        .iter()
        .flat_map(|r| {
            assert_eq!(r.len(), w, "그림의 행 길이가 다릅니다");
            r.bytes().map(|b| u8::from(b == b'#'))
        })
        .collect();
    Mask::from_vec(w, rows.len(), data).unwrap()
}

/// 마스크를 그림 문자열로(실패 메시지용).
pub fn art(m: &Mask) -> String {
    let mut s = String::new();
    for row in m.data.chunks(m.w.max(1)) {
        s.extend(row.iter().map(|&v| if v != 0 { '#' } else { '.' }));
        s.push('\n');
    }
    s
}

/// 켜진 화소 수.
pub fn count(m: &Mask) -> usize {
    m.data.iter().filter(|&&v| v != 0).count()
}

/// 고정 시드 난수(splitmix64). 테스트가 다른 crate에 기대지 않도록 여기 둔다.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// `[0, 1)`의 실수(53비트).
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// `[lo, hi)`의 실수.
    pub fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }

    /// `0..n`의 정수.
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }

    /// 확률 `p`로 참.
    pub fn chance(&mut self, p: f64) -> bool {
        self.unit() < p
    }
}

/// 중심에서 본 각도가 늘어나는 순서로 꼭짓점을 놓은 다각형(자기 교차 없음).
pub fn star_polygon(rng: &mut Rng, cx: f64, cy: f64, n: usize, r_lo: f64, r_hi: f64) -> Polygon {
    let turn = std::f64::consts::TAU / n as f64;
    let phase = rng.range(0.0, std::f64::consts::TAU);
    let pts = (0..n)
        .map(|k| {
            let ang = (k as f64 + rng.range(0.05, 0.85)) * turn + phase;
            let rad = rng.range(r_lo, r_hi);
            Pt::new(cx + rad * ang.cos(), cy + rad * ang.sin())
        })
        .collect();
    Polygon { pts }
}

/// 다각형을 모든 화소 중심에서 `contains`로 판정해 만든 마스크(느린 기준).
pub fn mask_by_contains(poly: &Polygon, w: usize, h: usize) -> Mask {
    let mut m: Mask = Image::new(w, h);
    for y in 0..h {
        for x in 0..w {
            if poly.contains(Pt::pixel_center(x, y)) {
                m.set(x, y, 1);
            }
        }
    }
    m
}
