//! 태그 값 바이트에서 텍스트 꺼내기.
//!
//! v0.1 확인 exe의 `decode_text`를 잇되, 읽기 어려운 글자가 섞였다고 내용을 통째로 버리지 않는다.
//! 읽을 수 없는 글자만 U+FFFD(�)로 바꾸고, 어떤 인코딩으로 읽었는지와 바꾼 글자 수를 함께 돌려준다.

/// 텍스트를 읽은 인코딩.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextEncoding {
    /// 모든 바이트가 0x80 미만.
    Ascii,
    /// 유효한 UTF-8.
    Utf8,
    /// UTF-16 리틀 엔디안(BOM 또는 0 바이트 패턴으로 판별).
    Utf16Le,
    /// UTF-16 빅 엔디안.
    Utf16Be,
    /// UTF-8이 아니어서 바이트를 그대로 살린 대체 읽기(0x80 이상은 Latin-1).
    Latin1,
    /// 대부분 유효한 UTF-8이고, 잘못된 바이트만 Latin-1 글자로 읽은 혼합 읽기.
    /// 몇 곳이었는지는 [`DecodedText::latin1_spots`]에 있다.
    Utf8Mixed,
}

impl TextEncoding {
    /// 화면에 보일 짧은 이름. 혼합 읽기의 곳 수까지 보이려면 [`DecodedText::encoding_label`]을 쓴다.
    pub fn label(self) -> &'static str {
        match self {
            TextEncoding::Ascii => "ASCII",
            TextEncoding::Utf8 => "UTF-8",
            TextEncoding::Utf16Le => "UTF-16LE",
            TextEncoding::Utf16Be => "UTF-16BE",
            TextEncoding::Latin1 => "Latin-1(대체 읽기)",
            TextEncoding::Utf8Mixed => "UTF-8(일부 바이트는 Latin-1로 읽음)",
        }
    }

    /// 인코딩 이름. 혼합 읽기면 Latin-1로 읽은 곳 수를 붙인다. 예: "UTF-8(일부 바이트는 Latin-1로 읽음 2곳)".
    pub fn label_with_spots(self, latin1_spots: usize) -> String {
        match self {
            TextEncoding::Utf8Mixed => {
                format!("UTF-8(일부 바이트는 Latin-1로 읽음 {latin1_spots}곳)")
            }
            other => other.label().to_string(),
        }
    }
}

/// 꺼낸 텍스트와 읽은 방법.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedText {
    /// 꺼낸 텍스트. 줄바꿈(`\r`, `\n`)과 탭은 원문 그대로다.
    pub text: String,
    /// 읽은 인코딩.
    pub encoding: TextEncoding,
    /// U+FFFD로 바꾼 글자 수(잘못된 바이트열, 제어 문자).
    pub replaced: usize,
    /// 혼합 읽기([`TextEncoding::Utf8Mixed`])에서 잘못된 UTF-8 바이트를 Latin-1로 읽은 곳 수. 그 밖에는 0.
    pub latin1_spots: usize,
}

impl DecodedText {
    /// 화면에 보일 인코딩 이름. 혼합 읽기면 곳 수를 붙인다.
    pub fn encoding_label(&self) -> String {
        self.encoding.label_with_spots(self.latin1_spots)
    }
}

/// "읽을 수 있는 텍스트"로 보는 최소 글자 수.
pub const MIN_READABLE_CHARS: usize = 8;

