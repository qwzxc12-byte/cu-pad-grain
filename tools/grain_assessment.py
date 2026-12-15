"""Numerical and decision summaries for the held-out Cu grain comparison only."""
import csv
from collections import Counter, defaultdict

import numpy as np

from grain_nn import (grain_overlap, label_boundaries, paired_ecd, region_metrics, significant_parts,
                      size_masks, strict_boundary_f1, summarize,
                      topology_counts, topology_rates)
from grain_splits import normalize


MEASURES = ("count_error", "size_error", "instance_f1_50", "boundary_f1_2px")
BOUNDARY = ("boundary_f1_1px", "boundary_precision_2px", "boundary_recall_2px", "boundary_one_to_one_f1_2px",
            "final_weak_recall", "final_weak_pixels", "final_weak_hits", "reviewed_edge_pixels", "predicted_edge_pixels")
BOUNDARY_TARGET = .90
ERRORS = ("over_split", "merged", "merge_excess", "split_excess", "unmatched_reviewed", "unmatched_predicted", "uncovered_reviewed")
METHODS = ("before", "after")
GRAIN_FIELDS = ("method", "die", "sample", "side", "grain_id", "x_px", "y_px", "area_px",
                "ecd_nm", "matched_id", "matched_ecd_relative_error", "significant_parts", "issue",
                "partly_masked")


def csv_cell(value):
    # User-provided sample / Die IDs must remain literal text when opened in Excel.
    if isinstance(value, str) and value.lstrip().startswith(("=", "+", "-", "@")):
        return "'" + value
    return value


def write_csv(path, records):
    with path.open("w", newline="", encoding="utf-8-sig") as handle:
        writer = csv.writer(handle)
        keys = list(records[0])
        writer.writerow(keys)
        for record in records:
            writer.writerow([csv_cell(record[k]) for k in keys])


def distribution(diameters):
    """Grain-weighted descriptive statistics. SD is the population standard deviation."""
    values = np.asarray(diameters, dtype=np.float64)
    if not len(values):
        return dict(n=0, mean_nm=None, sd_nm=None, d10_nm=None, d50_nm=None, d90_nm=None)
    if not np.isfinite(values).all() or (values <= 0).any():
        raise ValueError("ECD 분포에 유효하지 않은 직경이 있습니다.")
    d10, d50, d90 = np.percentile(values, [10, 50, 90], method="linear")
    return dict(n=len(values), mean_nm=float(values.mean()), sd_nm=float(values.std(ddof=0)),
                d10_nm=float(d10), d50_nm=float(d50), d90_nm=float(d90))


def field_details(pred, truth, valid, pixel_area, *, weak=None, grain_writer=None, identity=(), coverage=None):
    """Use the identical, one-to-one IoU assignment as the training and test F1."""
    o = grain_overlap(pred, truth, valid, locate=True)
    if weak is None:
        weak = np.zeros_like(valid)
    metrics = region_metrics(pred, truth, valid, pixel_area, weak=weak, overlap=o)
    reference_edge = label_boundaries(truth) & valid
    predicted_edge = label_boundaries(pred) & valid
    metrics.update(boundary_one_to_one_f1_2px=strict_boundary_f1(predicted_edge, reference_edge),
                   reviewed_edge_pixels=int(reference_edge.sum()), predicted_edge_pixels=int(predicted_edge.sum()))
    tparts, pparts = significant_parts(o, include_contained=True)
    t = o.truth_ids > 0
    p = o.pred_ids > 0
    # Any pixel of the same original ID outside the scored region counts as partial.
    # No area from the excluded region contributes to ECD, IoU or any headline score.
    partial = {"reviewed": np.isin(o.truth_ids, np.unique(truth[~valid])),
               "predicted": np.isin(o.pred_ids, np.unique(pred[~valid]))}
    if coverage is not None:
        coverage.append((o.truth_area[t], partial["reviewed"][t]))
    t_diam = 2 * np.sqrt(o.truth_area * pixel_area / np.pi)
    p_diam = 2 * np.sqrt(o.pred_area * pixel_area / np.pi)
    hit = o.matched >= 0
    reverse = np.full(len(o.pred_ids), -1, dtype=np.int64)
    reverse[o.matched[hit]] = np.flatnonzero(hit)
    relative = np.full(len(o.truth_ids), np.nan)
    relative[hit] = np.abs(p_diam[o.matched[hit]] / t_diam[hit] - 1)
    covered = np.zeros(len(o.truth_ids), dtype=bool)
    covered[o.truth_index[o.pred_ids[o.pred_index] > 0]] = True
    masks = {
        "uncovered_reviewed": t & ~covered,
        "over_split": t & (tparts >= 2), "merged": p & (pparts >= 2),
        "unmatched_reviewed": t & ~hit, "unmatched_predicted": p & (reverse < 0)
    }
    metrics.update({key: int(mask.sum()) for key, mask in masks.items()})
    metrics.update(topology_counts(tparts, pparts))
    metrics["matched"] = int(hit.sum())
    for side, d in (("reviewed", t_diam[t]), ("predicted", p_diam[p])):
        metrics.update({f"{side}_{k}": v for k, v in distribution(d).items() if k != "n"})
    if grain_writer is not None:
        for side, ids, other, areas, diam, xy, match, parts, issue in (
            ("reviewed", o.truth_ids, o.pred_ids, o.truth_area, t_diam, o.truth_xy, o.matched, tparts, "over_split"),
            ("predicted", o.pred_ids, o.truth_ids, o.pred_area, p_diam, o.pred_xy, reverse, pparts, "merged")
        ):
            for i in np.flatnonzero(ids):
                j = match[i]
                issues = ([issue] if parts[i] >= 2 else []) + (["unmatched"] if j < 0 else [])
                if side == "reviewed" and not covered[i]:
                    issues.append("no_overlap")
                rel = None if j < 0 else relative[i if side == "reviewed" else j]
                grain_writer.writerow([*map(csv_cell, identity), side, ids[i], *np.round(xy[i], 3), areas[i],
                                       diam[i], other[j] if j >= 0 else None, rel, parts[i], "+".join(issues),
                                       int(partial[side][i])])
    positions = {key: (o.truth_xy if key in ("over_split", "unmatched_reviewed", "uncovered_reviewed") else o.pred_xy)[mask]
                 for key, mask in masks.items()}
    return metrics, positions, (t_diam[t], p_diam[p], relative[t])


