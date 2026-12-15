//! 분석 전에 고른 비교 기준과 결과 요청 사이의 변경을 관리한다.
//! 영상·모델 자체를 복제하지 않고 입력 항목별 지문과 변경 요약만 보관한다.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use pg_base::{Obj, Value};
use pg_compare::{Case, Position};
use pg_input::sha256_hex;

use crate::model::compare_case;
use crate::{Session, SessionError, SessionResult, Stage};

fn group(case: Case, joint: bool) -> String {
    format!("{}-{}", case.code(), if joint { "joint" } else { "grain" })
}

#[derive(Default)]
pub(crate) struct History {
    last: Option<(u32, BTreeMap<&'static str, String>)>,
    changes: VecDeque<String>,
    total: usize,
}

impl Session {
    // 위·아래 pad와 접합면은 같은 사진에서 오므로 같은 기준을 쓴다.
    fn reference_groups(&self) -> BTreeMap<(Case, bool), BTreeSet<String>> {
        let mut groups = BTreeMap::new();
        for im in self.images.values().filter(|e| e.analyzable()) {
            let Some(case) = im.case() else { continue };
            let Some(name) = self.condition_name_of(im.condition.as_deref()) else { continue };
            groups.entry((compare_case(case), im.measures_joint()))
                .or_insert_with(BTreeSet::new).insert(name);
        }
        groups.retain(|_, names| names.len() > 1);
        groups
    }

    pub(crate) fn reference_options(&self) -> Value {
        let options = self.reference_groups().into_iter().map(|((case, joint), names)| {
            let id = group(case, joint);
            let part = if joint { "위·아래 pad와 접합면" } else { "전체" };
            Obj::new()
                .put("label", format!("{} · {part}", case.label()))
                .put("selected", self.references.get(&id).map(String::as_str))
                .put("id", id)
                .put("choices", Value::Arr(names.into_iter().map(Value::from).collect()))
                .build()
        }).collect();
        Value::Arr(options)
    }

    /// 선택한 기준의 측정에 실패해도 다른 조건을 임의로 대신 쓰지 않는다.
    pub(crate) fn reference_for(&self, case: Case, pos: Position, names: &[String]) -> Option<String> {
        let id = group(case, pos != Position::Single);
        self.references.get(&id).or_else(|| names.first()).cloned()
    }

    /// 한 묶음에 기준을 한 번만 지정한다. 기존 API 호출은 종전의 기본값을 지원한다.
    pub fn start_comparison(&mut self, choices: Option<&Value>) -> SessionResult<()> {
        let Some(choices) = choices else { return self.start_analysis() };
        let invalid = || SessionError::bad_request("비교할 각 묶음의 기준 조건을 다시 선택하세요.");
        let groups: BTreeMap<_, _> = self.reference_groups().into_iter()
            .map(|((case, joint), names)| (group(case, joint), names)).collect();
        let rows = choices.as_array().ok_or_else(invalid)?;
        if rows.len() != groups.len() { return Err(invalid()); }
        let mut selected = BTreeMap::new();
        for row in rows {
            let id = row.get("id").and_then(Value::as_str).ok_or_else(invalid)?;
            let name = row.get("condition").and_then(Value::as_str).ok_or_else(invalid)?;
            if !groups.get(id).is_some_and(|names| names.contains(name))
                || selected.insert(id.to_owned(), name.to_owned()).is_some()
            {
                return Err(invalid());
            }
        }
        self.start_analysis()?;
        self.references = selected;
        Ok(())
    }

    // 자동 void 계산의 진행률·완료 순서와 무관한 사용자 입력만 비교한다.
    fn plan_parts(&self) -> BTreeMap<&'static str, String> {
        let mut sources = String::new();
        let mut included = String::new();
        let mut regions = String::new();
        let mut names = String::new();
        let mut scale = String::new();
        let mut methods = String::new();
        let mut cases = BTreeSet::new();
        for (id, im) in &self.images {
            sources.push_str(&format!("{id:?}{:?}", im.fingerprint));
            included.push(if im.included() { '1' } else { '0' });
            names.push_str(&format!("{:?}{:?}", self.condition_name_of(im.condition.as_deref()), self.die_ids.get(id)));
            scale.push_str(&format!("{:?}{:?}{}", im.case(), im.analysis_kind, im.correction_json().to_json()));
            regions.push_str(&format!("{:?}{:?}{:?}", im.outline().pts, im.cut_edges,
                im.bond_line().map(|l| (l.y0, l.slope))));
            if let Some(case) = im.case() { cases.insert(case); }
        }
        for case in cases {
            methods.push_str(&format!("{}:{}", case.id(), self.settings(case).fingerprint()));
        }
        BTreeMap::from([
            ("사진 구성", sha256_hex(sources.as_bytes())),
            ("사진 포함·제외", sha256_hex(included.as_bytes())),
            ("조건·Die ID", sha256_hex(names.as_bytes())),
            ("시편·분석·축척", sha256_hex(scale.as_bytes())),
            ("ROI·접합선", sha256_hex(regions.as_bytes())),
            ("경계 검출 설정", sha256_hex(methods.as_bytes())),
            ("비교 기준", sha256_hex(format!("{:?}", self.references).as_bytes())),
        ])
    }

    pub(crate) fn roi_key(&self) -> String {
        sha256_hex(format!("{}:{:?}", self.result_version, self.plan_parts()).as_bytes())
    }

    /// 다른 창의 수정 위에 이전 화면의 설정을 덮어쓰거나 분석을 시작하지 않는다.
    pub fn check_roi_key(&self, key: Option<&str>) -> SessionResult<()> {
        if let Some(key) = key && (self.stage != Stage::Roi || self.roi_key() != key) {
            return Err(SessionError::not_ready("다른 창에서 분석 대상이나 설정을 변경했습니다. 현재 ROI와 설정을 다시 확인하세요."));
        }
        Ok(())
    }

    /// 실제 결과 요청 시점끼리 비교한다. 제목 수정·수동 세기·진행 조회는 재분석이 아니다.
    pub fn note_result_request(&mut self) {
        if self.stage != Stage::Results || !self.is_idle()
            || self.history.last.as_ref().is_some_and(|(v, _)| *v == self.result_version)
        {
            return;
        }
        let now = self.plan_parts();
        if let Some((version, old)) = &self.history.last {
            let different: Vec<_> = now.iter()
                .filter_map(|(label, value)| (old.get(label) != Some(value)).then_some(*label))
                .collect();
            if !different.is_empty() {
                self.history.total += 1;
                if self.history.changes.len() == 20 { self.history.changes.pop_front(); }
                self.history.changes.push_back(format!(
                    "기록 {version} → {} · {}", self.result_version, different.join(", ")
                ));
            }
        }
        self.history.last = Some((self.result_version, now));
    }

    pub(crate) fn change_summary(&self) -> String {
        if self.history.total == 0 { return String::new(); }
        let recent = if self.history.total > 20 { " (최근 20건 표시)" } else { "" };
        format!("결과 조회 후 변경 {}건{recent}\n{}", self.history.total,
            self.history.changes.iter().cloned().collect::<Vec<_>>().join("\n"))
    }
}