/// 바이트열을 텍스트로 읽는다. 어떤 입력에도 실패하지 않는다.
///
/// 규칙:
/// 1. UTF-16: BOM(FF FE, FE FF)이 있거나, BOM이 없어도 한쪽 자리 바이트가 대부분 0이면 UTF-16으로 읽는다.
/// 2. 유효한 UTF-8이면 UTF-8로 읽는다(UTF-8 BOM은 버린다). 한도에서 잘려 마지막 글자만 깨진 경우도 여기에 든다.
/// 3. UTF-8에 잘못된 바이트가 조금 섞였으면(잘못된 바이트가 비ASCII 바이트의 절반 미만) 혼합 읽기:
///    유효한 UTF-8 구간은 그대로 두고 잘못된 바이트만 Latin-1 글자로 읽는다([`TextEncoding::Utf8Mixed`]).
/// 4. 그 밖에는 바이트를 살리는 대체 읽기: 0x80 이상을 Latin-1 글자로 읽는다.
///
/// 공통 후처리: 줄바꿈과 탭은 보존한다. 끝의 NUL은 버리고, 중간의 NUL(연속된 것은 한 번)은 줄바꿈으로 바꾼다.
/// 그 밖의 제어 문자(C0, DEL, C1)는 U+FFFD로 바꾸고 `replaced`에 센다.
pub fn decode_text(data: &[u8]) -> DecodedText {
    if let Some(rest) = data.strip_prefix(&[0xFF, 0xFE]) {
        return decode_utf16(rest, true);
    }
    if let Some(rest) = data.strip_prefix(&[0xFE, 0xFF]) {
        return decode_utf16(rest, false);
    }
    if let Some(little) = sniff_utf16(data) {
        return decode_utf16(data, little);
    }
    let body = data.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(data);
    match std::str::from_utf8(body) {
        Ok(s) => {
            let encoding = if body.is_ascii() {
                TextEncoding::Ascii
            } else {
                TextEncoding::Utf8
            };
            finish(s.chars(), encoding, 0)
        }
        Err(e) if e.error_len().is_none() => {
            // 끝에서 글자 하나가 잘린 것뿐이다(읽기 한도에서 잘린 값). 앞부분은 UTF-8로 읽는다.
            let valid = std::str::from_utf8(&body[..e.valid_up_to()]).unwrap_or("");
            let mut out = finish(valid.chars(), TextEncoding::Utf8, 1);
            out.text.push('\u{fffd}');
            out
        }
        Err(_) => {
            let invalid = invalid_utf8_bytes(body);
            let non_ascii = body.iter().filter(|b| !b.is_ascii()).count();
            if invalid.saturating_mul(2) >= non_ascii {
                // 대부분이 UTF-8이 아니다: 바이트를 모두 Latin-1 글자로 살린다.
                finish(body.iter().map(|&b| char::from(b)), TextEncoding::Latin1, 0)
            } else {
                decode_mixed(body)
            }
        }
    }
}

/// UTF-8로 훑어 잘못된 바이트 수를 센다. 끝에서 잘린 글자는 세지 않는다.
fn invalid_utf8_bytes(mut rest: &[u8]) -> usize {
    let mut bytes = 0_usize;
    while let Err(e) = std::str::from_utf8(rest) {
        let Some(len) = e.error_len() else {
            break;
        };
        bytes += len;
        rest = rest.get(e.valid_up_to() + len..).unwrap_or(&[]);
    }
    bytes
}

/// 혼합 읽기: 유효한 UTF-8 구간은 그대로, 잘못된 바이트만 Latin-1 글자로 읽는다.
/// Latin-1로 읽은 0x80~0x9F(C1 제어 문자)는 공통 후처리에서 U+FFFD가 된다. 끝에서 잘린 글자는 U+FFFD 하나다.
fn decode_mixed(body: &[u8]) -> DecodedText {
    let mut chars = String::with_capacity(body.len());
    let mut spots = 0_usize;
    let mut cut_at_end = false;
    let mut rest = body;
    loop {
        match std::str::from_utf8(rest) {
            Ok(s) => {
                chars.push_str(s);
                break;
            }
            Err(e) => {
                let (valid, after) = rest.split_at(e.valid_up_to());
                chars.push_str(std::str::from_utf8(valid).unwrap_or(""));
                let Some(len) = e.error_len() else {
                    cut_at_end = true;
                    break;
                };
                let (bad, tail) = after.split_at(len.min(after.len()));
                chars.extend(bad.iter().map(|&b| char::from(b)));
                spots += 1;
                rest = tail;
            }
        }
    }
    let mut out = finish(
        chars.chars(),
        TextEncoding::Utf8Mixed,
        usize::from(cut_at_end),
    );
    if cut_at_end {
        out.text.push('\u{fffd}');
    }
    out.latin1_spots = spots;
    out
}

