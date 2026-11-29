//! 기준 자료 테스트용 도우미: SHA-256, 합성 영상 생성기, manifest 읽기.
//!
//! 합성 영상 생성기는 `tools/gen_edge_reference.py`의 것과 한 화소도 다르지 않아야 한다.
//! 정수 연산만 쓰며(음수를 나누지 않는다), manifest에 적힌 입력 SHA-256으로 두 쪽이 같은지 확인한다.
//! 생성기를 고치면 두 곳을 함께 고치고 기준 자료를 다시 만들어야 한다.

use pg_img::{Gray8, Image};
use std::collections::BTreeMap;

// ---------------------------------------------------------------------------
// SHA-256 (FIPS 180-4)
// ---------------------------------------------------------------------------

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

fn sha256_block(state: &mut [u32; 8], block: &[u8; 64]) {
    let mut w = [0u32; 64];
    for (word, bytes) in w.iter_mut().zip(block.as_chunks::<4>().0) {
        *word = u32::from_be_bytes(*bytes);
    }
    for i in 16..64 {
        let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
        let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16]
            .wrapping_add(s0)
            .wrapping_add(w[i - 7])
            .wrapping_add(s1);
    }
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    for (&k, &wi) in SHA256_K.iter().zip(&w) {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = (e & f) ^ (!e & g);
        let t1 = h
            .wrapping_add(s1)
            .wrapping_add(ch)
            .wrapping_add(k)
            .wrapping_add(wi);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let t2 = s0.wrapping_add(maj);
        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(t1);
        d = c;
        c = b;
        b = a;
        a = t1.wrapping_add(t2);
    }
    for (s, v) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
        *s = s.wrapping_add(v);
    }
}

/// 바이트열의 SHA-256을 소문자 16진 글자 64개로 돌려준다.
pub fn sha256_hex(data: &[u8]) -> String {
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let (blocks, rest) = data.as_chunks::<64>();
    for block in blocks {
        sha256_block(&mut state, block);
    }
    // 마지막: 남은 바이트 + 0x80 + 0들 + 비트 길이(빅 엔디언 64비트)
    let mut tail = [0u8; 128];
    tail[..rest.len()].copy_from_slice(rest);
    tail[rest.len()] = 0x80;
    let tail_len = if rest.len() < 56 { 64 } else { 128 };
    let bits = (data.len() as u64).wrapping_mul(8);
    tail[tail_len - 8..tail_len].copy_from_slice(&bits.to_be_bytes());
    for block in tail[..tail_len].as_chunks::<64>().0 {
        sha256_block(&mut state, block);
    }
    state.iter().map(|v| format!("{v:08x}")).collect()
}

// ---------------------------------------------------------------------------
// 난수: SplitMix64를 위치별로 바로 계산한다(tools/gen_edge_reference.py와 같아야 한다).
// ---------------------------------------------------------------------------

const GOLDEN: u64 = 0x9E37_79B9_7F4A_7C15;
const STREAM_MUL: u64 = 0xD6E8_FEB8_6659_FD93;
const MIX1: u64 = 0xBF58_476D_1CE4_E5B9;
const MIX2: u64 = 0x94D0_49BB_1331_11EB;

const STREAM_NOISE: u64 = 1;
const STREAM_GRAIN_X: u64 = 11;
const STREAM_GRAIN_Y: u64 = 12;
const STREAM_GRAIN_GRAY: u64 = 13;
const STREAM_GRAIN_TWIN: u64 = 14;
const STREAM_GRAIN_NOISE: u64 = 15;

fn mix64(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(MIX1);
    z = (z ^ (z >> 27)).wrapping_mul(MIX2);
    z ^ (z >> 31)
}

/// 시드와 용도 번호로 난수 줄기의 열쇠를 만든다.
fn stream_key(seed: u64, stream: u64) -> u64 {
    mix64(
        seed.wrapping_mul(GOLDEN)
            .wrapping_add(stream.wrapping_mul(STREAM_MUL))
            .wrapping_add(1),
    )
}

/// 줄기 `key`의 `k`번째 난수.
fn rnd(key: u64, k: u64) -> u64 {
    mix64(key.wrapping_add(k.wrapping_add(1).wrapping_mul(GOLDEN)))
}

// ---------------------------------------------------------------------------
// 합성 영상
// ---------------------------------------------------------------------------

fn gen_noise(w: usize, h: usize, seed: u64) -> Vec<u8> {
    let key = stream_key(seed, STREAM_NOISE);
    (0..w * h)
        .map(|i| (rnd(key, i as u64) >> 56) as u8)
        .collect()
}

