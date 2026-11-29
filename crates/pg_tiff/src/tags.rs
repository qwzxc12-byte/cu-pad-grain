//! 태그 번호·값 형식·부호값의 이름표.
//!
//! 태그 이름과 형식 이름은 TIFF 표준의 영어 이름을 그대로 쓴다(식별자). 압축·색 구성처럼
//! 사람이 읽을 설명은 한국어로 준다.

/// 이름을 모르는 태그·형식에 쓰는 표시.
pub const UNKNOWN: &str = "알 수 없음";

/// 태그 번호 → 이름. 번호 오름차순으로 둔다(이진 탐색).
const TAG_NAMES: &[(u16, &str)] = &[
    (254, "NewSubfileType"),
    (255, "SubfileType"),
    (256, "ImageWidth"),
    (257, "ImageLength"),
    (258, "BitsPerSample"),
    (259, "Compression"),
    (262, "PhotometricInterpretation"),
    (263, "Threshholding"),
    (264, "CellWidth"),
    (265, "CellLength"),
    (266, "FillOrder"),
    (269, "DocumentName"),
    (270, "ImageDescription"),
    (271, "Make"),
    (272, "Model"),
    (273, "StripOffsets"),
    (274, "Orientation"),
    (277, "SamplesPerPixel"),
    (278, "RowsPerStrip"),
    (279, "StripByteCounts"),
    (280, "MinSampleValue"),
    (281, "MaxSampleValue"),
    (282, "XResolution"),
    (283, "YResolution"),
    (284, "PlanarConfiguration"),
    (285, "PageName"),
    (286, "XPosition"),
    (287, "YPosition"),
    (288, "FreeOffsets"),
    (289, "FreeByteCounts"),
    (290, "GrayResponseUnit"),
    (291, "GrayResponseCurve"),
    (292, "T4Options"),
    (293, "T6Options"),
    (296, "ResolutionUnit"),
    (297, "PageNumber"),
    (301, "TransferFunction"),
    (305, "Software"),
    (306, "DateTime"),
    (315, "Artist"),
    (316, "HostComputer"),
    (317, "Predictor"),
    (318, "WhitePoint"),
    (319, "PrimaryChromaticities"),
    (320, "ColorMap"),
    (321, "HalftoneHints"),
    (322, "TileWidth"),
    (323, "TileLength"),
    (324, "TileOffsets"),
    (325, "TileByteCounts"),
    (330, "SubIFDs"),
    (332, "InkSet"),
    (333, "InkNames"),
    (334, "NumberOfInks"),
    (336, "DotRange"),
    (337, "TargetPrinter"),
    (338, "ExtraSamples"),
    (339, "SampleFormat"),
    (340, "SMinSampleValue"),
    (341, "SMaxSampleValue"),
    (342, "TransferRange"),
    (347, "JPEGTables"),
    (512, "JPEGProc"),
    (513, "JPEGInterchangeFormat"),
    (514, "JPEGInterchangeFormatLength"),
    (529, "YCbCrCoefficients"),
    (530, "YCbCrSubSampling"),
    (531, "YCbCrPositioning"),
    (532, "ReferenceBlackWhite"),
    (700, "XMP"),
    (32995, "Matteing"),
    (32996, "DataType"),
    (32997, "ImageDepth"),
    (32998, "TileDepth"),
    (33432, "Copyright"),
    (33434, "ExposureTime"),
    (33437, "FNumber"),
    (33550, "ModelPixelScaleTag"),
    (33628, "UIC1Tag"),
    (33629, "UIC2Tag"),
    (33630, "UIC3Tag"),
    (33631, "UIC4Tag"),
    (33723, "IPTC"),
    (33922, "ModelTiepointTag"),
    (34118, "CZ_SEM"),
    (34264, "ModelTransformationTag"),
    (34361, "MM_Header"),
    (34362, "MM_Stamp"),
    (34377, "Photoshop"),
    (34412, "CZ_LSMINFO"),
    (34665, "ExifIFD"),
    (34675, "ICCProfile"),
    (34680, "FEI_SFEG"),
    (34682, "FEI_HELIOS"),
    (34683, "FEI_TITAN"),
    (34735, "GeoKeyDirectoryTag"),
    (34736, "GeoDoubleParamsTag"),
    (34737, "GeoAsciiParamsTag"),
    (34853, "GPSInfoIFD"),
    (36864, "ExifVersion"),
    (36867, "DateTimeOriginal"),
    (36868, "DateTimeDigitized"),
    (37500, "MakerNote"),
    (37510, "UserComment"),
    (37724, "ImageSourceData"),
    (40960, "FlashpixVersion"),
    (40961, "ColorSpace"),
    (40962, "PixelXDimension"),
    (40963, "PixelYDimension"),
    (40965, "InteroperabilityIFD"),
    (42112, "GDAL_METADATA"),
    (42113, "GDAL_NODATA"),
    (43314, "NIHImageHeader"),
    (50706, "DNGVersion"),
    (50838, "IJMetadataByteCounts"),
    (50839, "IJMetadata"),
    (51123, "MicroManagerMetadata"),
];

