//! ZIP 쓰기. Excel xlsx 꾸러미처럼 여러 파일을 한 파일로 묶을 때 쓴다.
//!
//! - 항목은 넣은 순서대로 담긴다(xlsx는 `[Content_Types].xml`을 맨 먼저 넣는다).
//! - 방식은 Stored(그대로)와 Deflate 두 가지다. Deflate로 줄지 않는 내용은 Stored로 담는다.
//! - 이름은 UTF-8로 적고 일반 목적 비트 11(이름이 UTF-8임)을 켠다.
//! - 항목의 시각은 고정값이다(기본 1980-01-01 00:00:00). 같은 내용이면 언제 만들어도 같은 파일이 나오도록
//!   현재 시각을 쓰지 않는다. 필요하면 [`ZipWriter::set_modified`]로 바꾼다.
//! - **ZIP64는 지원하지 않는다.** 항목이 65535개를 넘거나 파일 전체가 4GiB에 이르면 오류를 돌려준다.
//! - 암호화, 여러 디스크로 나누기, 자료 서술자(data descriptor), 추가 필드, 주석은 쓰지 않는다.

use std::borrow::Cow;
use std::collections::BTreeSet;

use crate::EncError;
use crate::deflate::{Level, deflate_raw};
use pg_codec::checksum::crc32;

/// 항목을 담는 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ZipMethod {
    /// 압축하지 않고 그대로 담는다.
    Stored,
    /// Deflate로 압축해 담는다. 압축해도 줄지 않으면 Stored로 담는다.
    Deflate,
}

/// ZIP64 없이 담을 수 있는 최대 항목 수.
const MAX_ENTRIES: usize = 65_535;
/// ZIP64 없이 쓸 수 있는 파일 전체 크기의 한도. 32비트 칸의 0xFFFFFFFF는 ZIP64 표시라서 쓰지 않는다.
const MAX_BYTES: u64 = 0xFFFF_FFFE;
/// 항목 이름의 최대 길이(UTF-8 바이트 수).
const MAX_NAME_BYTES: usize = 65_535;
/// 풀 때 필요한 버전: 2.0(Deflate, 폴더).
const VERSION: u16 = 20;
/// 일반 목적 비트 11: 이름과 주석이 UTF-8이다.
const FLAG_UTF8: u16 = 1 << 11;
const LOCAL_HEADER_LEN: u64 = 30;
const CENTRAL_HEADER_LEN: u64 = 46;
const END_RECORD_LEN: u64 = 22;

struct Entry {
    name: String,
    method: u16,
    time: u16,
    date: u16,
    crc: u32,
    compressed: u32,
    uncompressed: u32,
    offset: u32,
}

/// 메모리 안에서 ZIP 파일을 만든다.
///
/// ```
/// use pg_enc::zip::{ZipMethod, ZipWriter};
/// let mut zip = ZipWriter::new();
/// zip.add("[Content_Types].xml", b"<Types/>", ZipMethod::Deflate)?;
/// zip.add("xl/workbook.xml", b"<workbook/>", ZipMethod::Deflate)?;
/// let bytes = zip.finish()?;
/// assert_eq!(&bytes[..4], b"PK\x03\x04");
/// # Ok::<(), pg_enc::EncError>(())
/// ```
pub struct ZipWriter {
    out: Vec<u8>,
    entries: Vec<Entry>,
    names: BTreeSet<String>,
    /// 지금까지 넣은 항목들이 중앙 디렉터리에서 차지할 바이트 수.
    central_len: u64,
    level: Level,
    time: u16,
    date: u16,
    max_bytes: u64,
    max_entries: usize,
}

impl Default for ZipWriter {
    fn default() -> Self {
        Self::new()
    }
}

impl ZipWriter {
    /// 빈 ZIP을 시작한다. Deflate 수준은 [`Level::Default`], 항목 시각은 1980-01-01 00:00:00이다.
    pub fn new() -> Self {
        Self::with_limits(MAX_BYTES, MAX_ENTRIES)
    }

