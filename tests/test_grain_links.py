"""Synthetic native-link tests. No image, checkpoint or GPU required."""
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest

import numpy as np
from PIL import Image
import torch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import grain_nn as nn
from grain_annotation import prepare_patches, sample_patch
from grain_links import (GrainLinks, LinkAverage, STEPS, _align_flips, _contacts, _mutual_pairs,
                         link_loss, link_scores, refine_regions)
from grain_annotation import supplement_draws


class SmallTraining(unittest.TestCase):
    def test_right_lower_and_uncertain(self):
        labels = np.ones((10, 10), np.uint32)
        labels[4, 4] = 5
        valid = np.ones_like(labels, bool)
        small = nn.small_boundary_mask(labels, valid)
        self.assertEqual(set(map(tuple, np.argwhere(small))), {(3,4),(4,3),(4,4)})
        valid[4, 4] = False
        self.assertFalse(nn.small_boundary_mask(labels, valid).any())
        self.assertFalse(nn.small_boundary_mask(labels*0, valid).any())

    def test_patch_alignment_even_if_small_and_weak_centres_are_empty(self):
        with TemporaryDirectory() as work:
            root = Path(work)
            test = root / "one"
            test.mkdir()
            labels = np.ones((60, 80), np.uint32)
            labels[30:] = 2
            labels.astype("<u4").tofile(test/"labels.u32")
            a = np.uint8(labels*30)
            for name, data in (("image",a),("contrast",a),("roi",a>0)):
                Image.fromarray(np.uint8(data)).save(test/(name+".pgm"))
            row = dict(path=test, split="train", id="one")
            args = SimpleNamespace(run=root)
            for role in ("test","tune"):
                with self.assertRaisesRegex(ValueError, "train"):
                    prepare_patches(args, [dict(row,split=role)], root, links=True)
            paths, = prepare_patches(args, [row], root, links=True)
            rng = np.random.default_rng(777)
            for i in range(8):
                planes, ids, weights = sample_patch(paths, i, rng)
                valid = planes[2] > 0
                self.assertEqual(planes.shape,(5,128,128))
                np.testing.assert_array_equal(planes[4][valid], ids[valid]*30)
                np.testing.assert_allclose(weights[valid], 1/(28*76))
            plain, = prepare_patches(args, [row], root, links=False)
            self.assertIsNone(sample_patch(plain, 0, rng)[1])

    def test_ignored_endpoint_has_no_loss_or_gradient(self):
        logits = torch.zeros((1,2,2,3),requires_grad=True)
        valid = torch.ones(1,1,2,3)
        valid[0,0,0,1] = 0
        truth = torch.tensor([[[[1, 1, 2], [1, 2, 2]]]])
        inv = torch.ones_like(valid)
        inv[0,0,1,2] = .01
        loss = link_loss(lambda image: logits, valid, truth, valid, inv)
        self.assertAlmostEqual(loss.item(), np.log(2), places=6)
        loss.backward()
        grad = logits.grad
        self.assertEqual(grad[0,0,0,0], 0)
        self.assertEqual(grad[0,0,0,1], 0)
        self.assertEqual(grad[0,1,0,1], 0)
        self.assertLess(grad[0,0,1,0],0)
        self.assertGreater(grad[0,0,1,1],0)
        self.assertTrue(torch.isfinite(grad).all())
        self.assertEqual(link_loss(lambda image: logits, valid, truth, valid*0, inv).item(),0)

    def test_tiled_matches_full_native_field(self):
        torch.manual_seed(123)
        net = GrainLinks().eval()
        raw = np.random.default_rng(123).integers(0,256,(67,85),dtype=np.uint8)
        np.testing.assert_allclose(link_scores(net, raw, tile=32), link_scores(net,raw), atol=2.e-6)
        self.assertEqual(link_scores(net, np.zeros((1,1), np.uint8)).shape, (8,1,1))


def scores_from(labels):
    cuts = np.zeros((8, *labels.shape), np.float32)
    for j, d in enumerate(STEPS):
        cuts[2*j, :, :-d] = labels[:, :-d] != labels[:, d:]
        cuts[2*j+1, :-d, :] = labels[:-d, :] != labels[d:, :]
    return cuts