/// 꺼낸 텍스트가 사람이 읽을 만한지 본다: 공백이 아닌 글자가 8자 이상이고, 글자의 90% 이상이 읽을 수 있는 글자다.
///
/// 대체 읽기(Latin-1)로 읽은 0xA0 이상 글자는 이진 데이터일 가능성이 커서 읽을 수 있는 글자로 치지 않는다.
pub fn looks_readable(decoded: &DecodedText) -> bool {
    let mut total = 0_usize;
    let mut good = 0_usize;
    let mut solid = 0_usize;
    for c in decoded.text.chars() {
        total += 1;
        let ok = match c {
            '\u{fffd}' => false,
            '\r' | '\n' | '\t' | ' ' => true,
            c if c.is_ascii() => true,
            _ => decoded.encoding != TextEncoding::Latin1,
        };
        if ok {
            good += 1;
            if !c.is_whitespace() {
                solid += 1;
            }
        }
    }
    solid >= MIN_READABLE_CHARS && good.saturating_mul(10) >= total.saturating_mul(9)
}

/// BOM 없는 UTF-16인지 0 바이트 패턴으로 본다. 리틀 엔디안이면 `Some(true)`.
///
/// UTF-16으로 적은 영문·숫자는 (글자, 0) 또는 (0, 글자) 쌍이 된다. 끝의 0 채움을 뺀 앞부분(최대 4,096쌍)에서
/// 한쪽 자리의 절반 이상이 0이고 다른 쪽 자리의 0이 10% 이하이면 UTF-16으로 본다.
/// 한글만 있는 BOM 없는 UTF-16은 이 방법으로 알아볼 수 없다.
fn sniff_utf16(data: &[u8]) -> Option<bool> {
    let used = data.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
    // 마지막 글자의 0 바이트 짝까지 넣어 짝수 길이로 맞춘다.
    let used = (used + used % 2).min(data.len());
    if used < 6 {
        return None;
    }
    let pairs = (used / 2).min(4096);
    let mut zero_first = 0_usize;
    let mut zero_second = 0_usize;
    for pair in data[..used].as_chunks::<2>().0.iter().take(pairs) {
        if pair[0] == 0 {
            zero_first += 1;
        }
        if pair[1] == 0 {
            zero_second += 1;
        }
    }
    if zero_second * 2 >= pairs && zero_first * 10 <= pairs {
        Some(true)
    } else if zero_first * 2 >= pairs && zero_second * 10 <= pairs {
        Some(false)
    } else {
        None
    }
}

fn decode_utf16(data: &[u8], little: bool) -> DecodedText {
    let units = data.as_chunks::<2>().0.iter().map(|&b| {
        if little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        }
    });
    let mut bad = 0_usize;
    let mut text: String = char::decode_utf16(units)
        .map(|r| {
            r.unwrap_or_else(|_| {
                bad += 1;
                '\u{fffd}'
            })
        })
        .collect();
    // 짝이 맞지 않는 마지막 바이트: 0이면 채움으로 보고 버리고, 아니면 읽지 못한 글자로 센다.
    let dangling = data.len() % 2 == 1 && data.last().is_some_and(|&b| b != 0);
    if dangling {
        text.push('\u{fffd}');
        bad += 1;
    }
    let encoding = if little {
        TextEncoding::Utf16Le
    } else {
        TextEncoding::Utf16Be
    };
    // U+FFFD는 finish에서 다시 세지 않으므로 여기서 센 값을 넘긴다.
    finish(text.chars(), encoding, bad)
}