    /// 한도를 바꿔 만든다(한도 검사를 작은 자료로 시험하기 위한 것).
    fn with_limits(max_bytes: u64, max_entries: usize) -> Self {
        ZipWriter {
            out: Vec::new(),
            entries: Vec::new(),
            names: BTreeSet::new(),
            central_len: 0,
            level: Level::Default,
            time: 0,
            // 1980년 1월 1일
            date: (1 << 5) | 1,
            max_bytes,
            max_entries,
        }
    }

    /// 이 뒤에 넣는 Deflate 항목의 압축 수준을 정한다. [`Level::Store`]를 주면 Deflate 항목도 그대로 담긴다.
    pub fn set_level(&mut self, level: Level) {
        self.level = level;
    }

    /// 이 뒤에 넣는 항목에 적을 수정 시각을 정한다(현지 시각으로 읽힌다).
    ///
    /// - 범위: 1980~2107년, 그 달에 있는 날짜, 0~23시, 0~59분, 0~59초. 초는 ZIP 형식상 2초 단위로 내림된다.
    /// - 범위를 벗어나면 [`EncError::BadParam`]을 돌려주고 시각은 바뀌지 않는다.
    pub fn set_modified(
        &mut self,
        year: u16,
        month: u8,
        day: u8,
        hour: u8,
        minute: u8,
        second: u8,
    ) -> Result<(), EncError> {
        let leap =
            year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
        let days_in_month = match month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if leap => 29,
            2 => 28,
            _ => 0,
        };
        let valid = (1980..=2107).contains(&year)
            && day >= 1
            && day <= days_in_month
            && hour < 24
            && minute < 60
            && second < 60;
        if !valid {
            return Err(EncError::BadParam(format!(
                "ZIP 항목 시각이 범위를 벗어났습니다(1980~2107년의 올바른 날짜와 시각이어야 합니다): \
                 {year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}"
            )));
        }
        self.date = ((year - 1980) << 9) | (u16::from(month) << 5) | u16::from(day);
        self.time = (u16::from(hour) << 11) | (u16::from(minute) << 5) | u16::from(second / 2);
        Ok(())
    }

    /// 지금까지 넣은 항목 수.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// 아직 항목이 하나도 없는지.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 항목 하나를 넣는다.
    ///
    /// - `name`: ZIP 안의 경로. UTF-8이며 폴더는 `/`로 나눈다(예: `xl/worksheets/sheet1.xml`).
    ///   `/`로 끝나는 이름은 폴더 항목이며 내용이 비어 있어야 한다.
    /// - `data`: 항목의 내용.
    /// - `method`: 담는 방식.
    /// - 오류
    ///   - [`EncError::BadName`]: 빈 이름, 역슬래시(`\`)나 NUL 문자가 든 이름, `/`로 시작하는 이름,
    ///     65535바이트를 넘는 이름, 이미 넣은 이름과 같은 이름, 내용이 있는 폴더 항목.
    ///   - [`EncError::TooLarge`]: 항목이 65535개를 넘거나 파일 전체가 4GiB에 이른다.
    ///
    /// 오류가 나면 아무것도 넣지 않은 상태로 남는다.
    pub fn add(&mut self, name: &str, data: &[u8], method: ZipMethod) -> Result<(), EncError> {
        check_name(name)?;
        if name.ends_with('/') && !data.is_empty() {
            return Err(EncError::BadName(format!(
                "'/'로 끝나는 이름은 폴더 항목이라 내용을 넣을 수 없습니다: {name}"
            )));
        }
        if self.names.contains(name) {
            return Err(EncError::BadName(format!(
                "같은 이름의 항목을 이미 넣었습니다: {name}"
            )));
        }
        if self.entries.len() >= self.max_entries {
            return Err(EncError::TooLarge(format!(
                "ZIP 항목이 {}개를 넘습니다. ZIP64는 지원하지 않습니다.",
                self.max_entries
            )));
        }
        let too_big = || {
            EncError::TooLarge(
                "ZIP 파일이 4GiB 한도를 넘습니다. ZIP64는 지원하지 않습니다.".to_string(),
            )
        };
        if data.len() as u64 > self.max_bytes {
            return Err(too_big());
        }

        let (method_code, body): (u16, Cow<'_, [u8]>) = match method {
            ZipMethod::Stored => (0, Cow::Borrowed(data)),
            ZipMethod::Deflate if self.level == Level::Store => (0, Cow::Borrowed(data)),
            ZipMethod::Deflate => {
                let packed = deflate_raw(data, self.level);
                if packed.len() < data.len() {
                    (8, Cow::Owned(packed))
                } else {
                    (0, Cow::Borrowed(data))
                }
            }
        };

        // 이 항목을 넣은 뒤 중앙 디렉터리와 끝 기록까지 붙였을 때의 전체 크기가 한도 안이어야 한다.
        let name_len = name.len() as u64;
        let offset = self.out.len() as u64;
        let central_after = self.central_len + CENTRAL_HEADER_LEN + name_len;
        let total = offset + LOCAL_HEADER_LEN + name_len + body.len() as u64 + central_after;
        if total + END_RECORD_LEN > self.max_bytes {
            return Err(too_big());
        }

        let entry = Entry {
            name: name.to_string(),
            method: method_code,
            time: self.time,
            date: self.date,
            crc: crc32(data),
            compressed: body.len() as u32,
            uncompressed: data.len() as u32,
            offset: offset as u32,
        };
        self.out
            .reserve(LOCAL_HEADER_LEN as usize + name.len() + body.len());
        self.out.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
        push_common_fields(&mut self.out, &entry);
        self.out.extend_from_slice(name.as_bytes());
        self.out.extend_from_slice(&body);

        self.central_len = central_after;
        self.names.insert(entry.name.clone());
        self.entries.push(entry);
        Ok(())
    }

    /// 중앙 디렉터리와 끝 기록을 붙여 ZIP 파일의 바이트를 돌려준다. 항목이 없어도 올바른 빈 ZIP이 된다.
    ///
    /// 크기 한도는 [`ZipWriter::add`]에서 미리 확인하므로 지금은 실패하는 경우가 없지만,
    /// 한도 검사가 어긋났을 때 잘못된 파일을 내지 않도록 다시 확인하고 [`EncError::TooLarge`]를 돌려준다.
    pub fn finish(mut self) -> Result<Vec<u8>, EncError> {
        let central_offset = self.out.len() as u64;
        let count = self.entries.len();
        if count > MAX_ENTRIES || central_offset + self.central_len + END_RECORD_LEN > MAX_BYTES {
            return Err(EncError::TooLarge(
                "ZIP 파일이 한도(65535개, 4GiB)를 넘습니다. ZIP64는 지원하지 않습니다.".to_string(),
            ));
        }
        self.out
            .reserve((self.central_len + END_RECORD_LEN) as usize);
        for entry in &self.entries {
            self.out.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
            // 만든 쪽 버전: 2.0, 운영체제 0(MS-DOS·FAT 속성 체계).
            self.out.extend_from_slice(&VERSION.to_le_bytes());
            push_common_fields(&mut self.out, entry);
            // 주석 길이, 시작 디스크, 내부 속성은 0.
            self.out.extend_from_slice(&[0u8; 6]);
            // 외부 속성: 폴더 항목에는 MS-DOS 폴더 비트를 켠다.
            let attributes: u32 = if entry.name.ends_with('/') { 0x10 } else { 0 };
            self.out.extend_from_slice(&attributes.to_le_bytes());
            self.out.extend_from_slice(&entry.offset.to_le_bytes());
            self.out.extend_from_slice(entry.name.as_bytes());
        }
        let central_size = self.out.len() as u64 - central_offset;

        self.out.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
        // 이 디스크 번호, 중앙 디렉터리가 시작하는 디스크 번호.
        self.out.extend_from_slice(&[0u8; 4]);
        self.out.extend_from_slice(&(count as u16).to_le_bytes());
        self.out.extend_from_slice(&(count as u16).to_le_bytes());
        self.out
            .extend_from_slice(&(central_size as u32).to_le_bytes());
        self.out
            .extend_from_slice(&(central_offset as u32).to_le_bytes());
        // 주석 길이 0.
        self.out.extend_from_slice(&[0u8; 2]);
        Ok(self.out)
    }
}

