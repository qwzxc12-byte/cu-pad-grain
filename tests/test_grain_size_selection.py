"""Independent toy fields for size-aware checkpoint selection and merge diagnostics."""
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest

import numpy as np
from PIL import Image

sys.path.insert(0, str(Path(__file__).resolve().parents[1]/"tools"))
import grain_nn as nn
import grain_assessment as assessment


def sample(truth, prediction, limits, scale=1, die="A"):
    valid = np.ones_like(truth, dtype=bool)
    o = nn.grain_overlap(prediction, truth, valid)
    metrics = nn.region_metrics(prediction, truth, valid, scale, overlap=o)
    metrics["final_f1"] = metrics["boundary_f1_2px"]
    metrics["size_recall"] = nn.size_counts(o, scale, limits)
    return dict(die=die, metrics=metrics)


class SizeSelection(unittest.TestCase):
    def test_iou_half_exact_one_to_one_not_many_and_sparse_ids(self):
        truth = np.array([[7]*4 + [2000000000]*4 + [5]*12], dtype=np.uint32)
        pred = np.array([[1]*8 + [2]*12], dtype=np.uint32)
        limits = (3., 3.5)
        summary = nn.summarize([sample(truth, pred, limits)])
        s = summary["size_recall"]
        self.assertEqual(s["small"], dict(reviewed=2, matched=1, recall=.5))
        self.assertEqual(s["middle"], dict(reviewed=0, matched=0, recall=None))
        self.assertEqual(s["large"], dict(reviewed=1, matched=1, recall=1.))
        self.assertAlmostEqual(s["weighted_recall"], 2/3)
        self.assertEqual((s["merge_excess"], s["split_excess"], s["merged"]), (1, 0, 1))
        self.assertAlmostEqual(s["merge_excess_rate"], 1/3)
        self.assertAlmostEqual(s["merged_rate"], 1/2)

    def test_equal_cutpoints_and_empty_predictions_not_perfect(self):
        truth = np.array([[1, 1, 2, 2]], np.uint32)
        d = 2*np.sqrt(2*63/np.pi)
        row = sample(truth, truth*0, (d, d), scale=63)
        m = nn.selection_metrics(nn.summarize([row]))
        self.assertEqual(m["size_recall"]["middle"], dict(reviewed=2, matched=0, recall=0.))
        self.assertEqual(m["size_recall"]["weighted_recall"], 0.)
        self.assertIsNone(m["size_recall"]["merged_rate"])
        self.assertIsNone(m["selection_loss"])
        self.assertEqual(nn.selection_rank(m)[0], -np.inf)

    def test_pool_hits_not_mean_of_field_recalls_or_dies(self):
        a = np.arange(1, 13, dtype=np.uint32)[None, :].repeat(4, axis=1)
        b = np.ones((1, 4), np.uint32)
        m = nn.summarize([sample(a, a*0+1, (3, 4)), sample(b, b, (3, 4), die="B")])
        s = m["size_recall"]
        self.assertAlmostEqual(s["small"]["recall"], 1/13)
        self.assertEqual((s["merged"], s["merge_excess"]), (1, 11))
        self.assertEqual(nn.summarize([sample(a*0+1, a, (3, 4))])["size_recall"]["split_excess"], 11)
        with self.assertRaises(ValueError):
            nn.summarize([sample(a, a, (3., 4.)), sample(b, b, (2., 4.))])

    def test_size_selection_can_reverse_error_rank_and_preserves_missing_rule(self):
        def calculate(error, hits, merged):
            base = dict(count_error=error, size_error=error, instance_f1_50=.7, final_f1=.8, final_f1_1px=.6, final_weak_recall=.5,
                        complete_size_count=1, images=1, size_recall=dict(weighted_recall=hits,
                        small=dict(recall=hits), merge_excess_rate=merged, split_excess_rate=.2))
            return nn.selection_metrics(base)
        old, new = calculate(.11, .2, .2), calculate(.14, .5, .1)
        self.assertAlmostEqual(new["selection_loss"], .1*.14+.15*.5+.12*.1+.08*.2+.10*.3+.20*.2+.10*.4+.15*.5)
        self.assertGreater(nn.selection_rank(new), nn.selection_rank(old))
        missing = {**new, "mean_count_size_error": None}
        self.assertLess(nn.selection_rank(missing), nn.selection_rank(old))
        history = [dict(epoch=1, **old, s5=old), dict(epoch=2, **new, s5=old)]
        c = nn.compare_epoch_choices(history, 2)
        self.assertEqual(c["error_only_best_epoch"], 1)
        self.assertLess(c["r3_error_reduction"], 0)
        self.assertGreater(c["r3_loss_reduction"], 0)

    def test_tune_only_calibrated_diameters_after_exclusions(self):
        with TemporaryDirectory() as path:
            root = Path(path)
            labels = np.ones((12, 12), dtype="<u4")
            labels[:, 5:] = 2
            labels[:, :2] = 140
            labels.tofile(root/"labels.u32")
            Image.fromarray(np.full_like(labels, 255, dtype=np.uint8)).save(root/"roi.pgm")
            uncertain = np.zeros_like(labels, dtype=np.uint8)
            uncertain[4:6, 6:9] = 255
            Image.fromarray(uncertain).save(root/"uncertain.pgm")
            nn.json_write(root/"sample.json", dict(px_w_nm=7, px_h_nm=9))
            row = dict(id="field", path=root, split="tune")
            expected = np.percentile(2*np.sqrt(np.array([24., 34.])*63/np.pi), [10,90])
            np.testing.assert_allclose(nn.tune_size_limits([row]), expected)
            for split in ("test", "train"):
                with self.assertRaisesRegex(ValueError, "tune"):
                    nn.tune_size_limits([dict(row, split=split, path=root/"missing")])

    def test_heldout_and_tune_agree_at_quantile_ties(self):
        t = np.arange(1, 26, dtype=np.uint32)[None, :].repeat(np.arange(1,26), axis=1)
        p = t.copy()
        p[p < 7] = 3
        m, _, fields = assessment.field_details(p, t, t > 0, 123)
        dist, bands = assessment.size_summary({name:[fields] for name in ("before","after")})
        cut = (dist["reviewed"]["d10_nm"], dist["reviewed"]["d90_nm"])
        s = nn.summarize([sample(t,p,cut,scale=123)])["size_recall"]
        for key in ("small","middle","large"):
            self.assertEqual(bands[key]["before"]["recall"], s[key]["recall"])
        self.assertEqual(m["merge_excess"], s["merge_excess"])
        self.assertEqual(m["split_excess"], s["split_excess"])
