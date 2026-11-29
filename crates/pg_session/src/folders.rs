//! 폴더로 올린 파일의 조건 이름 정하기, 파일 이름·상대 경로 다듬기.
//!
//! 규칙: 상대 경로의 첫 폴더가 조건이다. 다만 첫 폴더가 같은 파일들의 둘째 폴더가 둘 이상이면 그 파일들은
//! 둘째 폴더가 조건이다(예: `lot7/조건A/...`, `lot7/조건B/...`를 통째로 올린 경우). 첫 폴더마다 따로 정하므로
//! 폴더를 나눠 여러 번 올려도 앞의 조건이 바뀌지 않는다. 더 깊은 하위 폴더의 이미지는 그 조건에 넣는다.
//! 폴더 없이 올린 파일에는 조건을 정하지 않는다.

use std::collections::BTreeSet;

/// 상대 경로의 최대 글자 수.
pub const MAX_PATH_CHARS: usize = 1024;
/// 경로 조각(폴더·파일 이름) 하나의 최대 글자 수.
pub const MAX_SEGMENT_CHARS: usize = 255;

/// 다듬은 경로: 폴더 조각들과 파일 이름.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanPath {
    /// 폴더 조각(바깥부터).
    pub dirs: Vec<String>,
    /// 파일 이름.
    pub file: String,
}

impl CleanPath {
    /// `/`로 이은 표시용 경로.
    pub fn display(&self) -> String {
        let mut parts = self.dirs.clone();
        parts.push(self.file.clone());
        parts.join("/")
    }
}