def size_summary(batches):
    """Use one pair of reviewed cut points for both models. Never use them for model selection."""
    data = {method: tuple(np.concatenate(fields) for fields in zip(*batches[method], strict=True))
            for method in METHODS}
    reference = data["before"][0]
    if not np.array_equal(reference, data["after"][0]):
        raise ValueError("모델 간 검수 ECD 또는 검수 결정립 순서가 다릅니다.")
    stats = {"reviewed": distribution(reference)}
    lo, hi = stats["reviewed"]["d10_nm"], stats["reviewed"]["d90_nm"]
    masks = size_masks(reference, (lo, hi))
    groups = {key: {"reviewed": int(mask.sum())} for key, mask in masks.items()}
    for mode, (_, prediction, relative) in data.items():
        stats[mode] = distribution(prediction)
        predicted_masks = size_masks(prediction, (lo, hi))
        for key, mask in masks.items():
            matched = relative[mask]
            predicted = int(predicted_masks[key].sum())
            valid = matched[np.isfinite(matched)]
            groups[key][mode] = dict(
                predicted=predicted, matched=len(valid), unmatched=len(matched)-len(valid),
                count_error=abs(predicted-len(matched))/len(matched) if len(matched) else None,
                recall=len(valid)/len(matched) if len(matched) else None,
                matched_ecd_error=float(valid.mean()) if len(valid) else None)
    return stats, groups


def coverage_summary(batches, coverage, low):
    """Separate full labels from clipped remnants. Keep D10 and every original denominator."""
    groups = {}
    for mode in METHODS:
        if len(coverage[mode]) != len(batches[mode]):
            raise ValueError("결정립 검수 범위와 평가 영상 수가 다릅니다.")
        area, partial = (np.concatenate(col) for col in zip(*coverage[mode], strict=True))
        d = np.concatenate([row[0] for row in batches[mode]])
        hits = np.isfinite(np.concatenate([row[2] for row in batches[mode]]))
        if len(area) != len(d) or len(partial) != len(d) or len(hits) != len(d):
            raise ValueError("검수 결정립과 대응 결과의 개수가 다릅니다.")
        if mode == "before":
            reference = (area, partial)
        elif any(not np.array_equal(x, y) for x, y in zip(reference, (area, partial))):
            raise ValueError("두 모델의 결정립 검수 영역이 다릅니다.")
        subsets = {"small_complete": (d < low) & ~partial, "small_partial": (d < low) & partial,
                   "px_1_3": area <= 3, "px_4_15": (area >= 4) & (area <= 15), "px_16_up": area >= 16}
        for key, mask in subsets.items():
            count, matched = int(mask.sum()), int(hits[mask].sum())
            entry = groups.setdefault(key, {"reviewed": count})
            entry[mode] = {"matched": matched, "recall": matched/count if count else None}
    return groups


