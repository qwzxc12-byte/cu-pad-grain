//! 윤곽·접합선·꼭짓점 역할을 JSON으로 내보내고 읽는다(`pg_base`의 JSON 값).
//!
//! 꼴:
//! ```json
//! {"version": 1,
//!  "outline": [[x, y], ...],
//!  "roles": [{"pad": "upper", "corner": "top_left", "on_bond": false, "merged": false}, {"extra": true}, ...],
//!  "bond": {"y0": 512.3, "slope": 0.001}}
//! ```
//! `bond`는 접합선이 없으면 `null`이다.

use pg_base::{Obj, Value};
use pg_img::geom::{LineY, Polygon, Pt};

use crate::error::PadError;
use crate::types::{
    BondStatus, Confidence, Corner, EdgeMethod, OutlineStatus, PadDetection, PadKind, PadPart,
    Side, VertexRole,
};

/// 읽어 들이는 꼭짓점 수의 상한.
const MAX_VERTICES: usize = 10_000;

fn pad_name(p: PadPart) -> &'static str {
    match p {
        PadPart::Single => "single",
        PadPart::Upper => "upper",
        PadPart::Lower => "lower",
    }
}

fn corner_name(c: Corner) -> &'static str {
    match c {
        Corner::TopLeft => "top_left",
        Corner::TopRight => "top_right",
        Corner::BottomRight => "bottom_right",
        Corner::BottomLeft => "bottom_left",
    }
}

fn role_to_json(role: &VertexRole) -> Value {
    match *role {
        VertexRole::Extra => Obj::new().put("extra", true).build(),
        VertexRole::Corner {
            pad,
            corner,
            on_bond,
            merged,
        } => Obj::new()
            .put("pad", pad_name(pad))
            .put("corner", corner_name(corner))
            .put("on_bond", on_bond)
            .put("merged", merged)
            .build(),
    }
}

fn line_to_json(line: Option<&LineY>) -> Value {
    match line {
        Some(l) => Obj::new().put("y0", l.y0).put("slope", l.slope).build(),
        None => Value::Null,
    }
}

fn pt_to_json(p: &Pt) -> Value {
    Value::Arr(vec![Value::Num(p.x), Value::Num(p.y)])
}

/// 윤곽·역할·접합선을 JSON 값으로 내보낸다. 역할의 수가 꼭짓점 수와 다르면 모자란 자리는 `Extra`로 채운다.
pub fn outline_to_json(outline: &Polygon, roles: &[VertexRole], bond: Option<&LineY>) -> Value {
    let pts: Vec<Value> = outline.pts.iter().map(pt_to_json).collect();
    let rs: Vec<Value> = (0..outline.pts.len())
        .map(|i| role_to_json(roles.get(i).unwrap_or(&VertexRole::Extra)))
        .collect();
    Obj::new()
        .put("version", 1u32)
        .put("outline", Value::Arr(pts))
        .put("roles", Value::Arr(rs))
        .put("bond", line_to_json(bond))
        .build()
}

fn bad(why: &str) -> PadError {
    PadError::Json(why.to_string())
}

