//! DEFLATE(RFC 1951) 압축과 zlib(RFC 1950) 포장.
//!
//! # 방식
//! - **LZ77**: 32KiB 창 안에서 길이 3~258의 일치를 찾는다. 길이 4 이상은 네 바이트 해시 사슬을 따라가며 찾고,
//!   길이 3은 세 바이트 해시 표에서 가장 가까운 자리 하나만 본다.
//!   [`Level::Fast`]는 찾은 일치를 바로 쓰고(탐욕), [`Level::Default`]와 [`Level::Best`]는 한 글자 뒤에서
//!   더 긴 일치가 나오는지 보고 정한다(lazy matching).
//! - **일치를 쓸지 판단**: 앞 블록의 실제 코드 길이로 "이 일치를 쓰는 비트 수"와 "같은 바이트들을 글자로 쓰는
//!   비트 수"를 어림해, 일치가 더 쌀 때만 쓴다. 잡음이 많은 영상의 PNG 필터 출력처럼 짧은 일치가 손해인 자료에서
//!   크기가 눈에 띄게 줄어든다.
//! - **건너뛰기**: 쓸 만한 일치가 오래 나오지 않으면(압축이 안 되는 구간) 일치 탐색을 듬성듬성 한다.
//!   [`Level::Fast`]는 건너뛴 위치를 해시 표에도 넣지 않는다. 그만큼 빠르지만, 건너뛴 자리에서 시작하는 일치를
//!   뒤에서 찾지 못할 수 있다. [`Level::Default`]와 [`Level::Best`]는 건너뛴 위치도 해시 표에 넣어 둔다.
//! - 입력의 마지막 세 바이트에서 시작하는 일치는 찾지 않는다(네 바이트 해시를 만들 수 없다). 크기 차이는 몇 비트뿐이다.
//! - **블록**: 기호(글자와 일치) 수가 정해진 개수에 이르면 블록을 자른다. 블록마다 동적 Huffman, 고정 Huffman,
//!   무압축으로 썼을 때의 비트 수를 정확히 세어 가장 작은 것을 고른다. 같으면 무압축, 고정, 동적 순으로 고른다.
//! - **Huffman 코드 길이**: package-merge로 길이 제한(글자·길이·거리 코드는 15비트, 코드 길이 코드는 7비트)
//!   안에서 가장 짧은 코드 길이를 구한다.
//!
//! # 약속
//! - 결과는 입력과 수준만으로 정해진다(결정적). 시각, 난수, 스레드를 쓰지 않는다.
//! - 어떤 입력에도 panic하지 않는다. 빈 입력도 올바른 스트림(끝 블록 하나)이 된다.
//! - 압축이 되지 않는 입력은 무압축 블록으로 담겨 늘어나는 양이 블록마다 5바이트 안쪽이다
//!   (블록 하나가 16KiB쯤이라 전체의 0.03%쯤).
//!
//! # 느린 경우
//! 값이 몇 종류뿐인 난수처럼 "짧은 일치 후보는 아주 많은데 긴 일치는 없는" 자료는 사슬을 끝까지 따라가게 되어
//! 느리다(값 4종 난수 2MB에 Default 0.6초쯤. zlib 수준 6도 0.4초쯤 걸린다). 사진류·글·XML·경계 마스크는 해당하지 않는다.

use pg_codec::checksum::adler32;

/// 압축 수준.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Level {
    /// 압축하지 않는다. 65535바이트씩 무압축 블록으로 담는다.
    Store,
    /// 빠르게. 탐욕 일치와 짧은 사슬 탐색. 화면에 바로 보낼 영상에 쓴다.
    Fast,
    /// 기본. lazy 일치와 중간 길이 사슬 탐색(zlib 수준 6과 비슷한 크기).
    #[default]
    Default,
    /// 가장 작게. 긴 사슬 탐색(zlib 수준 9와 비슷한 크기). 자료에 따라 꽤 느리다
    /// (3072x2048 경계 마스크의 1비트 행 자료 0.8MB에 0.2~0.8초. 같은 자료가 Default로는 0.02~0.06초).
    Best,
}

/// 일치 탐색 조절값.
struct Params {
    /// lazy 일치를 쓸지.
    lazy: bool,
    /// 앞 위치의 일치가 이 길이 이상이면 사슬 탐색을 1/4로 줄인다(lazy일 때만).
    good_len: usize,
    /// lazy: 앞 위치의 일치가 이 길이 이상이면 지금 위치는 찾지 않는다.
    /// 탐욕: 이 길이 이하의 일치만 가운데 위치들을 해시에 넣는다.
    max_lazy: usize,
    /// 이 길이 이상의 일치를 찾으면 탐색을 멈춘다.
    nice_len: usize,
    /// 한 위치에서 따라가 볼 사슬의 최대 길이(1 이상).
    max_chain: u32,
    /// 쓸 만한 일치 없이 지나간 위치 수를 이만큼 오른쪽으로 민 값만큼 탐색을 건너뛴다
    /// (5이면 32번 연달아 못 찾은 뒤부터 한 위치씩 더 건너뛴다).
    skip_shift: u32,
}

impl Level {
    fn params(self) -> Option<Params> {
        match self {
            Level::Store => None,
            Level::Fast => Some(Params {
                lazy: false,
                good_len: 4,
                max_lazy: 32,
                nice_len: 32,
                max_chain: 16,
                skip_shift: 5,
            }),
            Level::Default => Some(Params {
                lazy: true,
                good_len: 8,
                max_lazy: 16,
                nice_len: 128,
                max_chain: 128,
                skip_shift: 6,
            }),
            Level::Best => Some(Params {
                lazy: true,
                good_len: 32,
                max_lazy: 258,
                nice_len: 258,
                max_chain: 4096,
                skip_shift: 6,
            }),
        }
    }
}

/// 포장 없는 DEFLATE 스트림으로 압축한다.
///
/// - `input`: 압축할 자료. 길이 제한은 없고 빈 입력도 된다.
/// - `level`: 압축 수준.
/// - 돌려주는 값: RFC 1951 스트림. 마지막 블록에 끝 표시가 있어 어떤 inflate로도 풀린다.
pub fn deflate_raw(input: &[u8], level: Level) -> Vec<u8> {
    let mut w = BitWriter::with_capacity(input.len() / 2 + 64);
    deflate_into(&mut w, input, level);
    w.finish()
}

/// zlib 스트림(2바이트 머리 + DEFLATE + Adler-32)으로 압축한다. PNG의 IDAT에 들어가는 형식이다.
///
/// - `input`: 압축할 자료. 빈 입력도 된다.
/// - `level`: 압축 수준. 머리의 수준 표시(FLEVEL)에도 반영한다.
/// - 돌려주는 값: RFC 1950 스트림. 창 크기는 32KiB, 사전(FDICT)은 쓰지 않는다.
pub fn zlib_compress(input: &[u8], level: Level) -> Vec<u8> {
    let mut w = BitWriter::with_capacity(input.len() / 2 + 64);
    let cmf: u32 = 0x78; // 방식 8(deflate), 창 32KiB
    let flevel: u32 = match level {
        Level::Store | Level::Fast => 0,
        Level::Default => 2,
        Level::Best => 3,
    };
    let mut flg = flevel << 6;
    let rem = (cmf * 256 + flg) % 31;
    if rem != 0 {
        flg += 31 - rem;
    }
    w.put_bytes(&[cmf as u8, flg as u8]);
    deflate_into(&mut w, input, level);
    let mut out = w.finish();
    out.extend_from_slice(&adler32(input).to_be_bytes());
    out
}