class DirectionalCuts(unittest.TestCase):
    def test_rescue_one_pixel_stripe_and_zero_background(self):
        base = np.ones((12,14),np.uint32)
        base[:2] = 0
        truth = base.copy()
        truth[2:,6] = 2
        truth[2:,7:] = 3
        cuts = scores_from(truth)
        pred = refine_regions(base, cuts)
        self.assertEqual(pred.dtype,np.uint32)
        self.assertTrue(np.array_equal(pred > 0, base > 0))
        self.assertEqual(len(np.unique(pred[base>0])),3)
        self.assertEqual(len(np.unique(pred[2:,6])),1)
        np.testing.assert_array_equal(pred.T, refine_regions(base.T, scores_from(truth.T)))

    def test_isolated_spot_needs_good_boundary_and_orphans_stay_separate(self):
        base = np.zeros((10,14),np.uint32)
        base[1:9,1:9] = 8
        base[0,11] = 71
        base[0,12] = 72
        cuts = np.full((8,*base.shape),.01,np.float32)
        cuts[0,4,3:5] = .4
        cuts[1,3:5,4] = .4
        p = refine_regions(base, cuts)
        self.assertEqual(len(np.unique(p[1:9,1:9])),1)
        self.assertNotEqual(p[0,11],p[0,12])
        self.assertLessEqual(p.max(),p.size)
        single = (base>0).astype(np.uint32)
        single[4,4] = 2
        cuts = scores_from(single)
        q = refine_regions(base,cuts)
        self.assertNotEqual(q[4,4],q[4,5])
        np.testing.assert_array_equal(q>0,base>0)
        np.testing.assert_array_equal(refine_regions(base*0,cuts),base*0)

    def test_single_weak_link_does_not_erase_long_supported_border(self):
        base = np.ones((20,20), np.uint32)
        base[:,10:] = 3
        score = scores_from(base)
        score[0,5,9] = 0.
        labels = refine_regions(base, score)
        self.assertEqual(len(np.unique(labels)), 2)
        self.assertNotEqual(labels[5,9], labels[5,10])
        score[:] = 0.
        self.assertEqual(len(np.unique(refine_regions(base,score))),1)

    def test_invalid_score_and_inconclusive_small_field(self):
        base = np.arange(1,5,dtype=np.uint32).reshape(2,2)
        cuts=np.full((8,2,2),.4,np.float32)
        np.testing.assert_array_equal(refine_regions(base,cuts),base)
        for x in (cuts[0],cuts*np.nan,cuts*-1, cuts+1):
            with self.assertRaises(ValueError):
                refine_regions(base,x)


class MultiDistance(unittest.TestCase):
    def test_flip_alignment_in_all_directions_without_wrap(self):
        field = np.random.default_rng(7).integers(1, 5, size=(19, 33))
        for dy in (1, -1):
            for dx in (1, -1):
                raw = scores_from(field[::dy, ::dx])
                np.testing.assert_array_equal(_align_flips(raw, dy, dx), scores_from(field))

    def test_long_link_cannot_cross_unreviewed_interior(self):
        logits = torch.zeros(1, 8, 16, 17, requires_grad=True)
        valid = torch.ones(1, 1, 16, 17)
        valid[0, 0, 0, 2] = 0
        objective = link_loss(lambda img: logits, valid, valid, valid, valid)
        objective.backward()
        for channel in (2, 4, 6):
            self.assertEqual(logits.grad[0, channel, 0, 0], 0.)
            self.assertGreater(logits.grad[0, channel, 1, 0], 0.)
        self.assertEqual(logits.grad[0, 6, 0, -1], 0.)
        self.assertGreater(logits.grad[0, 6, 0, 3], 0.)

    def test_graph_ignores_span_over_roi_hole(self):
        base = np.array([[1, 2, 0, 2, 2, 2, 2, 2]], dtype=np.int32)
        u, v, evidence = _contacts(base, base, scores_from(base))
        np.testing.assert_array_equal(evidence[:4, 0], [1, 0, 0, 0])
        base[0, 2] = 2
        _, _, evidence = _contacts(base, base, scores_from(base))
        np.testing.assert_array_equal(evidence[:4, 0], [1, 1, 1, 0])

    def test_merge_ties_are_disjoint(self):
        u, v = _mutual_pairs(np.array([1,2,3,2]),np.array([2,3,4,4]),np.full(4,.25),5)
        self.assertEqual(len(u),1)
        self.assertFalse(set(u) & set(v))

    def test_ema_is_independent_and_updates_running_statistics(self):
        current = torch.nn.BatchNorm2d(2)
        avg = LinkAverage(current)
        with torch.no_grad():
            current.running_mean[:] = 2
        avg.add(current)
        with torch.no_grad():
            current.running_mean[:] = 8
        self.assertFalse(avg.model.training)
        self.assertEqual(avg.model.running_mean[0], 2)
        avg.add(current)
        self.assertEqual(avg.model.running_mean[0], 5)

    def test_public_patches_once_per_epoch_and_full_cycle(self):
        rng = np.random.default_rng(20261201)
        for count in (144, 681):
            order = np.empty(0, dtype=np.int64)
            seen = set()
            for i in range(5):
                picked, order = supplement_draws(order, 681, count, rng, True)
                self.assertEqual(len(set(picked)), count)
                seen.update(picked)
            self.assertEqual(seen, set(range(681)))
        with self.assertRaises(ValueError):
            supplement_draws(order, 681, 682, rng, True)
        samples, _ = supplement_draws(np.empty(0,dtype=int), 3, 6, rng, False)
        np.testing.assert_array_equal(np.bincount(samples), [2,2,2])