fn role_from_json(v: &Value) -> Result<VertexRole, PadError> {
    if v.get("extra").and_then(Value::as_bool) == Some(true) {
        return Ok(VertexRole::Extra);
    }
    let pad = match v.get("pad").and_then(Value::as_str) {
        Some("single") => PadPart::Single,
        Some("upper") => PadPart::Upper,
        Some("lower") => PadPart::Lower,
        _ => {
            return Err(bad(
                "역할의 pad는 single, upper, lower 가운데 하나여야 합니다.",
            ));
        }
    };
    let corner = match v.get("corner").and_then(Value::as_str) {
        Some("top_left") => Corner::TopLeft,
        Some("top_right") => Corner::TopRight,
        Some("bottom_right") => Corner::BottomRight,
        Some("bottom_left") => Corner::BottomLeft,
        _ => {
            return Err(bad(
                "역할의 corner는 top_left, top_right, bottom_right, bottom_left 가운데 하나여야 합니다.",
            ));
        }
    };
    Ok(VertexRole::Corner {
        pad,
        corner,
        on_bond: v.get("on_bond").and_then(Value::as_bool).unwrap_or(false),
        merged: v.get("merged").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// [`outline_to_json`]이 만든 값을 읽는다.
///
/// 돌려주는 것: `(윤곽, 역할, 접합선)`. `roles`가 없으면 모든 꼭짓점을 `Extra`로 둔다.
/// 오류: 꼴이 맞지 않는 경우(`outline`이 없음, 좌표가 숫자 둘이 아님, 꼭짓점이 3개 미만이거나 너무 많음,
/// 역할 수가 꼭짓점 수와 다름, 접합선 계수가 숫자가 아님). 윤곽이 영상 안에 있는지, 꼬이지 않았는지는
/// 보지 않으므로 읽은 뒤 [`crate::check_outline`]으로 검사한다.
pub fn outline_from_json(v: &Value) -> Result<(Polygon, Vec<VertexRole>, Option<LineY>), PadError> {
    let arr = v
        .get("outline")
        .and_then(Value::as_array)
        .ok_or_else(|| bad("outline 배열이 없습니다."))?;
    if arr.len() < 3 {
        return Err(bad("꼭짓점이 3개 미만입니다."));
    }
    if arr.len() > MAX_VERTICES {
        return Err(bad("꼭짓점이 너무 많습니다."));
    }
    let mut pts = Vec::with_capacity(arr.len());
    for item in arr {
        let xy = item.as_array().filter(|a| a.len() == 2);
        let x = xy.and_then(|a| a[0].as_f64());
        let y = xy.and_then(|a| a[1].as_f64());
        match (x, y) {
            (Some(x), Some(y)) if x.is_finite() && y.is_finite() => pts.push(Pt::new(x, y)),
            _ => return Err(bad("꼭짓점은 [x, y] 꼴의 숫자 둘이어야 합니다.")),
        }
    }
    let roles = match v.get("roles") {
        None | Some(Value::Null) => vec![VertexRole::Extra; pts.len()],
        Some(r) => {
            let list = r
                .as_array()
                .ok_or_else(|| bad("roles가 배열이 아닙니다."))?;
            if list.len() != pts.len() {
                return Err(bad("역할 수가 꼭짓점 수와 다릅니다."));
            }
            list.iter()
                .map(role_from_json)
                .collect::<Result<Vec<_>, _>>()?
        }
    };
    let bond = match v.get("bond") {
        None | Some(Value::Null) => None,
        Some(b) => {
            let y0 = b.get("y0").and_then(Value::as_f64);
            let slope = b.get("slope").and_then(Value::as_f64);
            match (y0, slope) {
                (Some(y0), Some(slope)) if y0.is_finite() && slope.is_finite() => {
                    Some(LineY::new(y0, slope))
                }
                _ => return Err(bad("bond는 y0와 slope 숫자를 가져야 합니다.")),
            }
        }
    };
    Ok((Polygon::new(pts), roles, bond))
}

fn method_name(m: EdgeMethod) -> &'static str {
    match m {
        EdgeMethod::Dispersion => "dispersion",
        EdgeMethod::MeanStep => "mean_step",
        EdgeMethod::Coarse => "coarse",
        EdgeMethod::Fallback => "fallback",
    }
}

fn strings(list: &[String]) -> Value {
    Value::Arr(list.iter().map(|s| Value::Str(s.clone())).collect())
}

/// 찾기 결과 전체를 JSON 값으로 내보낸다(화면 표시와 기록용. 디버그 후보점은 넣지 않는다).
///
/// `shape` 항목은 [`outline_to_json`]과 같은 꼴이고 접합선은 [`crate::BondLine::best_line`]을 넣는다.
pub fn detection_to_json(det: &PadDetection) -> Value {
    let best = det.bond.best_line();
    let walls: Vec<Value> = det
        .walls
        .iter()
        .map(|wl| {
            Obj::new()
                .put(
                    "side",
                    match wl.side {
                        Side::Left => "left",
                        Side::Right => "right",
                    },
                )
                .put("pad", pad_name(wl.part))
                .put("x0", wl.x0)
                .put("slope", wl.slope)
                .put("y_start", wl.y_start)
                .put("y_end", wl.y_end)
                .put("n_points", wl.n_points)
                .put("n_inliers", wl.n_inliers)
                .put("rms", wl.rms)
                .put("method", method_name(wl.method))
                .put("contrast_dn", wl.contrast_dn)
                .put("barrier_px", wl.barrier_px)
                .build()
        })
        .collect();
    let face = |f: &Option<crate::types::FaceFit>| -> Value {
        match f {
            Some(f) => Obj::new()
                .put("line", line_to_json(Some(&f.line)))
                .put("x_start", f.x_start)
                .put("x_end", f.x_end)
                .put("method", method_name(f.method))
                .put("contrast_dn", f.contrast_dn)
                .put("barrier_px", f.barrier_px)
                .build(),
            None => Value::Null,
        }
    };
    let bond = Obj::new()
        .put(
            "status",
            match det.bond.status {
                BondStatus::Auto => "auto",
                BondStatus::NeedsConfirm => "needs_confirm",
                BondStatus::NotFound => "not_found",
                BondStatus::NotApplicable => "not_applicable",
            },
        )
        .put("line", line_to_json(det.bond.line.as_ref()))
        .put(
            "weak_candidate",
            line_to_json(det.bond.weak_candidate.as_ref()),
        )
        .put("kink_y", det.bond.kink_y)
        .put(
            "left_points",
            Value::Arr(det.bond.left_points.iter().map(pt_to_json).collect()),
        )
        .put(
            "right_points",
            Value::Arr(det.bond.right_points.iter().map(pt_to_json).collect()),
        )
        .put("max_residual", det.bond.max_residual)
        .put("rms", det.bond.rms)
        .put("reasons", strings(&det.bond.reasons))
        .build();
    Obj::new()
        .put(
            "kind",
            match det.kind {
                PadKind::Single => "single",
                PadKind::Bonded => "bonded",
            },
        )
        .put(
            "kind_status",
            match det.kind_status {
                Confidence::Sure => "sure",
                Confidence::NeedsConfirm => "needs_confirm",
            },
        )
        .put("kind_reasons", strings(&det.kind_reasons))
        .put(
            "outline_status",
            match det.outline_status {
                OutlineStatus::Auto => "auto",
                OutlineStatus::NeedsConfirm => "needs_confirm",
                OutlineStatus::NotFound => "not_found",
            },
        )
        .put("reasons", strings(&det.reasons))
        .put(
            "shape",
            outline_to_json(&det.outline, &det.vertex_roles, best.as_ref()),
        )
        .put("walls", Value::Arr(walls))
        .put("top", face(&det.top))
        .put("bottom", face(&det.bottom))
        .put("bond", bond)
        .put("barrier_px", det.barrier_px)
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outline_round_trips_through_text() {
        let poly = Polygon::from_xy(&[(1.5, 2.25), (30.0, 2.0), (31.0, 20.5), (0.5, 21.0)]);
        let roles = vec![
            VertexRole::Corner {
                pad: PadPart::Upper,
                corner: Corner::TopLeft,
                on_bond: false,
                merged: false,
            },
            VertexRole::Extra,
            VertexRole::Corner {
                pad: PadPart::Upper,
                corner: Corner::BottomRight,
                on_bond: true,
                merged: true,
            },
            VertexRole::Corner {
                pad: PadPart::Lower,
                corner: Corner::BottomLeft,
                on_bond: false,
                merged: false,
            },
        ];
        let bond = LineY::new(11.125, -0.004);
        let text = outline_to_json(&poly, &roles, Some(&bond)).to_json();
        let back = outline_from_json(&Value::parse(&text).unwrap()).unwrap();
        assert_eq!(back, (poly.clone(), roles.clone(), Some(bond)));
        let text = outline_to_json(&poly, &roles, None).to_json();
        let back = outline_from_json(&Value::parse(&text).unwrap()).unwrap();
        assert_eq!(back.2, None);
    }

    #[test]
    fn malformed_json_is_an_error_not_a_panic() {
        for text in [
            "{}",
            r#"{"outline": 3}"#,
            r#"{"outline": [[0,0],[1,1]]}"#,
            r#"{"outline": [[0,0],[1,1],[2,"a"]]}"#,
            r#"{"outline": [[0,0],[1,1],[2]]}"#,
            r#"{"outline": [[0,0],[1,0],[1,1]], "roles": [{"extra": true}]}"#,
            r#"{"outline": [[0,0],[1,0],[1,1]], "roles": [{"pad":"x"},{"extra":true},{"extra":true}]}"#,
            r#"{"outline": [[0,0],[1,0],[1,1]], "bond": {"y0": 1}}"#,
            r#"{"outline": [[0,0],[1,0],[1,1]], "bond": 7}"#,
            "[1,2,3]",
        ] {
            let v = Value::parse(text).unwrap();
            let err = outline_from_json(&v).unwrap_err();
            assert!(matches!(err, PadError::Json(_)), "{text}");
            assert!(err.to_string().contains("JSON"));
        }
        // roles가 없으면 모두 Extra.
        let v = Value::parse(r#"{"outline": [[0,0],[1,0],[1,1]]}"#).unwrap();
        let (p, r, b) = outline_from_json(&v).unwrap();
        assert_eq!((p.pts.len(), r, b), (3, vec![VertexRole::Extra; 3], None));
    }
}
