"""Independent all-synthetic checks for the held-out evaluation contract."""
import csv
import io
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import company_compare as compare
import grain_assessment as ga
import grain_nn as nn


class GrainMeasurements(unittest.TestCase):
    def setUp(self):
        self.truth = np.ones((10, 10), dtype=np.uint32)
        self.truth[:, 5:] = 30001
        self.valid = np.ones_like(self.truth, bool)

    def score(self, pred):
        return ga.field_details(pred, self.truth, self.valid, 8)

    def test_nonconsecutive_id_and_pixel_units(self):
        pred = self.truth * 2
        m, points, (actual, predicted, errors) = self.score(pred)
        np.testing.assert_allclose(actual, 2*np.sqrt(50*8/np.pi))
        np.testing.assert_array_equal(actual, predicted)
        np.testing.assert_array_equal(errors, [0, 0])
        self.assertEqual(m["matched"], 2)
        self.assertEqual(m["instance_f1_50"], 1)
        self.assertFalse(any(len(x) for x in points.values()))
        self.assertEqual(m["predicted_sd_nm"], 0)
        self.assertEqual(m["reviewed_d50_nm"], m["reviewed_median_ecd_nm"])

    def test_merge_preserves_one_to_one_at_exact_half(self):
        m, points, (_, _, errors) = self.score(np.ones_like(self.truth))
        self.assertEqual(m["merged"], 1)
        self.assertEqual(m["over_split"], 0)
        self.assertEqual(m["matched"], 1)
        self.assertEqual(m["unmatched_reviewed"], 1)
        self.assertEqual(m["unmatched_predicted"], 0)
        self.assertEqual(m["instance_f1_50"], 2/3)
        self.assertEqual(np.isnan(errors).sum(), 1)
        np.testing.assert_allclose(points["merged"], [[4.5, 4.5]])

    def test_many_wholly_contained_grains_are_counted(self):
        labels = np.repeat(np.arange(1, 17).reshape(4, 4), 4, 0).repeat(4, 1)
        valid = labels > 0
        all_one = np.ones_like(labels)
        merge, _, _ = ga.field_details(all_one, labels, valid, 1.)
        split, _, _ = ga.field_details(labels, all_one, valid, 1.)
        self.assertEqual(merge["merged"], 1)
        self.assertEqual(merge["unmatched_reviewed"], 16)
        self.assertEqual(merge["uncovered_reviewed"], 0)
        self.assertEqual(split["over_split"], 1)

    def test_split_and_centres_ignore_excluded_pixels(self):
        pred = self.truth.copy()
        pred[:5, :5] = 8
        self.valid[:2] = False
        m, pts, _ = self.score(pred)
        self.assertEqual((m["over_split"], m["merged"], m["unmatched_predicted"]), (1, 0, 1))
        np.testing.assert_allclose(pts["over_split"], [[2, 5.5]])
        np.testing.assert_allclose(pts["unmatched_predicted"], [[2, 3]])
        self.assertEqual(m["instance_f1_50"], 4/5)

    def test_minimum_overlap_and_zero_predictions(self):
        pred = self.truth.copy()
        pred[:1, :3] = 20
        self.assertEqual(self.score(pred)[0]["over_split"], 0)
        pred[:1, :4] = 20
        self.assertEqual(self.score(pred)[0]["over_split"], 1)
        m, _, (truth, predicted, errors) = self.score(np.zeros_like(self.truth))
        self.assertEqual((m["unmatched_reviewed"], m["predicted_count"], m["count_error"]), (2, 0, 1))
        self.assertEqual(m["uncovered_reviewed"], 2)
        self.assertIsNone(m["size_error"])
        self.assertIsNone(m["predicted_mean_nm"])
        self.assertFalse(len(predicted))
        self.assertTrue(np.isnan(errors).all())

    def test_per_grain_output_and_text_ids(self):
        stream = io.StringIO()
        ga.field_details(self.truth, self.truth, self.valid, 8, grain_writer=csv.writer(stream),
                         identity=("after", "=SUM(2)", " +A"))
        entries = list(csv.DictReader(io.StringIO(stream.getvalue()), fieldnames=ga.GRAIN_FIELDS))
        self.assertEqual(len(entries), 4)
        self.assertTrue(all(v["grain_id"] == v["matched_id"] for v in entries))
        self.assertEqual(entries[0]["die"], "'=SUM(2)")
        self.assertEqual(entries[0]["sample"], "' +A")
        self.assertEqual(entries[0]["x_px"], "2.0")

    def test_pooled_quantiles_bands_and_missing_match(self):
        a = np.arange(1., 12.)
        b = a[1:] * 2
        stats, bands = ga.size_summary({"before": [(a, a, np.zeros_like(a))],
                                        "after": [(a, b, np.r_[np.nan, np.ones(10)])]})
        d = stats["reviewed"]
        self.assertEqual((d["n"],d["mean_nm"],d["d10_nm"],d["d50_nm"],d["d90_nm"]), (11,6,2,6,10))
        self.assertAlmostEqual(d["sd_nm"], np.sqrt(10.))
        self.assertEqual([x["reviewed"] for x in bands.values()], [1,9,1])
        self.assertEqual(bands["small"]["after"]["recall"], 0)
        self.assertIsNone(bands["small"]["after"]["matched_ecd_error"])
        self.assertEqual(bands["large"]["after"]["matched_ecd_error"], 1.)
        self.assertEqual(bands["middle"]["after"]["matched"], 9)
        d, groups = ga.size_summary({k:[(np.array([1.]), np.array([]), np.array([np.nan]))] for k in ga.METHODS})
        self.assertIsNone(groups["large"]["before"]["recall"])
        self.assertIsNone(d["after"]["sd_nm"])

    def test_distribution_invalid_and_changed_reference(self):
        for x in (-1, 0, np.nan, np.inf):
            with self.assertRaises(ValueError):
                ga.distribution([x])
        with self.assertRaisesRegex(ValueError, "순서"):
            ga.size_summary({"before": [(np.array([1.]),)*3], "after": [(np.array([2.]),)*3]})