/// 공통 후처리. `replaced`에는 이미 U+FFFD로 바꾼 글자 수를 넘긴다.
fn finish(
    chars: impl Iterator<Item = char>,
    encoding: TextEncoding,
    replaced: usize,
) -> DecodedText {
    let mut text = String::new();
    let mut replaced = replaced;
    let mut pending_nul = false;
    let mut at_start = true;
    for c in chars {
        if c == '\0' {
            pending_nul = true;
            continue;
        }
        if at_start {
            at_start = false;
            if c == '\u{feff}' {
                continue;
            }
        }
        if pending_nul {
            // 맨 앞의 NUL은 그냥 버린다. 중간의 NUL 구간은 줄바꿈 하나가 된다.
            if !text.is_empty() {
                text.push('\n');
            }
            pending_nul = false;
        }
        if matches!(c, '\r' | '\n' | '\t') || !c.is_control() {
            text.push(c);
        } else {
            text.push('\u{fffd}');
            replaced += 1;
        }
    }
    DecodedText {
        text,
        encoding,
        replaced,
        latin1_spots: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16le(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    fn utf16be(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_be_bytes).collect()
    }

    /// v0.1 `extracts_utf16_device_metadata`: BOM이 있는 UTF-16 장비 정보를 읽는다.
    #[test]
    fn extracts_utf16_device_metadata() {
        let mut payload = vec![0xff, 0xfe];
        payload.extend(utf16le("CD=12 nm\0"));
        let got = decode_text(&payload);
        assert_eq!(got.text, "CD=12 nm");
        assert_eq!(got.encoding, TextEncoding::Utf16Le);
        assert_eq!(got.replaced, 0);
    }

    #[test]
    fn utf16_big_endian_with_bom_and_hangul() {
        let mut payload = vec![0xfe, 0xff];
        payload.extend(utf16be("조건 A=52°"));
        let got = decode_text(&payload);
        assert_eq!(got.text, "조건 A=52°");
        assert_eq!(got.encoding, TextEncoding::Utf16Be);
    }

    #[test]
    fn utf16_without_bom_is_detected_by_zero_pattern() {
        let le = decode_text(&utf16le("[Beam]\r\nBeam=IBeam\0\0\0"));
        assert_eq!(le.text, "[Beam]\r\nBeam=IBeam");
        assert_eq!(le.encoding, TextEncoding::Utf16Le);
        let be = decode_text(&utf16be("StageT=0.9075"));
        assert_eq!(be.text, "StageT=0.9075");
        assert_eq!(be.encoding, TextEncoding::Utf16Be);
        // 영문 사이에 한글이 조금 섞여도 알아본다.
        let mixed = decode_text(&utf16le("UserText=조건 B lot 12 wafer 03"));
        assert_eq!(mixed.encoding, TextEncoding::Utf16Le);
        assert_eq!(mixed.text, "UserText=조건 B lot 12 wafer 03");
    }

    #[test]
    fn ascii_with_nul_padding_is_not_mistaken_for_utf16() {
        let got = decode_text(b"A\0\0\0\0\0\0\0");
        assert_eq!(
            (got.text.as_str(), got.encoding),
            ("A", TextEncoding::Ascii)
        );
        let got = decode_text(b"AB\0\0\0\0");
        assert_eq!(got.text, "AB");
        let got = decode_text(b"FIB\0");
        assert_eq!(got.text, "FIB");
    }

    #[test]
    fn utf8_keeps_line_breaks_tabs_and_units() {
        let src = "[Stage]\r\nStageT=0.907571 rad\r\n\tµm 한글";
        let got = decode_text(src.as_bytes());
        assert_eq!(got.text, src);
        assert_eq!(got.encoding, TextEncoding::Utf8);
        assert_eq!(got.replaced, 0);
        let bom = decode_text(b"\xEF\xBB\xBFkey=value");
        assert_eq!(bom.text, "key=value");
    }

    #[test]
    fn trailing_nuls_are_dropped_and_inner_nul_runs_become_one_newline() {
        let got = decode_text(b"\0\0first\0\0\0second\0third\0\0");
        assert_eq!(got.text, "first\nsecond\nthird");
        assert_eq!(got.replaced, 0);
        assert_eq!(decode_text(b"\0\0\0").text, "");
        assert_eq!(decode_text(b"").text, "");
    }

    #[test]
    fn invalid_utf8_falls_back_to_latin1_without_dropping_content() {
        // 0xB5(µ), 0xB0(°)는 Latin-1 글자로 살리고, C1 제어 문자 0x85와 C0 제어 문자 0x01은 바꾼다.
        let got = decode_text(b"HFW=20.7 \xB5m tilt=52\xB0 \x85\x01 end");
        assert_eq!(got.encoding, TextEncoding::Latin1);
        assert_eq!(got.text, "HFW=20.7 µm tilt=52° \u{fffd}\u{fffd} end");
        assert_eq!(got.replaced, 2);
    }

    #[test]
    fn mostly_utf8_with_stray_bytes_keeps_the_utf8_text() {
        let mut data = "[User]\r\nUserText=한글 시료\r\nNote=20.7 "
            .as_bytes()
            .to_vec();
        data.push(0xB5);
        data.extend(b"m\r\n");
        let got = decode_text(&data);
        assert_eq!(got.encoding, TextEncoding::Utf8Mixed);
        assert_eq!(got.text, "[User]\r\nUserText=한글 시료\r\nNote=20.7 µm\r\n");
        assert_eq!((got.replaced, got.latin1_spots), (0, 1));
        assert_eq!(
            got.encoding_label(),
            "UTF-8(일부 바이트는 Latin-1로 읽음 1곳)"
        );

        // 잘못된 바이트가 여러 곳이면 곳마다 센다. C1 바이트(0x80~0x9F)는 U+FFFD로 바꾼다.
        let mut data = "조건 A ".as_bytes().to_vec();
        data.extend([0xB0, b' ', 0x85, b' ']);
        data.extend("조건 B 한글".as_bytes());
        let got = decode_text(&data);
        assert_eq!(got.encoding, TextEncoding::Utf8Mixed);
        assert_eq!(got.text, "조건 A ° \u{fffd} 조건 B 한글");
        assert_eq!((got.replaced, got.latin1_spots), (1, 2));

        // 끝에서 잘린 글자도 함께 있으면 그대로 U+FFFD 하나로 센다.
        let mut data = "한글 시료 \u{b5}".as_bytes().to_vec();
        data.insert(0, 0xB5);
        data.extend(&"한".as_bytes()[..2]);
        let got = decode_text(&data);
        assert_eq!(got.encoding, TextEncoding::Utf8Mixed);
        assert_eq!(got.text, "µ한글 시료 µ\u{fffd}");
        assert_eq!((got.replaced, got.latin1_spots), (1, 1));

        // 잘못된 바이트가 비ASCII 바이트의 절반 이상이면 지금처럼 전체를 Latin-1로 읽는다.
        let got = decode_text(b"\xB5\xB5\xB5 \xEA\xB0\x80");
        assert_eq!(got.encoding, TextEncoding::Latin1);
        assert_eq!(got.latin1_spots, 0);
        assert_eq!(got.encoding_label(), "Latin-1(대체 읽기)");
    }

    #[test]
    fn control_characters_are_replaced_in_every_encoding() {
        let got = decode_text(b"a\x07b\x7fc");
        assert_eq!(got.text, "a\u{fffd}b\u{fffd}c");
        assert_eq!(got.replaced, 2);
        let got = decode_text(&utf16le("ab\u{1}cd"));
        assert_eq!(got.text, "ab\u{fffd}cd");
        assert_eq!(got.replaced, 1);
    }

    #[test]
    fn utf8_cut_in_the_middle_of_the_last_character_keeps_the_rest() {
        let full = "측정값=12 nm 한글";
        let bytes = full.as_bytes();
        let got = decode_text(&bytes[..bytes.len() - 1]);
        assert_eq!(got.encoding, TextEncoding::Utf8);
        assert_eq!(got.text, "측정값=12 nm 한\u{fffd}");
        assert_eq!(got.replaced, 1);
    }

    #[test]
    fn broken_utf16_surrogates_and_odd_length_are_counted() {
        let mut data = vec![0xff, 0xfe];
        data.extend(utf16le("ab"));
        data.extend(0xD800_u16.to_le_bytes());
        data.extend(utf16le("cd"));
        data.push(0x41);
        let got = decode_text(&data);
        assert_eq!(got.text, "ab\u{fffd}cd\u{fffd}");
        assert_eq!(got.replaced, 2);
    }

    #[test]
    fn readable_check_accepts_text_and_rejects_binary() {
        assert!(looks_readable(&decode_text(b"Helios 5 UX")));
        assert!(looks_readable(&decode_text(
            "조건 이름과 lot 번호".as_bytes()
        )));
        assert!(!looks_readable(&decode_text(b"short")));
        assert!(!looks_readable(&decode_text(b"       \r\n\t      ")));
        let binary: Vec<u8> = (0..=255).collect();
        assert!(!looks_readable(&decode_text(&binary)));
        let numbers: Vec<u8> = (0_u16..200).flat_map(u16::to_le_bytes).collect();
        assert!(!looks_readable(&decode_text(&numbers)));
        let high: Vec<u8> = (0..64).map(|i| 0xA0 + (i % 0x5F) as u8).collect();
        assert!(!looks_readable(&decode_text(&high)));
    }
}