/// 지역 머리와 중앙 디렉터리 머리에 똑같이 들어가는 칸들:
/// 필요 버전, 비트 표시, 방식, 시각, 날짜, CRC-32, 압축 크기, 원래 크기, 이름 길이, 추가 필드 길이(0).
fn push_common_fields(out: &mut Vec<u8>, entry: &Entry) {
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&FLAG_UTF8.to_le_bytes());
    out.extend_from_slice(&entry.method.to_le_bytes());
    out.extend_from_slice(&entry.time.to_le_bytes());
    out.extend_from_slice(&entry.date.to_le_bytes());
    out.extend_from_slice(&entry.crc.to_le_bytes());
    out.extend_from_slice(&entry.compressed.to_le_bytes());
    out.extend_from_slice(&entry.uncompressed.to_le_bytes());
    out.extend_from_slice(&(entry.name.len() as u16).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
}

fn check_name(name: &str) -> Result<(), EncError> {
    if name.is_empty() {
        return Err(EncError::BadName(
            "ZIP 항목 이름이 비어 있습니다.".to_string(),
        ));
    }
    if name.len() > MAX_NAME_BYTES {
        return Err(EncError::BadName(format!(
            "ZIP 항목 이름이 너무 깁니다({}바이트, 최대 {MAX_NAME_BYTES}바이트).",
            name.len()
        )));
    }
    if name.contains('\\') {
        return Err(EncError::BadName(format!(
            "ZIP 항목 이름에 역슬래시(\\)를 쓸 수 없습니다. 폴더는 '/'로 나눕니다: {name}"
        )));
    }
    if name.contains('\0') {
        return Err(EncError::BadName(
            "ZIP 항목 이름에 NUL 문자를 쓸 수 없습니다.".to_string(),
        ));
    }
    if name.starts_with('/') {
        return Err(EncError::BadName(format!(
            "ZIP 항목 이름은 '/'로 시작할 수 없습니다: {name}"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u16_at(bytes: &[u8], at: usize) -> u16 {
        u16::from_le_bytes([bytes[at], bytes[at + 1]])
    }

    fn u32_at(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
    }

    #[test]
    fn empty_archive_is_just_the_end_record() {
        let out = ZipWriter::new().finish().expect("빈 ZIP");
        assert_eq!(out.len(), 22);
        assert_eq!(&out[..4], b"PK\x05\x06");
        assert!(out[4..].iter().all(|&b| b == 0));
    }

    #[test]
    fn stored_entry_layout() {
        let mut zip = ZipWriter::new();
        zip.add("a.txt", b"hello", ZipMethod::Stored).expect("넣기");
        assert_eq!(zip.len(), 1);
        assert!(!zip.is_empty());
        let out = zip.finish().expect("마무리");
        // 지역 머리 30 + 이름 5 + 내용 5, 중앙 머리 46 + 이름 5, 끝 기록 22.
        assert_eq!(out.len(), 40 + 51 + 22);
        assert_eq!(&out[..4], b"PK\x03\x04");
        assert_eq!(u16_at(&out, 4), 20);
        assert_eq!(u16_at(&out, 6), 0x0800);
        assert_eq!(u16_at(&out, 8), 0);
        assert_eq!(u16_at(&out, 10), 0);
        assert_eq!(u16_at(&out, 12), 0x0021);
        assert_eq!(u32_at(&out, 14), 0x3610_A686);
        assert_eq!(u32_at(&out, 18), 5);
        assert_eq!(u32_at(&out, 22), 5);
        assert_eq!(u16_at(&out, 26), 5);
        assert_eq!(u16_at(&out, 28), 0);
        assert_eq!(&out[30..35], b"a.txt");
        assert_eq!(&out[35..40], b"hello");
        // 중앙 디렉터리
        assert_eq!(&out[40..44], b"PK\x01\x02");
        assert_eq!(u16_at(&out, 44), 20);
        assert_eq!(u16_at(&out, 46), 20);
        assert_eq!(u16_at(&out, 48), 0x0800);
        assert_eq!(u32_at(&out, 40 + 16), 0x3610_A686);
        assert_eq!(u32_at(&out, 40 + 42), 0);
        assert_eq!(&out[40 + 46..40 + 51], b"a.txt");
        // 끝 기록
        let end = 91;
        assert_eq!(&out[end..end + 4], b"PK\x05\x06");
        assert_eq!(u16_at(&out, end + 8), 1);
        assert_eq!(u16_at(&out, end + 10), 1);
        assert_eq!(u32_at(&out, end + 12), 51);
        assert_eq!(u32_at(&out, end + 16), 40);
        assert_eq!(u16_at(&out, end + 20), 0);
    }

    #[test]
    fn deflate_falls_back_to_stored_when_not_smaller() {
        let mut zip = ZipWriter::new();
        zip.add("empty", b"", ZipMethod::Deflate).expect("빈 내용");
        zip.add("tiny", b"ab", ZipMethod::Deflate)
            .expect("짧은 내용");
        zip.add("zeros", &[0u8; 1000], ZipMethod::Deflate)
            .expect("0 천 개");
        let out = zip.finish().expect("마무리");
        // 첫 항목: 방식 0, 크기 0.
        assert_eq!(u16_at(&out, 8), 0);
        assert_eq!(u32_at(&out, 18), 0);
        // 둘째 항목(지역 머리 30 + 이름 5 뒤): 방식 0, 크기 2.
        let second = 35;
        assert_eq!(&out[second..second + 4], b"PK\x03\x04");
        assert_eq!(u16_at(&out, second + 8), 0);
        assert_eq!(u32_at(&out, second + 18), 2);
        // 셋째 항목: 방식 8, 압축 크기가 원래보다 작다.
        let third = second + 30 + 4 + 2;
        assert_eq!(u16_at(&out, third + 8), 8);
        assert!(u32_at(&out, third + 18) < 1000);
        assert_eq!(u32_at(&out, third + 22), 1000);
    }

    #[test]
    fn store_level_keeps_deflate_entries_stored() {
        let mut zip = ZipWriter::new();
        zip.set_level(Level::Store);
        zip.add("zeros", &[0u8; 1000], ZipMethod::Deflate)
            .expect("넣기");
        let out = zip.finish().expect("마무리");
        assert_eq!(u16_at(&out, 8), 0);
        assert_eq!(u32_at(&out, 18), 1000);
    }

    #[test]
    fn bad_names_are_rejected_and_leave_the_archive_unchanged() {
        let mut zip = ZipWriter::new();
        zip.add("ok.txt", b"1", ZipMethod::Stored).expect("넣기");
        for name in ["", "a\\b.txt", "/abs.txt", "nul\0.txt", "ok.txt"] {
            let err = zip.add(name, b"x", ZipMethod::Stored).unwrap_err();
            assert!(matches!(err, EncError::BadName(_)), "{name:?} → {err:?}");
        }
        let long = "가".repeat(21_846);
        assert!(long.len() > 65_535);
        assert!(matches!(
            zip.add(&long, b"", ZipMethod::Stored),
            Err(EncError::BadName(_))
        ));
        assert!(matches!(
            zip.add("dir/", b"content", ZipMethod::Stored),
            Err(EncError::BadName(_))
        ));
        // 대소문자만 다른 이름은 다른 항목이다. 폴더 항목은 빈 내용으로 넣을 수 있다.
        zip.add("OK.txt", b"2", ZipMethod::Stored)
            .expect("대문자 이름");
        zip.add("dir/", b"", ZipMethod::Stored).expect("폴더 항목");
        assert_eq!(zip.len(), 3);
        let out = zip.finish().expect("마무리");
        let end = out.len() - 22;
        assert_eq!(u16_at(&out, end + 10), 3);
    }

    #[test]
    fn directory_entries_get_the_directory_attribute() {
        let mut zip = ZipWriter::new();
        zip.add("dir/", b"", ZipMethod::Stored).expect("폴더");
        let out = zip.finish().expect("마무리");
        let central = 30 + 4;
        assert_eq!(&out[central..central + 4], b"PK\x01\x02");
        assert_eq!(u32_at(&out, central + 38), 0x10);
    }

    #[test]
    fn entry_count_limit_is_enforced() {
        let mut zip = ZipWriter::with_limits(MAX_BYTES, 3);
        for i in 0..3 {
            zip.add(&format!("f{i}"), b"", ZipMethod::Stored)
                .expect("넣기");
        }
        let err = zip.add("f3", b"", ZipMethod::Stored).unwrap_err();
        assert!(matches!(err, EncError::TooLarge(_)));
        assert!(err.to_string().contains("ZIP64"));
        let out = zip.finish().expect("마무리");
        assert_eq!(u16_at(&out, out.len() - 22 + 10), 3);
    }

    #[test]
    fn size_limit_counts_headers_directory_and_end_record() {
        // 항목 하나(이름 1바이트, 내용 n바이트)의 전체 크기: 30+1+n + 46+1 + 22 = 100 + n.
        let mut zip = ZipWriter::with_limits(110, MAX_ENTRIES);
        assert!(matches!(
            zip.add("a", &[1u8; 11], ZipMethod::Stored),
            Err(EncError::TooLarge(_))
        ));
        zip.add("a", &[1u8; 10], ZipMethod::Stored)
            .expect("꼭 맞는 크기");
        // 더는 빈 항목도 들어가지 않는다.
        assert!(matches!(
            zip.add("b", b"", ZipMethod::Stored),
            Err(EncError::TooLarge(_))
        ));
        let out = zip.finish().expect("마무리");
        assert_eq!(out.len(), 110);

        // 내용만으로 한도를 넘으면 압축해 보기 전에 거절한다.
        let mut zip = ZipWriter::with_limits(50, MAX_ENTRIES);
        assert!(matches!(
            zip.add("a", &[0u8; 51], ZipMethod::Deflate),
            Err(EncError::TooLarge(_))
        ));
        assert!(zip.is_empty());
    }

    #[test]
    fn modified_time_is_fixed_by_default_and_validated_when_set() {
        let mut zip = ZipWriter::new();
        zip.add("first", b"", ZipMethod::Stored).expect("넣기");
        zip.set_modified(2026, 11, 27, 13, 45, 59)
            .expect("올바른 시각");
        zip.add("second", b"", ZipMethod::Stored).expect("넣기");
        for bad in [
            (1979, 12, 31, 0, 0, 0),
            (2108, 1, 1, 0, 0, 0),
            (2026, 0, 1, 0, 0, 0),
            (2026, 13, 1, 0, 0, 0),
            (2026, 2, 29, 0, 0, 0),
            (2026, 4, 31, 0, 0, 0),
            (2026, 1, 0, 0, 0, 0),
            (2026, 1, 1, 24, 0, 0),
            (2026, 1, 1, 0, 60, 0),
            (2026, 1, 1, 0, 0, 60),
        ] {
            let (y, mo, d, h, mi, s) = bad;
            assert!(
                matches!(
                    zip.set_modified(y, mo, d, h, mi, s),
                    Err(EncError::BadParam(_))
                ),
                "{bad:?}"
            );
        }
        // 윤년의 2월 29일은 된다(2100년은 윤년이 아니다).
        zip.set_modified(2028, 2, 29, 0, 0, 0).expect("윤년");
        assert!(zip.set_modified(2100, 2, 29, 0, 0, 0).is_err());
        zip.set_modified(2026, 11, 27, 13, 45, 59)
            .expect("되돌리기");
        let out = zip.finish().expect("마무리");
        // 첫 항목: 1980-01-01 00:00:00.
        assert_eq!(u16_at(&out, 10), 0);
        assert_eq!(u16_at(&out, 12), 0x0021);
        // 둘째 항목: 2026-11-27 13:45:58(2초 단위).
        let second = 30 + 5;
        assert_eq!(u16_at(&out, second + 10), (13 << 11) | (45 << 5) | 29);
        assert_eq!(u16_at(&out, second + 12), (46 << 9) | (11 << 5) | 27);
    }
}