def trend(before, after):
    """Classify the observed direction only. No statistical or deployment claim."""
    if any(m.get(k) is None for k in MEASURES for m in (before, after)):
        return "incomplete"
    changes = [(after[k]-before[k]) * (-1 if k.endswith("error") else 1) for k in MEASURES]
    up, down = max(changes) > 1e-12, min(changes) < -1e-12
    return "mixed" if up and down else "better" if up else "worse" if down else "same"


def summary(items):
    macro = summarize(items)
    macro["mean_count_size_error"] = ((macro["count_error"]+macro["size_error"])/2
                                       if macro["complete_size_count"] == macro["images"] else None)
    totals = {k: sum(item["metrics"][k] for item in items)
              for k in (*ERRORS, "matched", "reviewed_count", "predicted_count")}
    totals.update(topology_rates(totals, totals["reviewed_count"], totals["predicted_count"]))
    marked = [row for row in items if row["metrics"]["reviewed_edge_pixels"]]
    macro["edge_images"] = len(marked)
    macro["edge_dies"] = len({normalize(row["die"]) for row in marked})
    macro["edge_only_f1_2px"] = summarize(marked)["boundary_f1_2px"] if marked else None
    totals.update(weak_hits=macro["weak_hits"], weak_pixels=macro["weak_pixels"])
    return macro, totals


def boundary_goal(macro):
    """Keep the established F1. Boundary-free images cannot turn a miss into a pass."""
    score = macro["boundary_f1_2px"]
    nonempty = macro["edge_only_f1_2px"]
    passed = None if nonempty is None else min(nonempty, score) > BOUNDARY_TARGET
    return dict(target=BOUNDARY_TARGET, comparison=">", metric="boundary_f1_2px", score=score,
                edge_only_score=nonempty, passed=passed, weak_images=macro["weak_images"],
                weak_dies=macro["final_weak_recall_n"], weak_pixels=macro["weak_pixels"])