/// 태그 번호의 이름. 모르는 태그는 [`UNKNOWN`]("알 수 없음").
pub fn tag_name(tag: u16) -> &'static str {
    match TAG_NAMES.binary_search_by_key(&tag, |&(number, _)| number) {
        Ok(i) => TAG_NAMES[i].1,
        Err(_) => UNKNOWN,
    }
}

/// 이름을 아는 태그의 수.
pub fn known_tag_count() -> usize {
    TAG_NAMES.len()
}

/// 값 형식 번호의 이름(BYTE, ASCII, …). 모르는 형식은 [`UNKNOWN`].
pub fn type_name(field_type: u16) -> &'static str {
    match field_type {
        1 => "BYTE",
        2 => "ASCII",
        3 => "SHORT",
        4 => "LONG",
        5 => "RATIONAL",
        6 => "SBYTE",
        7 => "UNDEFINED",
        8 => "SSHORT",
        9 => "SLONG",
        10 => "SRATIONAL",
        11 => "FLOAT",
        12 => "DOUBLE",
        13 => "IFD",
        16 => "LONG8",
        17 => "SLONG8",
        18 => "IFD8",
        _ => UNKNOWN,
    }
}

/// 값 형식 하나의 바이트 수. 모르는 형식은 `None`.
pub fn type_size(field_type: u16) -> Option<u64> {
    match field_type {
        1 | 2 | 6 | 7 => Some(1),
        3 | 8 => Some(2),
        4 | 9 | 11 | 13 => Some(4),
        5 | 10 | 12 | 16 | 17 | 18 => Some(8),
        _ => None,
    }
}

/// 압축 방식의 짧은 이름. 예: 1 → "압축 없음", 5 → "LZW", 7 → "JPEG".
/// 모르는 번호는 "알 수 없는 압축(번호)".
pub fn compression_name(code: u16) -> String {
    let name = match code {
        1 => "압축 없음",
        2 => "CCITT RLE",
        3 => "CCITT Group 3 팩스",
        4 => "CCITT Group 4 팩스",
        5 => "LZW",
        6 => "옛 방식 JPEG",
        7 => "JPEG",
        8 => "Deflate",
        9 => "JBIG",
        32773 => "PackBits",
        32946 => "Deflate(옛 번호)",
        33003 | 33005 | 34712 => "JPEG 2000",
        34887 => "LERC",
        34892 => "손실 JPEG(DNG)",
        34925 => "LZMA",
        50000 => "Zstandard",
        50001 => "WebP",
        50002 => "JPEG XL",
        _ => return format!("알 수 없는 압축({code})"),
    };
    name.to_string()
}

/// 색 구성(PhotometricInterpretation)의 짧은 이름.
pub fn photometric_name(code: u16) -> String {
    let name = match code {
        0 => "회색(WhiteIsZero)",
        1 => "회색(BlackIsZero)",
        2 => "RGB",
        3 => "팔레트",
        4 => "투명 마스크",
        5 => "CMYK",
        6 => "YCbCr",
        8 => "CIE L*a*b*",
        9 => "ICC L*a*b*",
        10 => "ITU L*a*b*",
        32803 => "CFA(Bayer 원시)",
        34892 => "LinearRaw",
        _ => return format!("알 수 없는 색 구성({code})"),
    };
    name.to_string()
}

/// PlanarConfiguration의 이름.
pub fn planar_name(code: u16) -> String {
    match code {
        1 => "표본 교차(1)".to_string(),
        2 => "표본별 면 분리(2)".to_string(),
        _ => format!("알 수 없는 배치({code})"),
    }
}