fn clean_segment(s: &str) -> String {
    s.trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_SEGMENT_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

/// 파일 이름과 상대 경로를 다듬는다. `rel_path`가 비어 있으면 폴더 없이 `file_name`만 쓴다.
///
/// `/`와 `\`를 모두 구분자로 보고, 빈 조각·`.`·`..`은 버린다. 제어 문자는 뺀다. 경로가 너무 길면 오류.
pub fn clean_path(file_name: &str, rel_path: &str) -> Result<CleanPath, String> {
    if rel_path.chars().count() > MAX_PATH_CHARS || file_name.chars().count() > MAX_PATH_CHARS {
        return Err(format!(
            "파일 경로가 너무 깁니다({MAX_PATH_CHARS}자까지). 폴더를 얕게 옮긴 뒤 다시 올려 주세요."
        ));
    }
    let segs: Vec<String> = rel_path
        .split(['/', '\\'])
        .map(clean_segment)
        .filter(|s| !s.is_empty() && s != "." && s != "..")
        .collect();
    let base = file_name
        .rsplit(['/', '\\'])
        .next()
        .map(clean_segment)
        .unwrap_or_default();
    if segs.is_empty() {
        let file = if base.is_empty() {
            "이름 없는 파일".to_string()
        } else {
            base
        };
        return Ok(CleanPath {
            dirs: Vec::new(),
            file,
        });
    }
    let mut dirs = segs;
    let last = dirs.pop().unwrap_or_default();
    let file = if last.is_empty() { base } else { last };
    Ok(CleanPath { dirs, file })
}

/// 폴더가 있는 파일들의 폴더 조각 목록을 받아, 조건으로 쓸 폴더의 깊이(0 = 첫 폴더, 1 = 둘째 폴더)를 정한다.
pub fn condition_level(all_dirs: &[&[String]]) -> usize {
    let with_dirs: Vec<&[String]> = all_dirs.iter().copied().filter(|d| !d.is_empty()).collect();
    let firsts: BTreeSet<&str> = with_dirs.iter().map(|d| d[0].as_str()).collect();
    if firsts.len() != 1 {
        return 0;
    }
    let seconds: BTreeSet<&str> = with_dirs
        .iter()
        .filter_map(|d| d.get(1).map(String::as_str))
        .collect();
    if seconds.len() >= 2 { 1 } else { 0 }
}

/// 첫 폴더(맨 바깥 폴더)마다 조건으로 쓸 폴더의 깊이를 정한다.
///
/// 첫 폴더가 같은 파일끼리 보고, 그 아래 둘째 폴더가 둘 이상이면 둘째 폴더(1), 아니면 첫 폴더(0)가 조건이다.
/// 폴더를 나눠 여러 번 올려도(예: `CASE1/조건A`·`CASE1/조건B`를 올린 뒤 `CASE2/조건C`·`CASE2/조건D`를 올림)
/// 앞서 올린 이미지의 조건이 뒤에 올린 폴더 때문에 바뀌지 않는다. 한 폴더만 올리면 [`condition_level`]과 같다.
pub fn condition_levels(all_dirs: &[&[String]]) -> std::collections::BTreeMap<String, usize> {
    let mut seconds: std::collections::BTreeMap<&str, BTreeSet<&str>> =
        std::collections::BTreeMap::new();
    for d in all_dirs.iter().filter(|d| !d.is_empty()) {
        let set = seconds.entry(d[0].as_str()).or_default();
        if let Some(s) = d.get(1) {
            set.insert(s.as_str());
        }
    }
    seconds
        .into_iter()
        .map(|(first, set)| (first.to_string(), usize::from(set.len() >= 2)))
        .collect()
}

/// 폴더 조각과 깊이로 조건 이름을 정한다. 그 깊이의 폴더가 없으면 `None`.
pub fn condition_for(dirs: &[String], level: usize) -> Option<String> {
    dirs.get(level).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(p: &str) -> Vec<String> {
        clean_path("x.tif", p).unwrap().dirs
    }

    #[test]
    fn paths_are_cleaned() {
        let p = clean_path("a.tif", "조건 A\\하위/../a.tif").unwrap();
        assert_eq!(p.dirs, vec!["조건 A".to_string(), "하위".to_string()]);
        assert_eq!(p.file, "a.tif");
        let p = clean_path("C:\\fakepath\\b.tif", "").unwrap();
        assert_eq!((p.dirs.len(), p.file.as_str()), (0, "b.tif"));
        assert_eq!(clean_path("", "").unwrap().file, "이름 없는 파일");
        assert!(clean_path("a", &"x/".repeat(600)).is_err());
    }

    #[test]
    fn level_rule() {
        let a = dirs("A/1.tif");
        let b = dirs("B/sub/2.tif");
        assert_eq!(condition_level(&[&a, &b]), 0);
        assert_eq!(condition_for(&b, 0).as_deref(), Some("B"));
        // 모두 lot7 아래, 둘째 폴더가 둘 → 둘째 폴더.
        let x = dirs("lot7/조건A/1.tif");
        let y = dirs("lot7/조건B/deep/2.tif");
        let z = dirs("lot7/3.tif");
        assert_eq!(condition_level(&[&x, &y, &z]), 1);
        assert_eq!(condition_for(&y, 1).as_deref(), Some("조건B"));
        assert_eq!(condition_for(&z, 1), None);
        // 둘째 폴더가 하나뿐이면 첫 폴더.
        assert_eq!(condition_level(&[&x]), 0);
        // 폴더 없는 파일은 규칙에 끼지 않는다.
        let none: Vec<String> = Vec::new();
        assert_eq!(condition_level(&[&x, &y, &none]), 1);
    }

    #[test]
    fn levels_per_top_folder() {
        // 두 묶음을 따로(또는 함께) 올려도 묶음마다 둘째 폴더가 조건이다.
        let a = dirs("CASE1 접합 쌍/조건 A/die 1.tif");
        let b = dirs("CASE1 접합 쌍/조건 B/die 1.tif");
        let c = dirs("CASE2 단독 pad/조건 C/1.tif");
        let d = dirs("CASE2 단독 pad/조건 D/sub/1.tif");
        let e = dirs("조건 E/1.tif");
        let none: Vec<String> = Vec::new();
        let levels = condition_levels(&[&a, &b, &c, &d, &e, &none]);
        let name = |p: &Vec<String>| condition_for(p, levels[&p[0]]);
        assert_eq!(name(&a).as_deref(), Some("조건 A"));
        assert_eq!(name(&b).as_deref(), Some("조건 B"));
        assert_eq!(name(&c).as_deref(), Some("조건 C"));
        assert_eq!(name(&d).as_deref(), Some("조건 D"));
        assert_eq!(name(&e).as_deref(), Some("조건 E"));
        // 한 묶음만 올리면 예전 규칙과 같다.
        let x = dirs("lot7/조건A/1.tif");
        let y = dirs("lot7/조건B/deep/2.tif");
        assert_eq!(
            condition_levels(&[&x, &y])["lot7"],
            condition_level(&[&x, &y])
        );
        assert_eq!(condition_levels(&[&x])["lot7"], 0);
    }
}
