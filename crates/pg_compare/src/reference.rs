//! 비교 묶음의 기준 조건 정하기.
//!
//! docs/SPEC.md "결정"의 '기준 조건은 설정을 확정할 때 수치를 열기 전에 고른다': 전체 기준으로 고른 조건이
//! 어떤 묶음에 없으면 그 묶음에서 기준을 따로 고른다. 조건이 하나인 묶음은 그 조건의 값만 보인다.
//!
//! 정하는 순서:
//! 1. 묶음에 조건이 하나뿐이면 [`ReferenceState::SingleCondition`](기준 없음, 차이 없음).
//! 2. 그 묶음의 기준으로 따로 고른 조건이 묶음에 있으면 그것([`ReferenceState::GroupChoice`]).
//! 3. 전체 기준이 묶음에 있으면 그것([`ReferenceState::Global`]).
//! 4. 아니면 [`ReferenceState::NeedsChoice`]("이 묶음의 기준을 따로 골라야 함"). 차이는 내지 않는다.
//!
//! 따로 고른 조건이 그 묶음에 없으면 쓰지 않고 `ignored_choice`에 남긴다.

use pg_base::{Obj, Value};

/// 기준 조건을 정한 결과의 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReferenceState {
    /// 전체 기준 조건을 썼다.
    Global,
    /// 이 묶음에서 따로 고른 기준을 썼다.
    GroupChoice,
    /// 묶음에 조건이 하나뿐이라 기준 없이 그 조건의 값만 보인다.
    SingleCondition,
    /// 전체 기준이 이 묶음에 없고 따로 고른 기준도 없다. 이 묶음의 기준을 골라야 한다.
    NeedsChoice,
}

impl ReferenceState {
    /// JSON에 쓰는 영문 코드.
    pub fn code(self) -> &'static str {
        match self {
            ReferenceState::Global => "global",
            ReferenceState::GroupChoice => "group_choice",
            ReferenceState::SingleCondition => "single_condition",
            ReferenceState::NeedsChoice => "needs_choice",
        }
    }
}

/// 한 묶음의 기준 조건.
#[derive(Debug, Clone, PartialEq)]
pub struct ReferenceInfo {
    /// 상태.
    pub state: ReferenceState,
    /// 쓴 기준 조건(`Global`, `GroupChoice`일 때만 `Some`).
    pub condition: Option<String>,
    /// 전체 기준 조건(설정에 있던 값).
    pub global: Option<String>,
    /// 이 묶음의 기준으로 따로 골랐지만 묶음에 없어 쓰지 않은 조건.
    pub ignored_choice: Option<String>,
}

impl ReferenceInfo {
    /// 묶음의 조건 목록과 기준 설정으로 기준을 정한다.
    pub(crate) fn resolve(
        conditions: &[String],
        group_choice: Option<&str>,
        global: Option<&str>,
    ) -> ReferenceInfo {
        let has = |c: &str| conditions.iter().any(|x| x == c);
        let ignored = |choice: Option<&str>| choice.filter(|c| !has(c)).map(str::to_string);
        let global_owned = global.map(str::to_string);
        if conditions.len() <= 1 {
            return ReferenceInfo {
                state: ReferenceState::SingleCondition,
                condition: None,
                global: global_owned,
                ignored_choice: ignored(group_choice),
            };
        }
        if let Some(c) = group_choice.filter(|c| has(c)) {
            return ReferenceInfo {
                state: ReferenceState::GroupChoice,
                condition: Some(c.to_string()),
                global: global_owned,
                ignored_choice: None,
            };
        }
        if let Some(g) = global.filter(|g| has(g)) {
            return ReferenceInfo {
                state: ReferenceState::Global,
                condition: Some(g.to_string()),
                global: global_owned,
                ignored_choice: ignored(group_choice),
            };
        }
        ReferenceInfo {
            state: ReferenceState::NeedsChoice,
            condition: None,
            global: global_owned,
            ignored_choice: ignored(group_choice),
        }
    }

    /// JSON으로 낸다.
    pub fn to_json(&self) -> Value {
        Obj::new()
            .put("state", self.state.code())
            .put("condition", self.condition.as_deref())
            .put("global", self.global.as_deref())
            .put("ignored_choice", self.ignored_choice.as_deref())
            .build()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn resolution_order() {
        let c = names(&["A", "B", "C"]);
        let r = ReferenceInfo::resolve(&c, None, Some("A"));
        assert_eq!(
            (r.state, r.condition.as_deref()),
            (ReferenceState::Global, Some("A"))
        );
        let r = ReferenceInfo::resolve(&c, Some("B"), Some("A"));
        assert_eq!(
            (r.state, r.condition.as_deref()),
            (ReferenceState::GroupChoice, Some("B"))
        );
        let r = ReferenceInfo::resolve(&c, Some("Z"), Some("A"));
        assert_eq!(r.state, ReferenceState::Global);
        assert_eq!(r.ignored_choice.as_deref(), Some("Z"));
        let r = ReferenceInfo::resolve(&c, None, Some("Z"));
        assert_eq!((r.state, r.condition), (ReferenceState::NeedsChoice, None));
        let r = ReferenceInfo::resolve(&c, None, None);
        assert_eq!(r.state, ReferenceState::NeedsChoice);
        let one = names(&["A"]);
        let r = ReferenceInfo::resolve(&one, Some("Q"), Some("A"));
        assert_eq!(r.state, ReferenceState::SingleCondition);
        assert_eq!(r.ignored_choice.as_deref(), Some("Q"));
    }
}