fn gen_gradient(w: usize, h: usize, direction: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let v = match direction {
                0 if w > 1 => x * 255 / (w - 1),
                1 if h > 1 => y * 255 / (h - 1),
                2 if w + h > 2 => (x + y) * 255 / (w + h - 2),
                _ => 0,
            };
            out.push(v as u8);
        }
    }
    out
}

fn gen_checker(w: usize, h: usize, cell: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            out.push(if (x / cell + y / cell) % 2 == 1 {
                255
            } else {
                0
            });
        }
    }
    out
}

fn gen_lines(w: usize, h: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let v = if x % 16 == 5 {
                230
            } else if y % 12 == 7 {
                180
            } else if (x + y) % 29 == 0 {
                255
            } else if (x + 3 * y) % 41 == 0 {
                120
            } else {
                20
            };
            out.push(v);
        }
    }
    out
}

/// 합성 grain 무늬. 설명은 `tools/gen_edge_reference.py`의 `gen_grain`에 있다.
fn gen_grain(w: usize, h: usize, seed: u64, cell: usize, amp: i64) -> Vec<u8> {
    let c = cell as i64;
    let grid_w = w.div_ceil(cell) + 4;
    let grid_h = h.div_ceil(cell) + 4;
    let n_cells = grid_w * grid_h;
    let (key_x, key_y) = (
        stream_key(seed, STREAM_GRAIN_X),
        stream_key(seed, STREAM_GRAIN_Y),
    );
    let key_gray = stream_key(seed, STREAM_GRAIN_GRAY);
    let key_twin = stream_key(seed, STREAM_GRAIN_TWIN);

    // 칸마다 씨앗 점의 위치와 밝기, 쌍정 띠 여부와 방향.
    let mut seed_x = Vec::with_capacity(n_cells);
    let mut seed_y = Vec::with_capacity(n_cells);
    let mut gray = Vec::with_capacity(n_cells);
    let mut twin_on = Vec::with_capacity(n_cells);
    let mut twin_dir = Vec::with_capacity(n_cells);
    for k in 0..n_cells {
        let ci = (k % grid_w) as i64 - 2;
        let cj = (k / grid_w) as i64 - 2;
        seed_x.push(ci * c + (rnd(key_x, k as u64) % cell as u64) as i64);
        seed_y.push(cj * c + (rnd(key_y, k as u64) % cell as u64) as i64);
        gray.push(40 + (rnd(key_gray, k as u64) % 176) as i64);
        let t = rnd(key_twin, k as u64);
        twin_on.push(t.is_multiple_of(3));
        twin_dir.push(((t >> 8) % 4) as usize);
    }

    // 화소마다 둘레 5x5 칸의 씨앗 가운데 가장 가까운 것(거리가 같으면 먼저 본 것)의 밝기.
    const DIR_X: [usize; 4] = [1, 0, 1, 2];
    const DIR_Y: [usize; 4] = [0, 1, 1, 1];
    let mut base = vec![0i64; w * h];
    for y in 0..h {
        for x in 0..w {
            let (pci, pcj) = (x / cell, y / cell);
            let mut best_d = i64::MAX;
            let mut best = 0usize;
            for dj in 0..5 {
                for di in 0..5 {
                    let cid = (pcj + dj) * grid_w + (pci + di);
                    let (ddx, ddy) = (x as i64 - seed_x[cid], y as i64 - seed_y[cid]);
                    let d = ddx * ddx + ddy * ddy;
                    if d < best_d {
                        best_d = d;
                        best = cid;
                    }
                }
            }
            let mut v = gray[best];
            let t = twin_dir[best];
            if twin_on[best] && ((x * DIR_X[t] + y * DIR_Y[t]) / 6).is_multiple_of(3) {
                v = 255 - v;
            }
            base[y * w + x] = v;
        }
    }

    // 3x3 상자 흐림(테두리 복제), 반올림 나눗셈. 그다음 잡음.
    let key_noise = stream_key(seed, STREAM_GRAIN_NOISE);
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let mut sum = 0i64;
            for yy in [y.saturating_sub(1), y, (y + 1).min(h - 1)] {
                for xx in [x.saturating_sub(1), x, (x + 1).min(w - 1)] {
                    sum += base[yy * w + xx];
                }
            }
            let mut v = (sum + 4) / 9;
            if amp > 0 {
                let r = rnd(key_noise, (y * w + x) as u64);
                let n = (r & 0xFF) + ((r >> 8) & 0xFF) + ((r >> 16) & 0xFF) + ((r >> 24) & 0xFF);
                v += (n as i64 * amp) / 255 - 2 * amp;
            }
            out.push(v.clamp(0, 255) as u8);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// manifest
// ---------------------------------------------------------------------------

/// manifest의 한 줄에 적힌 `열쇠=값` 묶음(줄 맨 앞의 종류 `canny`·`clahe`·`sobel`은 [`cases`]가 걸러 준다).
pub struct Case {
    fields: BTreeMap<String, String>,
    line_no: usize,
}

impl Case {
    /// `key`의 값(글자 그대로). 없으면 그 줄 번호와 함께 panic한다.
    pub fn text(&self, key: &str) -> &str {
        match self.fields.get(key) {
            Some(v) => v,
            None => panic!("manifest {}번째 줄에 {key} 항목이 없습니다", self.line_no),
        }
    }

    /// `key`의 값을 수로 읽는다.
    pub fn num<T: std::str::FromStr>(&self, key: &str) -> T {
        let text = self.text(key);
        match text.parse() {
            Ok(v) => v,
            Err(_) => {
                panic!(
                    "manifest {}번째 줄의 {key}={text} 를 수로 읽을 수 없습니다",
                    self.line_no
                )
            }
        }
    }

    /// 기대 출력이 통째로 들어 있는 곳 `(시작, 길이)`. `blob=none`이면 `None`.
    pub fn blob(&self) -> Option<(usize, usize)> {
        let text = self.text("blob");
        if text == "none" {
            return None;
        }
        let (start, len) = text
            .split_once(':')
            .expect("blob은 시작:길이 꼴이어야 합니다");
        Some((
            start.parse().expect("blob 시작"),
            len.parse().expect("blob 길이"),
        ))
    }

    /// 영상을 가리키는 이름(같은 영상인지 가릴 때와 메시지에 쓴다).
    pub fn image_name(&self) -> String {
        format!(
            "{}:{}x{}:seed={}:a={}:b={}",
            self.text("kind"),
            self.text("w"),
            self.text("h"),
            self.text("seed"),
            self.text("a"),
            self.text("b")
        )
    }

    /// 이 줄이 말하는 합성 영상을 만든다.
    pub fn make_image(&self) -> Gray8 {
        let (w, h): (usize, usize) = (self.num("w"), self.num("h"));
        let (seed, a, b): (u64, u64, u64) = (self.num("seed"), self.num("a"), self.num("b"));
        let data = match self.text("kind") {
            "noise" => gen_noise(w, h, seed),
            "gradient" => gen_gradient(w, h, a),
            "constant" => vec![a as u8; w * h],
            "checker" => gen_checker(w, h, a as usize),
            "lines" => gen_lines(w, h),
            "grain" => gen_grain(w, h, seed, a as usize, b as i64),
            other => panic!("manifest {}번째 줄: 모르는 영상 종류 {other}", self.line_no),
        };
        Image::from_vec(w, h, data).expect("생성기가 w*h개의 화소를 만들어야 합니다")
    }
}

/// manifest 글을 읽어 종류가 `what`인 줄만 돌려준다. `#`으로 시작하는 줄은 주석이다.
pub fn cases(manifest: &str, what: &str) -> Vec<Case> {
    let mut out = Vec::new();
    for (i, line) in manifest.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut tokens = line.split_whitespace();
        let kind = tokens.next().expect("빈 줄은 이미 걸렀습니다");
        if kind != what {
            continue;
        }
        let fields = tokens
            .map(|t| {
                let (k, v) = t.split_once('=').expect("항목은 열쇠=값 꼴이어야 합니다");
                (k.to_string(), v.to_string())
            })
            .collect();
        out.push(Case {
            fields,
            line_no: i + 1,
        });
    }
    out
}

/// 같은 영상을 한 번만 만들고, 만들 때 입력 SHA-256이 manifest와 같은지 확인한다.
#[derive(Default)]
pub struct ImageCache {
    images: BTreeMap<String, Gray8>,
}

impl ImageCache {
    /// `case`의 영상을 돌려준다. 생성기가 Python 쪽과 다르면 여기서 panic한다.
    pub fn get(&mut self, case: &Case) -> &Gray8 {
        self.images.entry(case.image_name()).or_insert_with(|| {
            let img = case.make_image();
            assert_eq!(
                sha256_hex(&img.data),
                case.text("in"),
                "합성 영상 {}이 tools/gen_edge_reference.py가 만든 것과 다릅니다(생성기 불일치)",
                case.image_name()
            );
            img
        })
    }
}