class Assessment(unittest.TestCase):
    def compare_fields(self, *, missing=False, same=False):
        truth = np.array([[1]*6 + [2]*6]*8, np.uint32)
        merge, no = np.ones_like(truth), np.zeros_like(truth)
        valid = no == 0
        rows, batches, checkpoints = [], {}, {}
        for method in ga.METHODS:
            batches[method] = []
            checkpoints[method] = dict(sha256="same" if same else method, checkpoint_development_ids_checked=True)
            for i, die in enumerate(["A", " a ", "B"], 1):
                pred = merge if method=="before" and i < 3 else truth
                if method=="after" and missing and i == 2:
                    pred = no
                measured, _, batch = ga.field_details(pred, truth, valid, 1.)
                rows.append(dict(method=method, die=die, sample=str(i), index=i, **measured))
                batches[method].append(batch)
        return ga.finalize(dict(checkpoints=checkpoints, source="real"), rows, batches)

    def test_equal_die_weight_and_no_automatic_promotion(self):
        result = self.compare_fields()
        self.assertEqual(len(result["per_die"]), 2)
        self.assertEqual(result["per_die"][0]["images"], 2)
        self.assertEqual([d["trend"] for d in result["per_die"]], ["better","same"])
        self.assertEqual(result["delta"]["count_error"], -.25)
        self.assertEqual(result["decision"]["status"], "review")
        self.assertEqual(result["totals"]["before"]["merged"], 2)
        self.assertEqual(len(ga.per_die_rows(result)), 4)
        result = self.compare_fields(same=True)
        self.assertEqual(result["decision"]["status"], "hold")
        self.assertIn("same_identity", result["decision"]["reasons"])

    def test_missing_is_not_improvement(self):
        result = self.compare_fields(missing=True)
        self.assertEqual(result["decision"]["status"], "hold")
        self.assertEqual(result["decision"]["trend"], "incomplete")
        self.assertIn("missing_ecd", result["decision"]["reasons"])
        self.assertIsNone(result["delta"]["mean_count_size_error"])
        self.assertEqual(result["paired_ecd"]["common_images"], 2)
        self.assertEqual(result["die_macro"]["after"]["no_detection"], 1)
        json.dumps(result, allow_nan=False)

    def test_report_escapes_user_ids_and_supports_incomplete_measurements(self):
        r = self.compare_fields(missing=True)
        r.update(format="test", mode="pair", pair_threshold=.4, device="cpu", runner_sha256="a"*64,
                 torch_version="test", test_sha256="b"*64, split_counts=dict(train=1,tune=1,test=3))
        for checkpoint in r["checkpoints"].values():
            checkpoint["file"] = "model.pt"
        r["per_sample"][0]["sample"] = '<label>&"'
        with TemporaryDirectory() as temp:
            path = Path(temp)/"report.html"
            compare.write_html(path,r)
            html = path.read_text("utf8")
            self.assertIn("&lt;label&gt;&amp;&quot;",html)
            self.assertNotIn("<label>", html)
            self.assertIn("측정 불완전",html)
            self.assertEqual(html.count("<img "),6)
            self.assertIn("errors/field-0001.png",html)

    def test_partial_tradeoff_must_stay_visible(self):
        a = dict(count_error=.15, size_error=.2, instance_f1_50=.8, boundary_f1_2px=.8)
        self.assertEqual(ga.trend(a, dict(a, count_error=0., instance_f1_50=.7)), "mixed")
        self.assertEqual(ga.trend(a, dict(a, boundary_f1_2px=.6)), "worse")
        self.assertEqual(ga.trend(a, a), "same")

    def test_evaluation_requires_cuda_even_in_legacy_auto_mode(self):
        with patch.object(compare.torch.cuda, "is_available", return_value=False):
            for mode in ("auto", "cpu", "cuda"):
                with self.assertRaisesRegex(ValueError, "CUDA"):
                    compare.evaluation_device(mode)
        with patch.object(compare.torch.cuda, "is_available", return_value=True):
            self.assertEqual(compare.evaluation_device("auto"), "cuda")
            self.assertEqual(compare.evaluation_device("cuda"), "cuda")
            with self.assertRaisesRegex(ValueError, "CUDA"):
                compare.evaluation_device("cpu")

    def test_preflight_both_models_before_scoring(self):
        def model(history):
            return SimpleNamespace(starting_checkpoint_sha256="a"*64, pair_compatible=True, split_lineage=history)
        row = dict(die="DIE-1",split="test",id="test",original="A")
        args = SimpleNamespace(before=Path("before.pt"),after=Path("after.pt"),mode="pair",
                               dataset=Path(__file__), runner=Path(__file__), device="cuda")
        history = nn.lineage([dict(row, split="train")])
        with TemporaryDirectory() as temp, patch.object(compare, "trained_model", side_effect=[
                (model({}),.5),(model(history),.5)]), patch.object(compare, "reviewed_dataset", return_value=("real",[row])), \
             patch.object(compare.torch.cuda, "is_available", return_value=True), \
             patch.object(compare, "test_fingerprints", return_value=([],"digest")), \
             patch.object(compare, "predict") as predict, patch.object(compare, "run_rust") as run:
            with self.assertRaisesRegex(ValueError,"후보 모델.*누수"):
                compare.evaluate(args, Path(temp))
            run.assert_not_called()
            predict.assert_not_called()

    def test_only_test_pixels_are_extracted(self):
        from test_r3_epoch_cuda import fixture
        with TemporaryDirectory() as temp:
            root = Path(temp)
            fixture(root)
            for by_samples in (False,True):
                target = root/str(by_samples)
                target.mkdir()
                source, rows = compare.reviewed_dataset(root if by_samples else root/"dataset.zip", target,
                                                         sample_set=by_samples)
                self.assertEqual(source, "synthetic")
                for r in rows:
                    self.assertTrue((r["path"]/"sample.json").exists())
                    for file in ("image.pgm", "labels.u32", "roi.pgm"):
                        self.assertEqual((r["path"]/file).exists(),r["split"]=="test")

    def test_prior_test_warning_uses_local_keys_only(self):
        with TemporaryDirectory() as temp:
            root = Path(temp)
            key = "original:"+"b"*64
            self.assertFalse(compare.previous_overlap(root, [key]))
            (root/"first/report").mkdir(parents=True)
            nn.json_write(root/"first/report/test-keys.json", [key])
            self.assertTrue(compare.previous_overlap(root, [key]))
            self.assertFalse(compare.previous_overlap(root, ["another"]))