fn deflate_into(w: &mut BitWriter, input: &[u8], level: Level) {
    match level.params() {
        None => write_stored(w, input, true),
        Some(p) => {
            let mut d = Deflater::new(input, w);
            if p.lazy {
                d.run_lazy(&p);
            } else {
                d.run_greedy(&p);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 상수와 표
// ---------------------------------------------------------------------------

const WINDOW_SIZE: usize = 32 * 1024;
const WINDOW_MASK: usize = WINDOW_SIZE - 1;
/// 세 바이트 해시 표의 크기(비트 수).
const HASH3_BITS: u32 = 15;
const HASH3_SIZE: usize = 1 << HASH3_BITS;
/// 네 바이트 해시 표의 크기(비트 수).
const HASH4_BITS: u32 = 16;
const HASH4_SIZE: usize = 1 << HASH4_BITS;
/// 곱셈 해시에 쓰는 홀수 상수(2^32 / 황금비 근처의 소수).
const HASH_MULTIPLIER: u32 = 0x9E37_79B1;
const MIN_MATCH: usize = 3;
const MAX_MATCH: usize = 258;
/// 블록 하나에 담는 기호(글자·일치) 수.
const BLOCK_SYMBOLS: usize = 16 * 1024;
/// 첫 블록의 비용 어림값을 만들 때 살펴보는 입력 앞부분의 길이.
const COST_SAMPLE: usize = 64 * 1024;
/// 일치가 나오지 않는 구간에서 한 번에 건너뛰는 위치 수의 상한.
const MAX_SKIP: u32 = 16;
/// 무압축 블록 하나가 담을 수 있는 최대 바이트 수.
const MAX_STORED: usize = 65_535;

/// 글자·길이 기호 수(0~255 글자, 256 블록 끝, 257~285 길이).
const NUM_LITLEN: usize = 286;
/// 거리 기호 수.
const NUM_DIST: usize = 30;
/// 코드 길이 기호 수.
const NUM_CODELEN: usize = 19;
const END_OF_BLOCK: usize = 256;

const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
/// 코드 길이 코드의 길이를 머리에 적는 순서.
const CODELEN_ORDER: [usize; NUM_CODELEN] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// (일치 길이 - 3) → 길이 코드 번호(0~28).
const LENGTH_CODE: [u8; 256] = build_length_code();
/// 거리 → 거리 코드 번호. 거리-1이 256 미만이면 그대로, 아니면 256 + ((거리-1) >> 7)로 찾는다.
const DIST_CODE: [u8; 512] = build_dist_code();

const fn build_length_code() -> [u8; 256] {
    let mut table = [0u8; 256];
    let mut code = 0;
    while code < 29 {
        let base = LENGTH_BASE[code] as usize;
        let count = 1usize << LENGTH_EXTRA[code];
        let mut k = 0;
        while k < count {
            let len = base + k;
            // 길이 258은 마지막에 도는 코드 28(추가 비트 없음)이 차지한다.
            if len <= MAX_MATCH {
                table[len - MIN_MATCH] = code as u8;
            }
            k += 1;
        }
        code += 1;
    }
    table
}

const fn build_dist_code() -> [u8; 512] {
    let mut table = [0u8; 512];
    let mut code = 0;
    while code < 30 {
        let first = DIST_BASE[code] as usize - 1;
        let count = 1usize << DIST_EXTRA[code];
        // 코드 16부터는 한 코드가 128의 배수 단위로 거리를 차지하므로 128칸씩 건너뛰며 채운다.
        let step = if first < 256 { 1 } else { 128 };
        let mut k = 0;
        while k < count {
            let d = first + k;
            if d < 256 {
                table[d] = code as u8;
            } else {
                table[256 + (d >> 7)] = code as u8;
            }
            k += step;
        }
        code += 1;
    }
    table
}

#[inline(always)]
fn dist_code(dist: usize) -> usize {
    let d = dist - 1;
    let idx = if d < 256 { d } else { 256 + (d >> 7) };
    usize::from(DIST_CODE[idx & 511])
}

// ---------------------------------------------------------------------------
// 비트 쓰기
// ---------------------------------------------------------------------------

/// 낮은 비트부터 채워 쓰는 비트 출력.
struct BitWriter {
    out: Vec<u8>,
    acc: u64,
    /// `acc`에 쌓인 비트 수. `put`을 마치면 늘 32 미만이다.
    nbits: u32,
}

impl BitWriter {
    fn with_capacity(capacity: usize) -> Self {
        BitWriter {
            out: Vec::with_capacity(capacity),
            acc: 0,
            nbits: 0,
        }
    }

    /// `value`의 낮은 `n`비트(n ≤ 32)를 쓴다. `value`의 그 위 비트는 0이어야 한다.
    #[inline(always)]
    fn put(&mut self, value: u32, n: u32) {
        debug_assert!(n <= 32 && (n == 32 || value >> n == 0));
        self.acc |= u64::from(value) << self.nbits;
        self.nbits += n;
        if self.nbits >= 32 {
            self.out.extend_from_slice(&(self.acc as u32).to_le_bytes());
            self.acc >>= 32;
            self.nbits -= 32;
        }
    }

    /// 지금 바이트 안에서 이미 쓴 비트 수(0~7).
    fn pending_bits(&self) -> u32 {
        self.nbits & 7
    }

    /// 바이트 경계까지 0으로 채운다.
    fn align(&mut self) {
        while self.nbits > 0 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.nbits = self.nbits.saturating_sub(8);
        }
        self.acc = 0;
    }

    /// 바이트 경계에서 바이트들을 그대로 쓴다.
    fn put_bytes(&mut self, bytes: &[u8]) {
        debug_assert_eq!(self.nbits, 0);
        self.out.extend_from_slice(bytes);
    }

    fn finish(mut self) -> Vec<u8> {
        self.align();
        self.out
    }
}

// ---------------------------------------------------------------------------
// Huffman 코드
// ---------------------------------------------------------------------------

/// 빈도에서 길이 제한 Huffman 코드 길이를 만든다(package-merge).
///
/// - `freqs`와 `lens`는 길이가 같고 2 이상 288 이하다. `limit`는 1~15이며 `2^limit`가 기호 수 이상이어야 한다.
/// - 빈도가 0인 기호의 길이는 0이다. 다만 쓰인 기호가 2개 미만이면, 어떤 inflate에서도 풀리도록
///   번호가 가장 작은 다른 기호에 길이 1을 주어 코드가 2개가 되게 한다(zlib과 같은 처리).
/// - 쓰인 기호가 2개 이상이면 결과는 빈틈없는(Kraft 합이 1인) 코드이고, 제한 안에서 총 비트 수가 최소다.
fn build_lengths(freqs: &[u32], limit: usize, lens: &mut [u8]) {
    debug_assert_eq!(freqs.len(), lens.len());
    debug_assert!(freqs.len() >= 2 && freqs.len() <= 288 && (1..=15).contains(&limit));
    lens.fill(0);

    // 쓰인 기호를 (빈도, 번호) 오름차순으로 늘어놓는다. 번호가 서로 달라 순서가 하나로 정해진다.
    let mut leaf_buf = [(0u32, 0u16); 288];
    let mut n = 0;
    for (sym, &f) in freqs.iter().enumerate().take(288) {
        if f > 0 {
            leaf_buf[n] = (f, sym as u16);
            n += 1;
        }
    }
    if n == 0 {
        lens[0] = 1;
        lens[1] = 1;
        return;
    }
    if n == 1 {
        let sym = usize::from(leaf_buf[0].1);
        lens[sym] = 1;
        lens[usize::from(sym == 0)] = 1;
        return;
    }
    let leaves = &mut leaf_buf[..n];
    leaves.sort_unstable();

    // 단계마다 "잎"과 "아래 단계 항목 둘을 묶은 꾸러미"를 무게 순으로 합친 목록을 만든다.
    // 마지막 단계 목록의 앞 2n-2개가 답이고, 꾸러미는 아래 단계 목록의 앞쪽 항목들로 풀린다.
    // 그래서 단계마다 "앞에서 몇 번째가 꾸러미인지"만 기억해 두면 된다.
    let take = 2 * n - 2;
    let mut is_package = vec![false; limit * take];
    let mut list_len = [0usize; 16];
    let mut below: Vec<u64> = leaves.iter().map(|&(f, _)| u64::from(f)).collect();
    let mut merged: Vec<u64> = Vec::with_capacity(take);
    list_len[0] = n;
    for level in 1..limit {
        merged.clear();
        let packages = below.len() / 2;
        let (mut i, mut j) = (0usize, 0usize);
        while merged.len() < take && (i < n || j < packages) {
            let leaf_weight = if i < n {
                u64::from(leaves[i].0)
            } else {
                u64::MAX
            };
            let package_weight = if j < packages {
                below[2 * j] + below[2 * j + 1]
            } else {
                u64::MAX
            };
            // 무게가 같으면 잎을 먼저 둔다(어느 쪽이든 최적이며, 순서만 고정하면 된다).
            if i < n && leaf_weight <= package_weight {
                merged.push(leaf_weight);
                i += 1;
            } else {
                is_package[level * take + merged.len()] = true;
                merged.push(package_weight);
                j += 1;
            }
        }
        list_len[level] = merged.len();
        std::mem::swap(&mut below, &mut merged);
    }

    // 위 단계부터 내려가며, 고른 항목 가운데 잎의 수만큼 가벼운 기호들의 길이를 1씩 늘린다.
    let mut wanted = take;
    for level in (0..limit).rev() {
        let count = wanted.min(list_len[level]);
        let row = &is_package[level * take..level * take + count];
        let packages = row.iter().filter(|&&p| p).count();
        for &(_, sym) in &leaves[..count - packages] {
            lens[usize::from(sym)] += 1;
        }
        wanted = 2 * packages;
        if wanted == 0 {
            break;
        }
    }
}

/// 코드 길이에서 표준(canonical) 코드를 만든다. 낮은 비트부터 내보내도록 비트 순서를 뒤집어 둔다.
fn gen_codes(lens: &[u8], codes: &mut [u16]) {
    let mut count = [0u16; 16];
    for &l in lens {
        count[usize::from(l & 15)] += 1;
    }
    count[0] = 0;
    let mut next = [0u16; 16];
    let mut code = 0u16;
    for bits in 1..16 {
        code = (code + count[bits - 1]) << 1;
        next[bits] = code;
    }
    for (&l, c) in lens.iter().zip(codes.iter_mut()) {
        let l = usize::from(l & 15);
        if l == 0 {
            *c = 0;
        } else {
            *c = next[l].reverse_bits() >> (16 - l);
            next[l] += 1;
        }
    }
}

/// 한 블록을 쓰는 데 필요한 코드 표.
struct Codes {
    lit_code: [u16; 288],
    lit_len: [u8; 288],
    dist_code: [u16; NUM_DIST],
    dist_len: [u8; NUM_DIST],
}

impl Codes {
    fn zeroed() -> Self {
        Codes {
            lit_code: [0; 288],
            lit_len: [0; 288],
            dist_code: [0; NUM_DIST],
            dist_len: [0; NUM_DIST],
        }
    }

    /// RFC 1951 3.2.6의 고정 Huffman 코드.
    fn fixed() -> Self {
        let mut c = Codes::zeroed();
        for (sym, len) in c.lit_len.iter_mut().enumerate() {
            *len = match sym {
                0..=143 => 8,
                144..=255 => 9,
                256..=279 => 7,
                _ => 8,
            };
        }
        c.dist_len = [5; NUM_DIST];
        gen_codes(&c.lit_len, &mut c.lit_code);
        gen_codes(&c.dist_len, &mut c.dist_code);
        c
    }
}

/// 앞 블록에서 한 번도 글자로 나오지 않은 바이트를 글자로 쓸 때의 비트 수 어림값(드문 기호라 길다).
const UNSEEN_LITERAL_BITS: u8 = 12;
/// 첫 블록에서 길이 코드·거리 코드의 비트 수 어림값. 아직 아는 것이 없으므로 고정 Huffman 코드와 같게 둔다.
const FIRST_LENGTH_BITS: u8 = 7;
const FIRST_DIST_BITS: u8 = 5;
/// 앞 블록에서 쓰이지 않은 길이 코드·거리 코드의 비트 수 어림값. 드물게 쓰는 기호는 코드가 길어지므로 넉넉히 잡는다.
const UNSEEN_LENGTH_BITS: u8 = 10;
const UNSEEN_DIST_BITS: u8 = 9;

/// 기호 하나를 쓰는 데 드는 비트 수의 어림값. 일치로 쓸지 글자들로 쓸지 견줄 때 쓴다.
///
/// 블록을 쓸 때마다 그 블록의 실제 코드 길이로 고쳐서 다음 블록에 쓴다. 잡음이 많은 영상의 필터 출력처럼
/// 글자가 짧은 코드로 나가는 자료에서는 짧은 일치가 오히려 손해라는 것을 이 값으로 가려낸다.
struct Costs {
    /// 글자 → 비트 수.
    lit: [u8; 256],
    /// (일치 길이 - 3) → 길이 코드와 추가 비트를 더한 비트 수.
    len: [u8; 256],
    /// 거리 코드 번호 → 거리 코드와 추가 비트를 더한 비트 수.
    dist: [u8; NUM_DIST],
}

impl Costs {
    /// 입력 앞부분의 바이트 분포로 첫 블록에 쓸 어림값을 만든다.
    fn from_sample(sample: &[u8]) -> Self {
        let mut freq = [0u32; 256];
        for &b in sample {
            freq[usize::from(b)] += 1;
        }
        let mut lens = [0u8; 256];
        build_lengths(&freq, 15, &mut lens);
        let mut costs = Costs {
            lit: [0; 256],
            len: [0; 256],
            dist: [0; NUM_DIST],
        };
        costs.update(
            &freq,
            &lens,
            &[0; NUM_DIST],
            &[0; NUM_DIST],
            FIRST_LENGTH_BITS,
            FIRST_DIST_BITS,
        );
        costs
    }

    /// 방금 쓴 블록의 빈도와 코드 길이로 어림값을 고친다.
    ///
    /// `lit_freq`와 `lit_len`은 글자 256개만 있거나(길이 코드 정보 없음) 글자·길이 기호 286개 이상이 있다.
    /// 그 블록에서 쓰이지 않은 길이 코드·거리 코드는 `unseen_length`·`unseen_dist`비트로 본다.
    fn update(
        &mut self,
        lit_freq: &[u32],
        lit_len: &[u8],
        dist_freq: &[u32; NUM_DIST],
        dist_len: &[u8; NUM_DIST],
        unseen_length: u8,
        unseen_dist: u8,
    ) {
        for (b, cost) in self.lit.iter_mut().enumerate() {
            let used = lit_freq.get(b).is_some_and(|&f| f > 0);
            *cost = match lit_len.get(b) {
                Some(&l) if used && l > 0 => l,
                _ => UNSEEN_LITERAL_BITS,
            };
        }
        for (low, cost) in self.len.iter_mut().enumerate() {
            let code = usize::from(LENGTH_CODE[low]);
            let used = lit_freq.get(257 + code).is_some_and(|&f| f > 0);
            let base = match lit_len.get(257 + code) {
                Some(&l) if used && l > 0 => l,
                _ => unseen_length,
            };
            *cost = base + LENGTH_EXTRA[code];
        }
        for (code, cost) in self.dist.iter_mut().enumerate() {
            let base = if dist_freq[code] > 0 && dist_len[code] > 0 {
                dist_len[code]
            } else {
                unseen_dist
            };
            *cost = base + DIST_EXTRA[code];
        }
    }
}

/// 코드 길이 열을 반복 기호(16·17·18)로 줄여 `out`에 (기호, 추가 비트 값)으로 덧붙이고 기호 빈도를 센다.
fn rle_lengths(
    lens: &[u8],
    out: &mut [(u8, u8); NUM_LITLEN + NUM_DIST],
    out_len: &mut usize,
    freq: &mut [u32; NUM_CODELEN],
) {
    let mut push = |sym: u8, extra: u8| {
        if let Some(slot) = out.get_mut(*out_len) {
            *slot = (sym, extra);
            *out_len += 1;
            freq[usize::from(sym)] += 1;
        }
    };
    let mut i = 0;
    while i < lens.len() {
        let value = lens[i];
        let mut run = 1;
        while i + run < lens.len() && lens[i + run] == value {
            run += 1;
        }
        i += run;
        if value == 0 {
            while run >= 11 {
                let take = run.min(138);
                push(18, (take - 11) as u8);
                run -= take;
            }
            if run >= 3 {
                push(17, (run - 3) as u8);
                run = 0;
            }
        } else {
            push(value, 0);
            run -= 1;
            while run >= 3 {
                let take = run.min(6);
                push(16, (take - 3) as u8);
                run -= take;
            }
        }
        for _ in 0..run {
            push(value, 0);
        }
    }
}

// ---------------------------------------------------------------------------
// 블록 쓰기
// ---------------------------------------------------------------------------

/// `raw`를 무압축 블록으로 쓴다. 65535바이트를 넘으면 여러 블록으로 나눈다. 빈 `raw`도 블록 하나를 쓴다.
fn write_stored(w: &mut BitWriter, raw: &[u8], is_final: bool) {
    let mut rest = raw;
    loop {
        let take = rest.len().min(MAX_STORED);
        let (chunk, tail) = rest.split_at(take);
        let last = tail.is_empty();
        w.put(u32::from(is_final && last), 1);
        w.put(0, 2);
        w.align();
        let len = take as u16;
        w.put_bytes(&len.to_le_bytes());
        w.put_bytes(&(!len).to_le_bytes());
        w.put_bytes(chunk);
        rest = tail;
        if last {
            break;
        }
    }
}

/// `len`바이트를 무압축 블록으로 쓸 때의 비트 수. `pending`은 지금 바이트에 이미 쓴 비트 수(0~7).
fn stored_cost_bits(pending: u32, len: usize) -> u64 {
    let len = len as u64;
    let blocks = len.div_ceil(MAX_STORED as u64).max(1);
    // 첫 블록: 머리 3비트 뒤 바이트 경계까지 채운다. 그 뒤 블록은 바이트 경계에서 시작하므로 머리가 꼭 1바이트다.
    let first_head = u64::from((pending + 3).div_ceil(8) * 8 - pending);
    first_head + (blocks - 1) * 8 + blocks * 32 + len * 8
}

/// 기호들을 주어진 코드로 쓰고 블록 끝 기호를 붙인다.
fn write_symbols(w: &mut BitWriter, syms: &[u32], c: &Codes) {
    for &s in syms {
        let low = (s & 0xFF) as usize;
        let dist = (s >> 8) as usize;
        if dist == 0 {
            w.put(u32::from(c.lit_code[low]), u32::from(c.lit_len[low]));
        } else {
            let lc = usize::from(LENGTH_CODE[low]);
            let sym = 257 + lc;
            w.put(u32::from(c.lit_code[sym]), u32::from(c.lit_len[sym]));
            let extra = u32::from(LENGTH_EXTRA[lc]);
            if extra > 0 {
                let over = low + MIN_MATCH - usize::from(LENGTH_BASE[lc]);
                w.put(over as u32, extra);
            }
            let dc = dist_code(dist);
            w.put(u32::from(c.dist_code[dc]), u32::from(c.dist_len[dc]));
            let extra = u32::from(DIST_EXTRA[dc]);
            if extra > 0 {
                let over = dist - usize::from(DIST_BASE[dc]);
                w.put(over as u32, extra);
            }
        }
    }
    w.put(
        u32::from(c.lit_code[END_OF_BLOCK]),
        u32::from(c.lit_len[END_OF_BLOCK]),
    );
}

/// 블록 하나를 가장 작은 방식으로 쓴다.
///
/// - `syms`: 블록의 기호들(낮은 8비트는 글자 또는 길이-3, 그 위는 거리. 거리 0이면 글자).
/// - `lit_freq`·`dist_freq`: 그 기호들의 빈도(블록 끝 기호는 여기서 더한다).
/// - `raw`: 이 블록이 나타내는 원문 바이트(무압축으로 쓸 때 필요하다).
/// - `costs`: 이 블록의 코드 길이로 고쳐 둔다(다음 블록의 일치 판단에 쓴다).
#[allow(clippy::too_many_arguments)]
fn write_block(
    w: &mut BitWriter,
    syms: &[u32],
    lit_freq: &mut [u32; NUM_LITLEN],
    dist_freq: &[u32; NUM_DIST],
    raw: &[u8],
    is_final: bool,
    fixed: &Codes,
    costs: &mut Costs,
) {
    lit_freq[END_OF_BLOCK] = 1;

    let mut dynamic = Codes::zeroed();
    build_lengths(&lit_freq[..], 15, &mut dynamic.lit_len[..NUM_LITLEN]);
    build_lengths(&dist_freq[..], 15, &mut dynamic.dist_len);
    costs.update(
        &lit_freq[..],
        &dynamic.lit_len,
        dist_freq,
        &dynamic.dist_len,
        UNSEEN_LENGTH_BITS,
        UNSEEN_DIST_BITS,
    );

    // 뒤쪽의 쓰이지 않는 코드는 머리에 적지 않는다.
    let mut hlit = NUM_LITLEN;
    while hlit > 257 && dynamic.lit_len[hlit - 1] == 0 {
        hlit -= 1;
    }
    let mut hdist = NUM_DIST;
    while hdist > 1 && dynamic.dist_len[hdist - 1] == 0 {
        hdist -= 1;
    }

    let mut rle = [(0u8, 0u8); NUM_LITLEN + NUM_DIST];
    let mut rle_len = 0usize;
    let mut cl_freq = [0u32; NUM_CODELEN];
    rle_lengths(
        &dynamic.lit_len[..hlit],
        &mut rle,
        &mut rle_len,
        &mut cl_freq,
    );
    rle_lengths(
        &dynamic.dist_len[..hdist],
        &mut rle,
        &mut rle_len,
        &mut cl_freq,
    );
    let mut cl_len = [0u8; NUM_CODELEN];
    build_lengths(&cl_freq, 7, &mut cl_len);
    let mut cl_code = [0u16; NUM_CODELEN];
    gen_codes(&cl_len, &mut cl_code);
    let mut hclen = NUM_CODELEN;
    while hclen > 4 && cl_len[CODELEN_ORDER[hclen - 1]] == 0 {
        hclen -= 1;
    }

    // 세 방식의 비트 수를 정확히 센다.
    let mut extra_bits = 0u64;
    for (code, &extra) in LENGTH_EXTRA.iter().enumerate() {
        extra_bits += u64::from(lit_freq[257 + code]) * u64::from(extra);
    }
    for (code, &extra) in DIST_EXTRA.iter().enumerate() {
        extra_bits += u64::from(dist_freq[code]) * u64::from(extra);
    }
    let mut dynamic_bits = 3 + 5 + 5 + 4 + 3 * hclen as u64 + extra_bits;
    for (sym, &f) in cl_freq.iter().enumerate() {
        dynamic_bits += u64::from(f) * u64::from(cl_len[sym]);
    }
    dynamic_bits +=
        u64::from(cl_freq[16]) * 2 + u64::from(cl_freq[17]) * 3 + u64::from(cl_freq[18]) * 7;
    let mut fixed_bits = 3 + extra_bits;
    for (sym, &f) in lit_freq.iter().enumerate() {
        dynamic_bits += u64::from(f) * u64::from(dynamic.lit_len[sym]);
        fixed_bits += u64::from(f) * u64::from(fixed.lit_len[sym]);
    }
    for (sym, &f) in dist_freq.iter().enumerate() {
        dynamic_bits += u64::from(f) * u64::from(dynamic.dist_len[sym]);
        fixed_bits += u64::from(f) * u64::from(fixed.dist_len[sym]);
    }
    let stored_bits = stored_cost_bits(w.pending_bits(), raw.len());

    if stored_bits <= fixed_bits && stored_bits <= dynamic_bits {
        write_stored(w, raw, is_final);
    } else if fixed_bits <= dynamic_bits {
        w.put(u32::from(is_final), 1);
        w.put(1, 2);
        write_symbols(w, syms, fixed);
    } else {
        w.put(u32::from(is_final), 1);
        w.put(2, 2);
        w.put((hlit - 257) as u32, 5);
        w.put((hdist - 1) as u32, 5);
        w.put((hclen - 4) as u32, 4);
        for &sym in &CODELEN_ORDER[..hclen] {
            w.put(u32::from(cl_len[sym]), 3);
        }
        for &(sym, extra) in &rle[..rle_len] {
            let s = usize::from(sym);
            w.put(u32::from(cl_code[s]), u32::from(cl_len[s]));
            match sym {
                16 => w.put(u32::from(extra), 2),
                17 => w.put(u32::from(extra), 3),
                18 => w.put(u32::from(extra), 7),
                _ => {}
            }
        }
        gen_codes(&dynamic.lit_len, &mut dynamic.lit_code);
        gen_codes(&dynamic.dist_len, &mut dynamic.dist_code);
        write_symbols(w, syms, &dynamic);
    }
}

// ---------------------------------------------------------------------------
// LZ77
// ---------------------------------------------------------------------------

/// 0으로 채운 고정 크기 표를 힙에 만든다.
fn zeroed_table<const N: usize>() -> Box<[u16; N]> {
    match vec![0u16; N].into_boxed_slice().try_into() {
        Ok(table) => table,
        Err(_) => unreachable!("길이가 N인 벡터에서 만들었으므로 실패하지 않는다"),
    }
}

/// 두 조각이 앞에서부터 몇 바이트 같은지 센다. 짧은 쪽 길이까지만 본다.
#[inline(always)]
fn common_prefix(a: &[u8], b: &[u8]) -> usize {
    let max = a.len().min(b.len());
    let mut n = 0;
    while n + 8 <= max {
        let (Some(x), Some(y)) = (a[n..].first_chunk::<8>(), b[n..].first_chunk::<8>()) else {
            break;
        };
        let diff = u64::from_le_bytes(*x) ^ u64::from_le_bytes(*y);
        if diff != 0 {
            return n + (diff.trailing_zeros() / 8) as usize;
        }
        n += 8;
    }
    while n < max && a[n] == b[n] {
        n += 1;
    }
    n
}

struct Deflater<'a, 'w> {
    data: &'a [u8],
    w: &'w mut BitWriter,
    /// 세 바이트 해시 → 그 해시를 가진 가장 최근 위치(아래 16비트). 길이 3인 일치를 찾는 데만 쓴다.
    head3: Box<[u16; HASH3_SIZE]>,
    /// 네 바이트 해시 → 그 해시를 가진 가장 최근 위치(아래 16비트). 길이 4 이상인 일치의 사슬 머리다.
    head4: Box<[u16; HASH4_SIZE]>,
    /// (위치 & 창 마스크) → 같은 네 바이트 해시를 가진 바로 앞 위치(아래 16비트).
    prev: Box<[u16; WINDOW_SIZE]>,
    /// 지금 블록의 기호들.
    syms: Vec<u32>,
    lit_freq: [u32; NUM_LITLEN],
    dist_freq: [u32; NUM_DIST],
    /// 지금 블록이 시작하는 입력 위치.
    block_start: usize,
    /// 해시를 계산할 수 있는(뒤에 4바이트가 있는) 위치의 끝. 그 뒤의 세 바이트는 일치를 찾지 않는다.
    hash_end: usize,
    fixed: Codes,
    costs: Costs,
}

impl<'a, 'w> Deflater<'a, 'w> {
    fn new(data: &'a [u8], w: &'w mut BitWriter) -> Self {
        Deflater {
            data,
            w,
            head3: zeroed_table(),
            head4: zeroed_table(),
            prev: zeroed_table(),
            syms: Vec::with_capacity(BLOCK_SYMBOLS + MAX_SKIP as usize + 1),
            lit_freq: [0; NUM_LITLEN],
            dist_freq: [0; NUM_DIST],
            block_start: 0,
            hash_end: data.len().saturating_sub(3),
            fixed: Codes::fixed(),
            costs: Costs::from_sample(&data[..data.len().min(COST_SAMPLE)]),
        }
    }

    /// `pos`에서 찾은 일치(길이 `len`, 거리 `dist`)가 같은 바이트들을 글자로 쓰는 것보다 싼지 어림한다.
    #[inline(always)]
    fn worth_it(&self, pos: usize, len: usize, dist: usize) -> bool {
        let match_bits = u32::from(self.costs.len[(len - MIN_MATCH) & 255])
            + u32::from(self.costs.dist[dist_code(dist)]);
        let mut literal_bits = 0u32;
        for &b in &self.data[pos..pos + len] {
            literal_bits += u32::from(self.costs.lit[usize::from(b)]);
            if literal_bits > match_bits {
                return true;
            }
        }
        false
    }

    /// `pos`를 두 해시 표에 넣고, 그 전까지 머리였던 값 (세 바이트 해시, 네 바이트 해시)을 돌려준다.
    /// `pos < hash_end`여야 한다.
    ///
    /// 표에는 위치의 아래 16비트만 둔다. 오래된 값이 엉뚱한 위치를 가리킬 수 있지만,
    /// 후보는 늘 실제 바이트를 비교해 확인하므로 결과가 틀리지는 않는다.
    #[inline(always)]
    fn insert(&mut self, pos: usize) -> (u16, u16) {
        let pos16 = pos as u16;
        let Some(bytes) = self.data[pos..].first_chunk::<4>() else {
            // 뒤에 4바이트가 없으면 넣지 않는다. 자기 자신을 돌려주면 거리 0이 되어 후보로 쓰이지 않는다.
            return (pos16, pos16);
        };
        let v = u32::from_le_bytes(*bytes);
        let h3 = ((v << 8).wrapping_mul(HASH_MULTIPLIER) >> (32 - HASH3_BITS)) as usize;
        let h4 = (v.wrapping_mul(HASH_MULTIPLIER) >> (32 - HASH4_BITS)) as usize;
        let old3 = self.head3[h3 & (HASH3_SIZE - 1)];
        self.head3[h3 & (HASH3_SIZE - 1)] = pos16;
        let old4 = self.head4[h4 & (HASH4_SIZE - 1)];
        self.head4[h4 & (HASH4_SIZE - 1)] = pos16;
        self.prev[pos & WINDOW_MASK] = old4;
        (old3, old4)
    }

    /// `pos`에서 시작하는 가장 긴 일치를 찾는다. `pos < hash_end`여야 한다.
    ///
    /// `heads`는 `insert(pos)`가 돌려준 값이다. `min_len`보다 긴 일치만 찾으며,
    /// 찾으면 (길이, 거리), 못 찾으면 (`min_len`, 0)을 돌려준다.
    /// 길이가 같으면 가까운 쪽을 고른다(거리 코드가 짧다).
    #[inline(always)]
    fn longest_match(
        &self,
        pos: usize,
        heads: (u16, u16),
        min_len: usize,
        max_chain: u32,
        nice_len: usize,
    ) -> (usize, usize) {
        let data = self.data;
        let max_len = (data.len() - pos).min(MAX_MATCH);
        if min_len >= max_len || max_len < 4 {
            return (min_len, 0);
        }
        let max_dist = pos.min(WINDOW_SIZE);
        let cur = &data[pos..pos + max_len];
        let nice = nice_len.min(max_len);
        let pos16 = pos as u16;
        let mut best_len = min_len;
        let mut best_dist = 0usize;

        // 길이 3: 같은 세 바이트가 나온 가장 가까운 자리 하나만 본다.
        if best_len < MIN_MATCH {
            let dist = usize::from(pos16.wrapping_sub(heads.0));
            if dist != 0 && dist <= max_dist && data[pos - dist..pos - dist + 3] == cur[..3] {
                best_len = MIN_MATCH;
                best_dist = dist;
            }
        }

        // 길이 4 이상: 네 바이트 해시 사슬을 가까운 자리부터 따라간다.
        let mut chain = max_chain;
        let mut last_dist = 0usize;
        let mut dist = usize::from(pos16.wrapping_sub(heads.1));
        // 사슬을 따라갈수록 거리가 늘어나야 한다. 그렇지 않으면 덮어쓰인 칸이므로 멈춘다.
        while dist > last_dist && dist <= max_dist {
            let cand = pos - dist;
            let other = &data[cand..cand + max_len];
            // 지금까지의 최고 길이를 넘으려면 그 자리까지의 네 바이트가 같아야 한다. 다르면 길이를 재 볼 것도 없다.
            // (best_len < max_len이고 max_len >= 4이므로 tail + 4 <= max_len이다.)
            let tail = best_len.max(3) - 3;
            if other[tail..tail + 4] == cur[tail..tail + 4] {
                let len = common_prefix(cur, other);
                if len > best_len {
                    best_len = len;
                    best_dist = dist;
                    if len >= nice {
                        break;
                    }
                }
            }
            chain -= 1;
            if chain == 0 {
                break;
            }
            last_dist = dist;
            dist = usize::from(pos16.wrapping_sub(self.prev[cand & WINDOW_MASK]));
        }
        (best_len, best_dist)
    }

    #[inline(always)]
    fn tally_literal(&mut self, byte: u8) {
        self.syms.push(u32::from(byte));
        self.lit_freq[usize::from(byte)] += 1;
    }

    #[inline(always)]
    fn tally_match(&mut self, len: usize, dist: usize) {
        let low = len - MIN_MATCH;
        self.syms.push(((dist as u32) << 8) | low as u32);
        self.lit_freq[257 + usize::from(LENGTH_CODE[low & 255])] += 1;
        self.dist_freq[dist_code(dist)] += 1;
    }

    /// 지금까지 모은 기호를 블록 하나로 쓴다. `end`는 이 블록이 나타내는 입력의 끝 위치다.
    fn flush_block(&mut self, end: usize, is_final: bool) {
        let data = self.data;
        let raw = &data[self.block_start..end];
        write_block(
            self.w,
            &self.syms,
            &mut self.lit_freq,
            &self.dist_freq,
            raw,
            is_final,
            &self.fixed,
            &mut self.costs,
        );
        self.syms.clear();
        self.lit_freq = [0; NUM_LITLEN];
        self.dist_freq = [0; NUM_DIST];
        self.block_start = end;
    }

    /// 탐욕 일치: 찾은 일치를 바로 쓴다.
    fn run_greedy(&mut self, p: &Params) {
        let n = self.data.len();
        let mut pos = 0;
        // 쓸 만한 일치 없이 연달아 지나간 위치 수.
        let mut misses = 0u32;
        while pos < n {
            let mut len = 0;
            let mut dist = 0;
            if pos < self.hash_end {
                let heads = self.insert(pos);
                (len, dist) =
                    self.longest_match(pos, heads, MIN_MATCH - 1, p.max_chain, p.nice_len);
                if dist != 0 && !self.worth_it(pos, len, dist) {
                    dist = 0;
                }
            }
            if dist != 0 {
                misses = 0;
                self.tally_match(len, dist);
                if len <= p.max_lazy {
                    let stop = (pos + len).min(self.hash_end);
                    for q in pos + 1..stop {
                        self.insert(q);
                    }
                }
                pos += len;
            } else {
                self.tally_literal(self.data[pos]);
                pos += 1;
                // 일치가 오래 나오지 않으면 다음 몇 바이트는 찾아보지 않고 글자로 내보낸다.
                misses = misses.saturating_add(1);
                let skip = (misses >> p.skip_shift).min(MAX_SKIP) as usize;
                let stop = (pos + skip).min(n);
                while pos < stop {
                    self.tally_literal(self.data[pos]);
                    pos += 1;
                }
            }
            if self.syms.len() >= BLOCK_SYMBOLS {
                let done = pos >= n;
                self.flush_block(pos, done);
                if done {
                    return;
                }
            }
        }
        self.flush_block(n, true);
    }

    /// lazy 일치: 앞 위치에서 찾은 일치를 쓰기 전에 지금 위치에서 더 긴 일치가 있는지 본다.
    fn run_lazy(&mut self, p: &Params) {
        let n = self.data.len();
        let mut pos = 0;
        // 앞 위치(pos-1)에서 찾은 일치. 길이가 MIN_MATCH보다 짧으면 일치가 없다는 뜻이다.
        let mut prev_len = MIN_MATCH - 1;
        let mut prev_dist = 0;
        // 앞 위치의 바이트를 아직 내보내지 않았는지.
        let mut pending = false;
        // 쓸 만한 일치 없이 연달아 지나간 위치 수.
        let mut misses = 0u32;
        while pos < n {
            let mut cur_len = MIN_MATCH - 1;
            let mut cur_dist = 0;
            if pos < self.hash_end {
                let heads = self.insert(pos);
                if prev_len < p.max_lazy {
                    let chain = if prev_len >= p.good_len {
                        (p.max_chain >> 2).max(1)
                    } else {
                        p.max_chain
                    };
                    let (len, dist) = self.longest_match(pos, heads, prev_len, chain, p.nice_len);
                    if dist != 0 && self.worth_it(pos, len, dist) {
                        cur_len = len;
                        cur_dist = dist;
                    }
                }
            }
            if prev_len >= MIN_MATCH && cur_len <= prev_len {
                // 지금 위치에서 더 긴 일치가 없으니 앞 위치의 일치를 쓴다.
                misses = 0;
                self.tally_match(prev_len, prev_dist);
                let end = pos - 1 + prev_len;
                // pos-1과 pos는 이미 해시에 넣었다. 일치가 덮는 나머지 위치를 넣는다.
                let stop = end.min(self.hash_end);
                for q in pos + 1..stop {
                    self.insert(q);
                }
                pos = end;
                prev_len = MIN_MATCH - 1;
                pending = false;
                if self.syms.len() >= BLOCK_SYMBOLS {
                    let done = pos >= n;
                    self.flush_block(pos, done);
                    if done {
                        return;
                    }
                }
            } else if pending {
                // 앞 위치는 글자로 내보내고, 지금 위치의 일치를 다음 차례로 미룬다.
                self.tally_literal(self.data[pos - 1]);
                prev_len = cur_len;
                prev_dist = cur_dist;
                pos += 1;
                if cur_len < MIN_MATCH {
                    // 지금 위치(pos-1)에도 일치가 없으니 이 바이트는 글자로 나갈 것이 정해졌다.
                    // 일치가 오래 나오지 않았으면 그 뒤 몇 바이트도 찾아보지 않고 글자로 내보낸다.
                    misses = misses.saturating_add(1);
                    let mut skip = (misses >> p.skip_shift).min(MAX_SKIP);
                    while skip > 0 && pos < n {
                        self.tally_literal(self.data[pos - 1]);
                        // 찾아보지는 않아도 해시에는 넣어 둔다. 뒤에서 이 구간을 가리키는 일치를 놓치지 않기 위해서다.
                        if pos < self.hash_end {
                            self.insert(pos);
                        }
                        pos += 1;
                        skip -= 1;
                    }
                }
                if self.syms.len() >= BLOCK_SYMBOLS {
                    // 방금 내보낸 글자까지가 이 블록이다(pos-1의 바이트는 아직 남아 있다).
                    self.flush_block(pos - 1, false);
                }
            } else {
                pending = true;
                prev_len = cur_len;
                prev_dist = cur_dist;
                pos += 1;
            }
        }
        if pending {
            // 입력 끝의 한 바이트에서는 길이 3 이상의 일치가 나올 수 없으므로 글자로 내보낸다.
            self.tally_literal(self.data[n - 1]);
        }
        self.flush_block(n, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn length_and_distance_code_tables_match_the_definition() {
        for len in MIN_MATCH..=MAX_MATCH {
            let code = usize::from(LENGTH_CODE[len - MIN_MATCH]);
            let base = usize::from(LENGTH_BASE[code]);
            let span = 1usize << LENGTH_EXTRA[code];
            assert!(len >= base && len < base + span, "길이 {len} → 코드 {code}");
            if len == 258 {
                assert_eq!(code, 28);
            }
        }
        for dist in 1..=WINDOW_SIZE {
            let code = dist_code(dist);
            let base = usize::from(DIST_BASE[code]);
            let span = 1usize << DIST_EXTRA[code];
            assert!(
                dist >= base && dist < base + span,
                "거리 {dist} → 코드 {code}"
            );
        }
    }

    /// 코드 길이들의 Kraft 합을 2^15 단위로 돌려준다(빈틈없는 코드면 2^15).
    fn kraft(lens: &[u8]) -> u32 {
        lens.iter()
            .filter(|&&l| l > 0)
            .map(|&l| 1u32 << (15 - u32::from(l)))
            .sum()
    }

    fn cost(freqs: &[u32], lens: &[u8]) -> u64 {
        freqs
            .iter()
            .zip(lens)
            .map(|(&f, &l)| u64::from(f) * u64::from(l))
            .sum()
    }

    /// 길이 제한이 없는 Huffman 코드의 총 비트 수(가장 가벼운 둘을 거듭 합치는 정의 그대로).
    fn huffman_cost(freqs: &[u32]) -> u64 {
        let mut weights: Vec<u64> = freqs
            .iter()
            .filter(|&&f| f > 0)
            .map(|&f| u64::from(f))
            .collect();
        let mut total = 0;
        while weights.len() > 1 {
            weights.sort_unstable_by(|a, b| b.cmp(a));
            let a = weights.pop().unwrap_or(0);
            let b = weights.pop().unwrap_or(0);
            total += a + b;
            weights.push(a + b);
        }
        total
    }

    /// 테스트용 고정 시드 난수(xorshift64*).
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
    }

    #[test]
    fn build_lengths_known_small_case() {
        let freqs = [1u32, 1, 2, 4];
        let mut lens = [0u8; 4];
        build_lengths(&freqs, 3, &mut lens);
        assert_eq!(lens, [3, 3, 2, 1]);
        // 제한을 2로 줄이면 모두 2비트가 된다.
        build_lengths(&freqs, 2, &mut lens);
        assert_eq!(lens, [2, 2, 2, 2]);
    }

    #[test]
    fn build_lengths_forces_two_codes() {
        let mut lens = [9u8; 30];
        build_lengths(&[0u32; 30], 15, &mut lens);
        assert_eq!(&lens[..3], &[1, 1, 0]);
        assert!(lens[2..].iter().all(|&l| l == 0));

        let mut freqs = [0u32; 30];
        freqs[7] = 5;
        build_lengths(&freqs, 15, &mut lens);
        assert_eq!(lens[0], 1);
        assert_eq!(lens[7], 1);
        assert_eq!(kraft(&lens), 1 << 15);

        let mut freqs = [0u32; 30];
        freqs[0] = 5;
        build_lengths(&freqs, 15, &mut lens);
        assert_eq!(&lens[..3], &[1, 1, 0]);
    }

    #[test]
    fn build_lengths_is_complete_limited_and_optimal_when_unconstrained() {
        let mut rng = Rng(0x1234_5678_9ABC_DEF1);
        for round in 0..300 {
            let n = 2 + (rng.next() % 285) as usize;
            let mut freqs = vec![0u32; n];
            let shape = round % 4;
            for f in freqs.iter_mut() {
                let r = rng.next();
                *f = match shape {
                    0 => (r % 1000) as u32,
                    1 => 1 << (r % 20),
                    2 => u32::from(r.is_multiple_of(3)) * (1 + (r % 7) as u32),
                    _ => 1 + (r % 3) as u32,
                };
            }
            let used = freqs.iter().filter(|&&f| f > 0).count();
            for limit in [15usize, 9, 7] {
                if used > (1 << limit) {
                    continue;
                }
                let mut lens = vec![0u8; n];
                build_lengths(&freqs, limit, &mut lens);
                assert!(lens.iter().all(|&l| usize::from(l) <= limit));
                for (f, l) in freqs.iter().zip(&lens) {
                    if used >= 2 {
                        assert_eq!(*f > 0, *l > 0);
                    }
                }
                assert_eq!(kraft(&lens), 1 << 15, "round {round} limit {limit}");
                if used >= 2 {
                    let free = huffman_cost(&freqs);
                    let got = cost(&freqs, &lens);
                    assert!(got >= free);
                    // 제한에 걸리지 않는 경우(최적 코드의 최대 길이가 제한 이하)에는 Huffman과 같아야 한다.
                    let mut unlimited = vec![0u8; n];
                    build_lengths(&freqs, 15, &mut unlimited);
                    let longest = unlimited.iter().copied().max().unwrap_or(0);
                    if usize::from(longest) <= limit && cost(&freqs, &unlimited) == free {
                        assert_eq!(got, free, "round {round} limit {limit}");
                    }
                }
            }
        }
    }

    #[test]
    fn build_lengths_limit_binds_on_fibonacci_weights() {
        // 피보나치 빈도는 제한이 없으면 코드 길이가 기호 수만큼 길어진다.
        let mut freqs = [0u32; 30];
        let (mut a, mut b) = (1u32, 1u32);
        for f in freqs.iter_mut() {
            *f = a;
            (a, b) = (b, a + b);
        }
        let mut lens = [0u8; 30];
        build_lengths(&freqs, 15, &mut lens);
        assert_eq!(lens.iter().copied().max(), Some(15));
        assert_eq!(kraft(&lens), 1 << 15);
        // 제한 7(코드 길이 코드와 같은 조건)에서도 빈틈없는 코드가 나온다.
        let mut lens7 = [0u8; 19];
        build_lengths(&freqs[..19], 7, &mut lens7);
        assert_eq!(lens7.iter().copied().max(), Some(7));
        assert_eq!(kraft(&lens7), 1 << 15);
        // 빈도가 큰 기호의 코드가 더 길어지는 일은 없다.
        for i in 1..19 {
            assert!(lens7[i] <= lens7[i - 1]);
        }
    }

    #[test]
    fn gen_codes_are_canonical_and_prefix_free() {
        let lens = [3u8, 3, 3, 3, 3, 2, 4, 4];
        let mut codes = [0u16; 8];
        gen_codes(&lens, &mut codes);
        // RFC 1951 3.2.2의 예: F=00, A=010, ..., G=1110, H=1111 (여기서는 비트를 뒤집어 둔다).
        let want = [0b010u16, 0b011, 0b100, 0b101, 0b110, 0b00, 0b1110, 0b1111];
        for i in 0..8 {
            let l = u32::from(lens[i]);
            assert_eq!(codes[i].reverse_bits() >> (16 - l), want[i]);
        }
    }

    #[test]
    fn fixed_codes_match_rfc_table() {
        let c = Codes::fixed();
        let msb = |code: u16, len: u8| code.reverse_bits() >> (16 - u32::from(len));
        assert_eq!(msb(c.lit_code[0], c.lit_len[0]), 0b0011_0000);
        assert_eq!(msb(c.lit_code[143], c.lit_len[143]), 0b1011_1111);
        assert_eq!(msb(c.lit_code[144], c.lit_len[144]), 0b1_1001_0000);
        assert_eq!(msb(c.lit_code[255], c.lit_len[255]), 0b1_1111_1111);
        assert_eq!(msb(c.lit_code[256], c.lit_len[256]), 0);
        assert_eq!(msb(c.lit_code[279], c.lit_len[279]), 0b001_0111);
        assert_eq!(msb(c.lit_code[280], c.lit_len[280]), 0b1100_0000);
        assert_eq!(msb(c.lit_code[287], c.lit_len[287]), 0b1100_0111);
        assert_eq!(msb(c.dist_code[29], c.dist_len[29]), 29);
    }

    #[test]
    fn rle_lengths_expands_back_to_the_input() {
        let mut rng = Rng(77);
        for _ in 0..200 {
            let n = 1 + (rng.next() % 286) as usize;
            let mut lens = vec![0u8; n];
            let mut i = 0;
            while i < n {
                let v = (rng.next() % 5) as u8 * u8::from(!rng.next().is_multiple_of(3));
                let run = 1 + (rng.next() % 160) as usize;
                for l in lens.iter_mut().skip(i).take(run) {
                    *l = v;
                }
                i += run;
            }
            let mut out = [(0u8, 0u8); NUM_LITLEN + NUM_DIST];
            let mut out_len = 0;
            let mut freq = [0u32; NUM_CODELEN];
            rle_lengths(&lens, &mut out, &mut out_len, &mut freq);
            let mut back: Vec<u8> = Vec::new();
            for &(sym, extra) in &out[..out_len] {
                match sym {
                    16 => {
                        assert!(extra <= 3);
                        let last = *back.last().expect("16 앞에는 길이가 있어야 한다");
                        back.extend(std::iter::repeat_n(last, 3 + usize::from(extra)));
                    }
                    17 => {
                        assert!(extra <= 7);
                        back.extend(std::iter::repeat_n(0, 3 + usize::from(extra)));
                    }
                    18 => {
                        assert!(extra <= 127);
                        back.extend(std::iter::repeat_n(0, 11 + usize::from(extra)));
                    }
                    v => back.push(v),
                }
            }
            assert_eq!(back, lens);
            assert_eq!(freq.iter().sum::<u32>() as usize, out_len);
        }
    }

    #[test]
    fn stored_cost_matches_what_write_stored_emits() {
        for pending in 0..8u32 {
            for len in [
                0usize, 1, 100, 65_534, 65_535, 65_536, 131_070, 131_071, 200_000,
            ] {
                let mut w = BitWriter::with_capacity(16);
                w.put(0, pending);
                let raw = vec![0xA5u8; len];
                write_stored(&mut w, &raw, true);
                let out = w.finish();
                let bits = out.len() as u64 * 8 - u64::from(pending);
                assert_eq!(
                    stored_cost_bits(pending, len),
                    bits,
                    "pending {pending} len {len}"
                );
            }
        }
    }

    #[test]
    fn trivial_streams_have_the_expected_bytes() {
        // 빈 입력: 고정 Huffman 블록에 블록 끝 기호 하나.
        assert_eq!(deflate_raw(b"", Level::Default), [0x03, 0x00]);
        assert_eq!(deflate_raw(b"", Level::Fast), [0x03, 0x00]);
        assert_eq!(deflate_raw(b"", Level::Best), [0x03, 0x00]);
        // 무압축: 끝 표시 + LEN + NLEN + 원문.
        assert_eq!(
            deflate_raw(b"", Level::Store),
            [0x01, 0x00, 0x00, 0xFF, 0xFF]
        );
        assert_eq!(
            deflate_raw(b"abc", Level::Store),
            [0x01, 0x03, 0x00, 0xFC, 0xFF, b'a', b'b', b'c']
        );
        // zlib 포장: 머리 2바이트와 Adler-32(빈 입력은 1).
        assert_eq!(
            zlib_compress(b"", Level::Default),
            [0x78, 0x9C, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01]
        );
        assert_eq!(&zlib_compress(b"", Level::Fast)[..2], &[0x78, 0x01]);
        assert_eq!(&zlib_compress(b"", Level::Store)[..2], &[0x78, 0x01]);
        assert_eq!(&zlib_compress(b"", Level::Best)[..2], &[0x78, 0xDA]);
        // 한 글자 'a'(0x61): 고정 코드 0x30+0x61=0x91(8비트) 뒤에 블록 끝 7비트.
        assert_eq!(deflate_raw(b"a", Level::Default), [0x4B, 0x04, 0x00]);
    }

    #[test]
    fn store_level_splits_at_65535() {
        let data = vec![7u8; 65_536];
        let out = deflate_raw(&data, Level::Store);
        assert_eq!(out.len(), 65_536 + 10);
        assert_eq!(&out[..5], &[0x00, 0xFF, 0xFF, 0x00, 0x00]);
        assert_eq!(
            &out[5 + 65_535..5 + 65_535 + 5],
            &[0x01, 0x01, 0x00, 0xFE, 0xFF]
        );
    }

    #[test]
    fn common_prefix_counts_bytes() {
        let a: Vec<u8> = (0..300u32).map(|i| (i % 251) as u8).collect();
        for cut in [0usize, 1, 7, 8, 9, 15, 16, 17, 63, 64, 100, 257, 258] {
            let mut b = a.clone();
            if cut < b.len() {
                b[cut] ^= 0x40;
            }
            assert_eq!(common_prefix(&a[..258], &b[..258]), cut.min(258));
        }
    }
}
