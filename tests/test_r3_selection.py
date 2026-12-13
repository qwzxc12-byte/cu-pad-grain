"""R3 selection tests use tiny arrays and predetermined epoch scores."""
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import numpy as np
from PIL import Image

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import grain_nn as nn
import r3_pair


def metrics(error, instance=.8, boundary=.7):
    return dict(mean_count_size_error=error, instance_f1_50=instance, final_f1=boundary)


def epoch(number, r3, s5, **kwargs):
    return dict(epoch=number, s5=metrics(s5), **metrics(r3, **kwargs))


class EpochComparison(unittest.TestCase):
    def test_different_winners_compared_on_r3_scale(self):
        a, b = epoch(1, .09, .7), epoch(2, .31, .01)
        c = nn.compare_epoch_choices([a, b], 1)
        self.assertEqual((c["r3_best_epoch"], c["s5_best_epoch"]), (1, 2))
        self.assertFalse(c["s5_best_is_r3_optimal"])
        self.assertAlmostEqual(c["r3_error_reduction"], .22)

    def test_f1_tiebreak_then_earliest(self):
        history = [epoch(1, .1, .8, instance=.5), epoch(2, .1, .7, boundary=.6),
                   epoch(3, .1, .6), epoch(4, .1, .5)]
        self.assertEqual(max(history, key=nn.selection_rank)["epoch"], 3)
        self.assertTrue(nn.compare_epoch_choices(history, 3)["s5_best_is_r3_optimal"])
        history[0]["s5"] = metrics(.01)
        self.assertFalse(nn.compare_epoch_choices(history, 3)["s5_best_is_r3_optimal"])

    def test_incomplete_measurements_never_become_a_gain(self):
        c = nn.compare_epoch_choices([epoch(1, None, .01), epoch(2, .1, .6)], 2)
        self.assertIsNone(c["r3_error_at_s5_best"])
        self.assertIsNone(c["r3_error_reduction"])
        self.assertIsNone(c["s5_best_is_r3_optimal"])
        c = nn.compare_epoch_choices([epoch(1, .08, None)], 1)
        self.assertIsNone(c["s5_best_epoch"])


class PairValidation(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.work = root = Path(directory.name)
        self.row = dict(path=root, split="tune", die="Die1", id="synthetic")
        self.raw = np.arange(256, dtype=np.uint8).reshape(16, 16)
        self.gray = 255-self.raw
        self.roi = self.raw > 15
        self.truth = (1 + (self.raw % 16 >= 8)).astype("<u4") * self.roi
        self.prob = self.gray.astype(np.float32)/255.
        for name, data in (("image", self.raw), ("contrast", self.gray), ("roi", self.roi*255),
                           ("weak", self.roi*255), ("uncertain", (self.raw == 119)*255)):
            Image.fromarray(data.astype(np.uint8)).save(root/(name+".pgm"))
        self.truth.astype("<u4").tofile(root/"labels.u32")
        nn.json_write(root/"sample.json", dict(px_w_nm=3, px_h_nm=5))

    def test_same_full_probability_for_pair_and_s5(self):
        mocked = dict(id="synthetic", die="Die1", metrics=dict(count_error=.1, size_error=.3,
                                                              instance_f1_50=.8, final_f1=.7))
        with patch.object(r3_pair, "segment", return_value=self.truth) as segment, \
             patch.object(nn, "reference_for", return_value=(None, (self.truth, self.roi))), \
             patch.object(nn, "nn_score", return_value=mocked) as s5, \
             patch.object(nn, "read_gray", wraps=nn.read_gray) as read:
            def scorer(gray):
                np.testing.assert_array_equal(gray, self.gray)
                return self.prob
            result = nn.validate_window(SimpleNamespace(runner=None), [(self.row, self.work)],
                                        scorer, .5, True, select_epoch=True, pair_threshold=.4)
            self.assertEqual(sum(c.args[0].name == "contrast.pgm" for c in read.call_args_list), 1)
            segment.assert_called_once()
            prob, raw, roi = segment.call_args.args
            self.assertIs(prob, self.prob)
            np.testing.assert_array_equal(raw, self.raw)
            np.testing.assert_array_equal(roi, self.roi)
            self.assertTrue(s5.called and all(c.args[5] is prob for c in s5.call_args_list))
            self.assertNotIn("threshold", result)
            self.assertEqual(result["s5"]["threshold"], .5)
            self.assertEqual(result["s5"]["mean_count_size_error"], .2)
            self.assertEqual(result["mean_count_size_error"], 0.)
            self.assertEqual(result["final_f1"], 1.)

    def test_empty_prediction_is_ineligible(self):
        with patch.object(r3_pair, "segment", return_value=np.zeros_like(self.truth)):
            row = nn.pair_sample(self.row, self.work, self.prob)
        m = nn.selection_metrics(nn.summarize([row]))
        self.assertIsNone(m["mean_count_size_error"])
        self.assertEqual((m["no_detection"], m["ecd_missing"]), (1, 1))

    def test_other_splits_and_merge_failure(self):
        with patch.object(r3_pair, "segment", side_effect=RuntimeError("merge failed")) as segment:
            for role in ("train", "test"):
                with self.assertRaisesRegex(ValueError, "tune"):
                    nn.pair_sample(dict(self.row, split=role), self.work, self.prob)
            segment.assert_not_called()
            with self.assertRaisesRegex(RuntimeError, "merge failed"):
                nn.pair_sample(self.row, self.work, self.prob)

    def test_changed_restored_score_rejected(self):
        with patch.object(r3_pair, "segment", return_value=self.truth):
            row = nn.pair_sample(self.row, self.work, self.prob)
            prior = dict(epoch=1, **nn.selection_metrics(nn.summarize([row])))
            prior["instance_f1_50"] = .5
            item = self.row, self.work
            with self.assertRaisesRegex(ValueError, "복원"):
                nn.pair_result(self.work, [item], lambda gray: self.prob, [row], item,
                               dict(best_epoch=1, validation_history=[prior]))
