"""Boundary goal, weak labels, and clipping sensitivity for 0.4.32."""
import csv
import io
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parents[1]/"tools"))
import company_compare
import grain_nn as nn
import grain_assessment as ga


class BoundaryAudit(unittest.TestCase):
    def test_radius_exact_pixel_and_many_to_one(self):
        truth = np.zeros((8, 9), bool)
        truth[0, 0] = True
        pred = np.zeros_like(truth)
        pred[0, 2] = True
        pred[2, 0] = True
        pred[1, 1] = True
        _, loose = nn.boundary_prf(pred, truth, nn.distances(truth))
        self.assertEqual((loose["f1"], loose["f1_1px"]), (1., 0.))
        self.assertEqual(nn.strict_boundary_f1(pred, truth), .5)
        self.assertEqual(nn.strict_boundary_f1(truth, pred), .5)
        pred[:] = False
        pred[1, 2] = True
        self.assertEqual(nn.strict_boundary_f1(pred, truth), 0)
        self.assertEqual(nn.strict_boundary_f1(pred*False, truth), 0)
        self.assertEqual(nn.strict_boundary_f1(pred*False, truth*False), 1)

    def test_optimal_not_greedy_assignment(self):
        # The rightmost prediction can only pair with the rightmost reference.
        truth = np.array([[1, 0, 0, 1, 0, 0]], bool)
        pred = np.array([[0, 0, 1, 0, 0, 1]], bool)
        self.assertEqual(nn.strict_boundary_f1(pred, truth), 1.)

    def test_goal_is_strict_and_not_inflated_by_empty_images(self):
        def passed(score, nonempty):
            return ga.boundary_goal(dict(boundary_f1_2px=score, edge_only_f1_2px=nonempty,
                                    weak_images=0, final_weak_recall_n=0, weak_pixels=0))["passed"]
        self.assertIsNone(passed(1, None))
        self.assertFalse(passed(.95, .90))
        self.assertFalse(passed(.9, .91))
        self.assertFalse(passed(.89999999, .91))
        self.assertTrue(passed(.90000000001, .91))

    def test_weak_and_unmarked_fields(self):
        truth = np.ones((16, 16), np.uint32)
        truth[:, 8:] = 3
        valid = truth > 0
        valid[:2] = False
        weak = nn.label_boundaries(truth)
        self.assertEqual(int((weak & valid).sum()), 14)
        def item(die, marked, pred):
            m, _, _ = ga.field_details(pred, truth, valid, 1., weak=marked)
            return {"die": die, "metrics": m}
        empty = item("d3", None, truth)
        self.assertIsNone(empty["metrics"]["final_weak_recall"])
        self.assertIsNone(ga.summary([empty])[0]["final_weak_recall"])
        measured, totals = ga.summary([item("d1", weak, truth), item("d1", weak, truth),
                                       item("d2", weak, np.ones_like(truth)), empty])
        self.assertEqual(measured["final_weak_recall"], .5)
        self.assertEqual(measured["final_weak_recall_n"], 2)
        self.assertEqual((totals["weak_hits"], totals["weak_pixels"]), (28, 42))
        self.assertEqual(measured["weak_images"], 3)
        with self.assertRaises(ValueError):
            ga.field_details(truth, truth, valid, 1., weak=weak[:4])

    def test_clipping_is_a_flag_not_a_new_exclusion(self):
        truth = np.array([[1, 1, 1, 2, 3, 3, 3, 3]], np.uint32)
        valid = truth > 0
        valid[0, 0] = False
        batches, coverage = {}, {}
        for key in ga.METHODS:
            f = io.StringIO()
            coverage[key] = []
            _, _, data = ga.field_details(truth, truth, valid, 1., coverage=coverage[key],
                                     grain_writer=csv.writer(f), identity=(key,"d","s"))
            batches[key] = [data]
            data = list(csv.DictReader(io.StringIO(f.getvalue()), fieldnames=ga.GRAIN_FIELDS))
            self.assertEqual([r["partly_masked"] for r in data], ["1","0","0"]*2)
        result = ga.coverage_summary(batches, coverage, 1.8)
        self.assertEqual(result["small_complete"]["reviewed"], 1)
        self.assertEqual(result["small_partial"]["reviewed"], 1)
        self.assertEqual(result["px_1_3"]["reviewed"], 2)
        self.assertEqual(result["px_4_15"]["after"]["matched"], 1)
        self.assertIsNone(result["px_16_up"]["before"]["recall"])
        coverage["before"][0][1][:] = False
        with self.assertRaisesRegex(ValueError,"영역"):
            ga.coverage_summary(batches, coverage, 1.8)

    def test_weak_or_void_change_invalidates_test_fingerprint(self):
        with TemporaryDirectory() as d:
            path = Path(d)
            row = dict(id="s",die="d",path=path,original="a"*64)
            (path/"image.pgm").write_bytes(b"test")
            values = [company_compare.test_fingerprints([row])]
            for mask in ("weak", "voids", "uncertain"):
                (path/(mask+".pgm")).write_bytes(b"data")
                values.append(company_compare.test_fingerprints([row]))
            self.assertEqual(len(set(v[1] for v in values)), 4)
            self.assertEqual(len(set(tuple(v[0]) for v in values)), 1)


class WeakPanelAndMatching(unittest.TestCase):
    def test_weak_overlay_contains_only_marked_valid_references(self):
        image = np.zeros((32, 48), dtype=np.uint8)
        labels = np.ones(image.shape, dtype=np.uint32)
        labels[:,16:] = 2
        labels[:,32:] = 3
        prediction = labels.copy()
        prediction[prediction==3] = 2
        marked = nn.label_boundaries(labels)
        view = np.asarray(company_compare.weak_panel(image,labels,prediction,labels>0,marked))
        self.assertTrue(np.any(np.all(view == [52,222,252],axis=2)))
        self.assertTrue(np.any(np.all(view == [255,220,108],axis=2)))
        marked[:,20:] = False
        without = np.asarray(company_compare.weak_panel(image,labels,prediction,labels>0,marked))
        self.assertFalse(np.any(np.all(without == [255,220,108],axis=2)))
        self.assertIsNone(company_compare.weak_panel(image,labels,prediction,~marked,marked))
        self.assertIsNone(company_compare.weak_panel(image,labels,prediction,labels>0,~nn.label_boundaries(labels)))

    def test_sparse_flow_matches_exhaustive_small_assignments(self):
        from functools import lru_cache
        rng = np.random.default_rng(20261213)
        for i in range(180):
            p = rng.random((4,5)) < .27
            t = rng.random((4,5)) < .26
            a, b = np.argwhere(p), np.argwhere(t)
            edges = np.sum((a[:,None,:]-b[None,:,:])**2,axis=2)<=4
            @lru_cache(maxsize=None)
            def pairs(index,used):
                if index == len(a):
                    return 0
                best = pairs(index+1,used)
                for nxt in np.flatnonzero(edges[index]):
                    bit = 1 << int(nxt)
                    if not used & bit:
                        best = max(best,1+pairs(index+1,used|bit))
                return best
            value = 2*pairs(0,0)/(len(a)+len(b)) if len(a)+len(b) else 1.
            self.assertEqual(nn.strict_boundary_f1(p,t),value)
            self.assertEqual(nn.strict_boundary_f1(t,p),value)
