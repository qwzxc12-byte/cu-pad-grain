//! 결과 화면에서 같은 Cu 시험선의 사람 세기와 자동 계측을 짝지어 비교한다.
//! 길이, 화소 축척, 잘린 끝의 가중치, 자동 경계 수는 기존 분석 자료에서만 읽는다.
use std::collections::BTreeMap;
use pg_base::{Obj, Value};
use pg_compare::{ManualImage, Position, MANUAL_LOW_CROSSINGS, MANUAL_START_IMAGES, manual_check, verdict_code};
use pg_measure::{Dir, ManualComparison, ManualCount, compare_manual};
use pg_pipeline::PartResult;
use crate::image::ImageEntry;
use crate::results::{part_label, position_of};
use crate::{Session, SessionError, SessionResult};

pub(crate) struct Review {
    key: String,
    case: pg_input::Case,
    version: u32,
    condition: String,
    die: Option<String>,
    limit: usize,
    counts: Vec<Vec<usize>>,
    result: ManualComparison,
}

fn selected(part: &PartResult, limit: usize) -> impl Iterator<Item=(usize, &pg_measure::LineRecord)> {
    let mut remaining = [limit; 2];
    part.intercepts.lines.iter().enumerate().filter(move |(_,line)| {
        let n = &mut remaining[usize::from(line.line.dir == Dir::Vertical)];
        if *n == 0 || line.runs.is_empty() { return false; }
        *n -= 1;
        true
    })
}

fn number(n: Option<f64>) -> String {
    n.map_or_else(|| "미산출".to_owned(), |x| format!("{x:.3}"))
}

impl Review {
    fn note(&self, pos: Position) -> String {
        let m = &self.result;
        format!("{} 동일 시험선 {}개 · 자동 {} nm / 수동 {} nm · 비 {} · 수동 교차점 {}개{}",
            part_label(pos), self.counts.len(), number(m.auto_mean_nm), number(m.manual_mean_nm),
            number(m.ratio), m.manual_boundaries,
            if m.manual_boundaries <= MANUAL_LOW_CROSSINGS { " (교차점 부족)" } else { "" })
    }
}

impl Session {
    fn review_part(&self, id: &str, position:&str) -> SessionResult<(&ImageEntry,&PartResult)> {
        let im=self.entry(id)?;
        let part=self.current_analysis(im).filter(|_| im.analyzable())
            .and_then(|a| a.measurements.parts.iter().find(|p|position_of(p.part).code()==position))
            .ok_or_else(||SessionError::not_ready("현재 분석에서 측정한 부위를 선택하세요."))?;
        Ok((im,part))
    }

    /// 자동 측정값과 조건 이름을 숨긴 채 원본 좌표의 시험선과 Cu 구간만 넘긴다.
    pub fn review_plan(&self, version:&str, id:&str, position:&str, limit:usize) -> SessionResult<Value> {
        self.check_result_version(Some(version))?;
        if !matches!(limit,5|10|20|64) { return Err(SessionError::bad_request("방향별 시험선 수를 확인하세요.")); }
        let (im,part)=self.review_part(id,position)?;
        let mut total=0;
        let mut lines=Vec::new();
        for (_,line) in selected(part,limit) {
            total+=line.runs.len();
            if total>8192 {return Err(SessionError::bad_request("Cu 구간이 너무 많습니다. 시험선 수를 줄이세요."));}
            let runs=line.runs.iter().map(|r|Value::Arr(vec![r.start.into(),r.end.into()])).collect();
            lines.push(Obj::new()
                .put("dir",if line.line.dir==Dir::Horizontal {"h"}else{"v"})
                .put("pos",line.line.pos).put("runs",Value::Arr(runs)).build());
        }
        if lines.is_empty() {return Err(SessionError::not_ready("셀 수 있는 Cu 구간이 없습니다."));}
        let pos = position_of(part.part);
        Ok(Obj::new().put("width",im.gray.w).put("height",im.gray.h)
            .put("replaces", self.reviews.contains_key(&(id.to_owned(), pos)))
            .put("low_crossings", MANUAL_LOW_CROSSINGS)
            .put("version", self.result_version).put("lines",Value::Arr(lines)).build())
    }