/// Predictor의 이름.
pub fn predictor_name(code: u16) -> String {
    match code {
        1 => "예측 없음".to_string(),
        2 => "가로 차분".to_string(),
        3 => "부동소수점 예측".to_string(),
        _ => format!("알 수 없는 예측({code})"),
    }
}

/// SampleFormat의 이름.
pub fn sample_format_name(code: u16) -> String {
    match code {
        1 => "부호 없는 정수".to_string(),
        2 => "부호 있는 정수".to_string(),
        3 => "실수(부동소수점)".to_string(),
        4 => "형식 미정".to_string(),
        5 => "복소 정수".to_string(),
        6 => "복소 실수".to_string(),
        _ => format!("알 수 없는 표본 형식({code})"),
    }
}

/// ResolutionUnit의 이름.
pub fn resolution_unit_name(code: u16) -> String {
    match code {
        1 => "단위 없음".to_string(),
        2 => "인치".to_string(),
        3 => "센티미터".to_string(),
        _ => format!("알 수 없는 단위({code})"),
    }
}

/// Orientation의 이름.
pub fn orientation_name(code: u16) -> String {
    match code {
        1 => "그대로(왼쪽 위 시작)".to_string(),
        2 => "좌우 뒤집힘".to_string(),
        3 => "180° 회전".to_string(),
        4 => "상하 뒤집힘".to_string(),
        5 => "대각 뒤집힘(전치)".to_string(),
        6 => "시계 방향 90° 회전 필요".to_string(),
        7 => "반대 대각 뒤집힘".to_string(),
        8 => "반시계 방향 90° 회전 필요".to_string(),
        _ => format!("알 수 없는 방향({code})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_table_is_sorted_unique_and_large_enough() {
        assert!(TAG_NAMES.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(known_tag_count() >= 60);
    }

    #[test]
    fn names_of_tags_this_project_cares_about() {
        assert_eq!(tag_name(256), "ImageWidth");
        assert_eq!(tag_name(270), "ImageDescription");
        assert_eq!(tag_name(700), "XMP");
        assert_eq!(tag_name(33432), "Copyright");
        assert_eq!(tag_name(33723), "IPTC");
        assert_eq!(tag_name(34377), "Photoshop");
        assert_eq!(tag_name(34665), "ExifIFD");
        assert_eq!(tag_name(34675), "ICCProfile");
        assert_eq!(tag_name(34118), "CZ_SEM");
        assert_eq!(tag_name(34680), "FEI_SFEG");
        assert_eq!(tag_name(34682), "FEI_HELIOS");
        assert_eq!(tag_name(34683), "FEI_TITAN");
        assert_eq!(tag_name(50838), "IJMetadataByteCounts");
        assert_eq!(tag_name(50839), "IJMetadata");
        assert_eq!(tag_name(1), UNKNOWN);
        assert_eq!(tag_name(65000), UNKNOWN);
    }

    #[test]
    fn type_names_and_sizes_cover_all_standard_types() {
        let expected: [(u16, &str, u64); 16] = [
            (1, "BYTE", 1),
            (2, "ASCII", 1),
            (3, "SHORT", 2),
            (4, "LONG", 4),
            (5, "RATIONAL", 8),
            (6, "SBYTE", 1),
            (7, "UNDEFINED", 1),
            (8, "SSHORT", 2),
            (9, "SLONG", 4),
            (10, "SRATIONAL", 8),
            (11, "FLOAT", 4),
            (12, "DOUBLE", 8),
            (13, "IFD", 4),
            (16, "LONG8", 8),
            (17, "SLONG8", 8),
            (18, "IFD8", 8),
        ];
        for (code, name, size) in expected {
            assert_eq!(type_name(code), name);
            assert_eq!(type_size(code), Some(size));
        }
        for code in [0_u16, 14, 15, 19, 999] {
            assert_eq!(type_name(code), UNKNOWN);
            assert_eq!(type_size(code), None);
        }
    }

    #[test]
    fn code_names_are_korean_and_keep_the_number_when_unknown() {
        assert_eq!(compression_name(1), "압축 없음");
        assert_eq!(compression_name(7), "JPEG");
        assert_eq!(compression_name(12345), "알 수 없는 압축(12345)");
        assert_eq!(photometric_name(3), "팔레트");
        assert!(photometric_name(77).contains("77"));
    }
}