class DomainProtection(unittest.TestCase):
    def test_train_only_texture_profile_and_empty_interior(self):
        from grain_annotation import Reference, texture_level, texture_limits
        values = [4, None, 8, 10]
        profile = texture_limits(values)
        expected = np.percentile([4, 8, 10], [1, 99])
        self.assertEqual(profile["fields"], 3)
        self.assertEqual(profile["lower"], expected[0]*.75)
        self.assertEqual(profile["upper"], expected[1]/.75)
        self.assertTrue(Reference.accepts(SimpleNamespace(profile=profile), 6))
        self.assertFalse(Reference.accepts(SimpleNamespace(profile=profile), 1.))
        self.assertFalse(Reference.accepts(SimpleNamespace(profile=profile), None))
        gray = np.ones((16, 16), np.uint8)
        self.assertEqual(texture_level(gray, gray > 0), 0.)
        self.assertIsNone(texture_level(gray, gray == 0))
        self.assertFalse(Reference.accepts(SimpleNamespace(profile=texture_limits([None])), 0.))

    def test_fallback_calls_reference_on_identical_preprocessing(self):
        from grain_links import refine
        from unittest.mock import Mock, patch
        base = np.ones((18, 24), np.uint32)
        base[:, :3] = 0
        raw = (base*58).astype("u1")
        contrast = raw+10
        model = torch.nn.Conv2d(1, 1, 1)
        model.reference = Mock()
        model.reference.accepts.return_value = False
        scores = np.full(raw.shape, .35, np.float32)
        model.reference.probability.return_value = scores
        trace = {}
        with patch("r3_pair.segment",return_value=base) as segment:
            refine(model, base, raw, contrast=contrast, trace=trace)
        model.reference.probability.assert_called_once_with(contrast, torch.device("cpu"))
        self.assertEqual(trace["route"], "reference_texture")
        self.assertIs(segment.call_args.args[0],scores)
        self.assertIs(segment.call_args.args[1],raw)
        np.testing.assert_array_equal(segment.call_args.args[2], base>0)

    def test_guard_only_trips_on_large_unsupported_count_increase(self):
        from grain_links import unsupported_split
        original = np.ones((40, 40), np.uint32)
        original[:20] = 2
        few = np.broadcast_to(np.arange(1,41, dtype=np.uint32)//6+1, original.shape)
        self.assertFalse(unsupported_split(original, few))
        lines = np.broadcast_to(np.arange(1,41,dtype=np.uint32), original.shape)
        self.assertTrue(unsupported_split(original, lines))
        self.assertFalse(unsupported_split(lines, lines))

    def test_modified_bundled_supplement_is_rejected(self):
        with TemporaryDirectory() as root:
            damaged = Path(root)/"modified.zip"
            damaged.write_bytes(b"PK test corruption")
            with self.assertRaisesRegex(ValueError, "SHA-256"):
                nn.read_existing_patches(damaged,bundled=True)