def finalize(report, rows, batches, coverage=None):
    methods = {method: [] for method in METHODS}
    fields = {}
    dies = defaultdict(lambda: {m: [] for m in METHODS})
    names = {}
    for r in rows:
        name, die, sid = r["method"], r["die"], r["sample"]
        key = normalize(die)
        names.setdefault(key, die)
        values = {k: r[k] for k in (*MEASURES, *BOUNDARY, *ERRORS, "matched", "reviewed_count", "predicted_count",
                                     "reviewed_median_ecd_nm", "predicted_median_ecd_nm")}
        item = {"die": die, "id": sid, "metrics": values}
        methods[name].append(item)
        dies[key][name].append(item)
        field = fields.setdefault((key, sid), {"die": die, "sample": sid, "index": r["index"]})
        if r.get("weak_map"):
            field["weak_preview"] = True
        field[name] = values
    report["paired_ecd"] = paired_ecd(methods["before"], methods["after"])
    report["inference_routes"] = {name: dict(Counter(r.get("inference_route", "unknown")
                                                      for r in rows if r["method"] == name))
                                  for name in METHODS}
    report["per_sample"] = list(fields.values())
    for r in rows:
        item = fields[normalize(r["die"]), r["sample"]]
        item.setdefault("inference", {})[r["method"]] = {"route": r.get("inference_route", "unknown"),
                                                        "texture": r.get("texture"),
                                                      "affinity_score": r.get("affinity_score")}
    report["die_macro"], report["totals"] = {}, {}
    for method, items in methods.items():
        report["die_macro"][method], report["totals"][method] = summary(items)
    report["per_die"] = []
    for key, items in dies.items():
        entry = {"die": names[key], "images": len(items["before"])}
        for method in METHODS:
            macro, totals = summary(items[method])
            entry[method] = {**{k: macro[k] for k in (*MEASURES, *BOUNDARY[:5], "weak_images", "mean_count_size_error", "ecd_measured")}, **totals}
        entry["trend"] = trend(entry["before"], entry["after"])
        report["per_die"].append(entry)
    report["distribution"], report["size_bands"] = size_summary(batches)
    if coverage is not None:
        report["label_coverage"] = coverage_summary(batches, coverage, report["distribution"]["reviewed"]["d10_nm"])
    a, b = (report["die_macro"][method] for method in METHODS)
    before, after = (report["checkpoints"][m] for m in METHODS)
    reason = {}
    if not report["paired_ecd"]["complete"]:
        reason["missing_ecd"] = "ECD 측정 누락 · 전체 직경 개선 판정을 보류합니다. 공통 영상만 따로 확인하세요."
    if before["sha256"] == after["sha256"]:
        reason["same_identity"] = "두 가중치의 SHA-256이 같습니다. 동일 모델을 반복 측정한 결과입니다."
    if report["source"] == "synthetic":
        reason["synthetic"] = "합성 자료로 실행한 기능 시험입니다. 실측 시료에서 성능을 확인하세요."
    if len(dies) < 2:
        reason["single_die"] = "최종 평가 Die가 1개라서 Die 간 변동을 판단할 수 없습니다."
    if any(not c["checkpoint_development_ids_checked"] and not c.get("pair_compatible") for c in (before, after)):
        reason["unknown_history"] = "과거 학습 식별자가 없는 가중치가 있습니다. 자료 독립성을 별도로 확인하세요."
    if any(c.get("pair_compatible") for c in (before, after)):
        reason["r3_history"] = "R3 원본 모델의 개발 이력에는 개별 원본 식별자가 없어 전체 대조가 불가능합니다."
    if report.get("previous_test_overlap"):
        reason["reused"] = "이 PC의 이전 평가에 사용된 시험 영상이 포함되어 있습니다. 반복 측정도 채택 판단을 보류합니다. 독립적인 평가에는 새 Die를 사용하세요."
    for method, label in (("before", "기준"), ("after", "후보")):
        routes = report["inference_routes"][method]
        texture = routes.get("reference_texture", 0)
        fragmented = routes.get("reference_fragmentation", 0)
        if texture or fragmented:
            reason["reference_"+method] = (f"{label} 모델은 {texture+fragmented}장에서 시작 R3를 사용했습니다. "
                                           f"밝기 변화 범위 이탈 또는 측정 불가 {texture}장, 과분할 위험 {fragmented}장입니다.")
    if any(d["trend"] in ("worse", "mixed") for d in report["per_die"]):
        reason["die_regression"] = "지표가 악화된 Die가 있습니다. 해당 영상의 경계와 크기별 오차를 확인하세요."
    total_a, total_b = (report["totals"][m] for m in METHODS)
    if total_b["merge_excess"] > total_a["merge_excess"]:
        reason["merge_regression"] = "같은 검수 결정립 수에서 병합 초과 수가 늘었습니다. 얇은 경계가 사라진 위치를 확인하세요."
    if total_b["split_excess"] > total_a["split_excess"]:
        reason["split_regression"] = "같은 검수 결정립 수에서 분할 초과 수가 늘었습니다. 한 결정립이 여러 조각으로 나뉜 위치를 확인하세요."
    if total_b["unmatched_reviewed"] > total_a["unmatched_reviewed"]:
        reason["reduced_coverage"] = "후보와 대응되지 않은 검수 결정립이 늘었습니다. 미대응 위치를 검토하세요."
    if any(group["after"]["matched"] < group["before"]["matched"] for group in report["size_bands"].values()):
        reason["size_band_regression"] = "크기별로 대응 수가 줄어든 구간이 있습니다. 해당 구간의 검출 결과를 확인하세요."
    if a["weak_pixels"] != b["weak_pixels"]:
        raise ValueError("모델의 약한 경계 검수 범위가 다릅니다.")
    if b["weak_pixels"] and b["final_weak_recall"] < a["final_weak_recall"]:
        reason["weak_regression"] = "약한 경계 재현율이 낮아졌습니다. 약한 경계로 표시한 위치를 확인하세요."
    if b["boundary_f1_1px"] < a["boundary_f1_1px"] or b["boundary_one_to_one_f1_2px"] < a["boundary_one_to_one_f1_2px"]:
        reason["localization_regression"] = "1화소 F1 또는 일대일 경계 F1이 낮아졌습니다. 경계 위치와 중복 검출을 확인하세요."
    report["boundary_goal"] = boundary_goal(b)
    if report["boundary_goal"]["passed"] is False:
        reason["boundary_goal"] = "후보가 경계 F1 0.90 초과 목표를 충족하지 못했습니다."
    elif report["boundary_goal"]["passed"] is None:
        reason["no_boundaries"] = "검수 경계가 있는 영상이 없어 경계 검출 성능을 판정할 수 없습니다."
    outcome = trend(a, b)
    report["decision"] = {"trend": outcome, "status": "review" if outcome == "better" and not reason else "hold",
                          "reasons": list(reason)}
    report["warnings"] = list(reason.values())
    report["delta"] = {key: b[key]-a[key] if a[key] is not None and b[key] is not None else None
                       for key in (*MEASURES, *BOUNDARY[:5], "mean_count_size_error")}
    return report


def per_die_rows(report):
    return [dict(die=d["die"], images=d["images"], trend=d["trend"], method=mode, **d[mode])
            for d in report["per_die"] for mode in METHODS]