    /// 모든 선택 구간의 명시적인 교차점 개수만 받는다. 누락을 0으로 간주하지 않는다.
    pub fn review_counts(&mut self, version:&str, id:&str, position:&str, limit:usize, values:&Value) -> SessionResult<()> {
        self.check_result_version(Some(version))?;
        let invalid=||SessionError::bad_request("각 시험선의 Cu 구간별 교차점 수를 모두 확인하세요.");
        if !matches!(limit,5|10|20|64){return Err(invalid());}
        let (im,part)=self.review_part(id,position)?;
        let rows=values.as_array().ok_or_else(invalid)?;
        let mut input=Vec::new();
        let mut counts=Vec::new();
        for (line,record) in selected(part,limit) {
            let row=rows.get(counts.len()).and_then(Value::as_array).ok_or_else(invalid)?;
            if row.len()!=record.runs.len() || input.len()+row.len()>8192{return Err(invalid());}
            let mut ks=Vec::new();
            for (run,n) in row.iter().enumerate(){
                let k=n.as_u64().and_then(|v|usize::try_from(v).ok()).ok_or_else(invalid)?;
                if k>=record.runs[run].length_px {return Err(invalid());}
                input.push(ManualCount{line,run,k});
                ks.push(k);
            }
            counts.push(ks);
        }
        if input.is_empty() || rows.len()!=counts.len() {return Err(invalid());}
        let result=compare_manual(&part.intercepts,&input).map_err(|_|invalid())?;
        let pos=position_of(part.part);
        let review=Review{
            key:self.desired_key(im).ok_or_else(invalid)?,
            case:im.case().ok_or_else(invalid)?,
            version:self.result_version,
            condition:self.condition_name_of(im.condition.as_deref()).unwrap_or_default(),
            die:self.die_ids.get(id).cloned(),limit,counts,result,
        };
        self.reviews.insert((id.to_owned(),pos),review);
        self.result_version=self.result_version.wrapping_add(1);
        Ok(())
    }

    fn current_review(&self,im:&ImageEntry,pos:Position)->Option<&Review>{
        let r=self.reviews.get(&(im.id.clone(),pos))?;
        if !im.analyzable() || self.current_analysis(im).is_none() || im.case()!=Some(r.case)
            || self.desired_key(im).as_ref()!=Some(&r.key)
            || self.condition_name_of(im.condition.as_deref()).as_ref()!=Some(&r.condition)
            || self.die_ids.get(&im.id)!=r.die.as_ref(){return None;}
        Some(r)
    }

    pub(crate) fn review_notes(&self,im:&ImageEntry)->Vec<String>{
        [Position::Single,Position::Upper,Position::Lower].into_iter()
            .filter_map(|p|self.current_review(im,p).map(|r|r.note(p))).collect()
    }

    pub(crate) fn review_count(&self, id: &str) -> usize {
        [Position::Single, Position::Upper, Position::Lower].into_iter()
            .filter(|p| self.reviews.contains_key(&(id.to_owned(), *p))).count()
    }

    /// 부위·CASE·시험선 수가 일치하는 자료만 비교하며 한 사진은 한 번만 센다.
    pub(crate) fn review_summary(&self) -> (String, Value) {
        type Groups = BTreeMap<(pg_compare::Case, Position, usize), BTreeMap<String, Vec<ManualImage>>>;
        let mut groups=Groups::new();
        let mut rows=Vec::new();
        let mut inactive=Vec::new();
        let mut notes=Vec::new();
        for ((id,pos), r) in &self.reviews {
            let Some(im)=self.images.get(id) else {continue};
            let case = r.case;
            let m=&r.result;
            let row = Obj::new().put("ref",id).put("position",pos.code()).put("case",case.id())
                .put("source_version",r.version)
                .put("name",im.path.display()).put("condition",&r.condition).put("die",r.die.as_deref())
                .put("lines_per_direction",r.limit).put("analysis_key",&r.key)
                .put("counts",Value::Arr(r.counts.iter().map(|v|Value::Arr(v.iter().copied().map(Value::from).collect())).collect()))
                .put("manual_nm",m.manual_mean_nm).put("auto_nm",m.auto_mean_nm).put("ratio",m.ratio)
                .put("manual_crossings",m.manual_boundaries).put("auto_crossings",m.auto_boundaries)
                .put("note",r.note(*pos)).build();
            // 이전 분석의 기록은 JSON에 따로 남긴다. 현재 수치와 통계에는 넣지 않는다.
            if self.current_review(im,*pos).is_none() {
                inactive.push(row);
                continue;
            }
            rows.push(row);
            if let (Some(auto_nm), Some(manual_nm), Some(_))=(m.auto_mean_nm,m.manual_mean_nm,m.ratio){
                groups.entry((crate::model::compare_case(case), *pos, r.limit)).or_default()
                    .entry(r.condition.clone()).or_default().push(ManualImage{
                        image_id:id.clone(),auto_nm,manual_nm,crossings:m.manual_boundaries
                    });
            }
        }
        if !rows.is_empty(){
            notes.push(format!("동일 시험선 대조 {}건 · 현재 설정에서 검토한 사진에 한정합니다. 독립 시료 검증 결과로 해석하지 마세요.",rows.len()));
        }
        let mut pairs = Vec::new();
        // 기준 조건을 검토하지 않았더라도 임의의 다른 조건으로 대신하지 않는다.
        let references = if groups.is_empty() {
            Vec::new()
        } else {
            crate::results::compare_inputs(self).2.group_references
        };
        for ((case, pos, limit), conditions) in groups {
            let Some((_, reference)) = references.iter().find(|(key, _)| {
                key.position == pos && case == key.case
            }) else { continue };
            let case = match case {
                pg_compare::Case::One => "CASE 1",
                pg_compare::Case::Two => "CASE 2",
            };
            let Some(b) = conditions.get(reference) else {
                notes.push(format!(
                    "{} {} · 방향별 최대 {}선 · 기준 조건 {}의 수동 대조가 필요합니다.",
                    case, part_label(pos), limit, reference
                ));
                continue;
            };
            for (other, a) in &conditions {
                if other == reference { continue; }
                let Ok(r) = manual_check(other, a, reference, b) else {
                    notes.push(format!("{other} − {reference} · 대조 통계를 계산하지 못했습니다."));
                    continue;
                };
                let ci=r.ratio_ci.as_ref().map(|v|format!("{:.3} ~ {:.3}",v.lower,v.upper)).unwrap_or_else(||"미산출".to_owned());
                let low=r.a.n_low_crossings+r.b.n_low_crossings;
                let small = r.a.n.min(r.b.n) < MANUAL_START_IMAGES;
                let scattered = r.a.needs_more_images || r.b.needs_more_images;
                let verdict=match verdict_code(r.verdict) {
                    "pass" if low==0 && !small && !scattered=>"구간 기준 충족",
                    "fail"=>"구간 기준 미충족",
                    _=>"판단 보류",
                };
                let mut guidance = String::new();
                if small {
                    guidance.push_str(&format!(" · 조건당 {MANUAL_START_IMAGES}장 미만, 독립 Die 추가 권장"));
                }
                if scattered {
                    guidance.push_str(" · 비의 분산이 커서 해당 조건을 8~10장으로 늘리세요");
                }
                let bias = r.common_bias.map_or_else(
                    || "미산출".to_owned(),
                    |v| format!("{:+.1}%", v * 100.0),
                );
                let note = format!(
                    "{} {} · 방향별 최대 {}선 · {}({}장) − {}({}장) · 평균 절편 길이 차이 자동 {} nm / 수동 {} nm · 자동/수동 비 차이 {} · 90% 구간 {} · 허용 ±0.10 · {} · 공통 편향 {} · 교차점 50개 이하 {}장",
                    case, part_label(pos), limit, other, r.a.n, reference, r.b.n,
                    number(r.auto_diff.diff), number(r.manual_diff.diff), number(r.ratio_diff),
                    ci, verdict, bias, low
                ) + &guidance;
                if notes.len()<32 {notes.push(note.clone());}
                pairs.push(Obj::new().put("note",note).put("stats",r.to_json())
                    .put("assessment",verdict).put("guidance",guidance.trim_start_matches(" · ")).build());
            }
        }
        if pairs.len()>31 {notes.push("나머지 대조는 수동 검토 JSON을 참조하세요.".to_owned());}
        let memo=notes.join("\n");
        let value=Obj::new().put("memo",memo.as_str()).put("rows",Value::Arr(rows))
            .put("inactive",Value::Arr(inactive)).put("pairs",Value::Arr(pairs)).build();
        (memo,value)
    }

    /// 현재 분석에서 확인한 수동 대조 자료.
    pub fn review_results(&self,version:&str)->SessionResult<Value>{
        self.check_result_version(Some(version))?;
        Ok(self.review_summary().1)
    }
}
