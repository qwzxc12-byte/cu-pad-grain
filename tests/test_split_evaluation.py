"""Synthetic regression tests. No training or model downloads."""
import json
import zipfile
import hashlib
from types import SimpleNamespace
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import grain_nn as nn
import company_compare as compare
import grain_splits as splits
from grain_dataset_zip import bundle
from audit_grain_splits import conflicts


def make_sample(path, sid, role, die, source_id, **overrides):
    original = hashlib.sha256(source_id.encode()).hexdigest()
    row = dict(id=sid, dir=sid, group="A", die=die, original=original, split=role)
    meta = dict(source="real", reviewed=True, label_origin="human_manual", original_sha256=original,
                crop_xywh=[0, 0, 8, 8], image_size=[16, 16], px_w_nm=1, px_h_nm=1)
    meta.update(overrides)
    with zipfile.ZipFile(path, "x") as z:
        z.writestr(sid+"/sample.json", json.dumps(meta))
        z.writestr(sid+"/manifest-entry.json", json.dumps(row))
        for name in ("image", "roi"):
            z.writestr(sid+"/"+name+".pgm", b"P5\n8 8\n255\n" + bytes([255])*64)
        z.writestr(sid+"/labels.u32", b"\x01\0\0\0"*64)


class Splits(unittest.TestCase):
    def test_release_lineage_is_bound_to_digest(self):
        catalog = json.loads(splits.INDEX.read_text("utf8"))
        self.assertEqual([c["overlap"]["field"] for c in conflicts(catalog)], [4, 6])
        for digest, key in splits.PUBLIC.items():
            self.assertEqual(splits.history(digest), catalog[key])
            self.assertEqual(splits.history("renamed", parent=digest), catalog[key])
        with self.assertRaisesRegex(ValueError, "누수"):
            splits.merge(catalog["label192"], catalog["add900"])
        self.assertEqual(splits.merge(catalog["add900"], catalog["paper"]), catalog["add900"])

    def test_pairs_and_normalization(self):
        for a, b in (("train", "tune"), ("train", "test"), ("tune", "test")):
            for key, first, second in [("die", " D1", "d1"), ("original", "abc","ABC"),
                                       ("doi", "https://doi.org/10.1/X", "10.1/x"),
                                       ("image_pixels_sha256", "abc", "abc"), ("field", "f", "f")]:
                with self.subTest(a=a,b=b,key=key), self.assertRaises(ValueError):
                    splits.lineage([{"split":a,key:first},{"split":b,key:second}])

    def test_bundle_rejects_test_die_and_zoomed_copy(self):
        for other_die, other_source, opts in [("a", "new", {}), ("C", "orig", {"crop_xywh":[1,1,8,8]}),
                    ("C", "new", {"cnn_preview_seen":True}), ("C", "new", {"agent_assisted":True}),
                    ("C", "new", {"label_origin":"human_reviewed_s5"}), ("C", "new", {"source":"synthetic"})]:
            with TemporaryDirectory() as folder:
                root = Path(folder)
                make_sample(root/"input-1.zip", "one", "train", "A", "orig")
                make_sample(root/"input-2.zip", "two", "test", other_die, other_source, **opts)
                with self.assertRaises(ValueError):
                    bundle(root)

    def test_duplicate_crop_and_same_pixels(self):
        for role, die, src in [("train", "A", "a"), ("test", "B", "b")]:
            with TemporaryDirectory() as folder:
                root = Path(folder)
                make_sample(root/"input-1.zip", "one", "train", "A", "a", image_pixels_sha256="same")
                make_sample(root/"input-2.zip", "two", role, die, src, image_pixels_sha256="same")
                with self.assertRaises(ValueError):
                    bundle(root)

    def test_training_never_extracts_test_pixels_and_validates_split(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            for i, role in enumerate(splits.ROLES):
                make_sample(root/f"input-{i}.zip", role, role, role, role)
            bundle(root)
            items = nn.unpack_reviewed_zip(root/"dataset.zip", root/"read", include_test=False)
            _, rows = nn.validate_manifest(root/"index.json", dict(source="real",samples=[r for _, r in items]))
            self.assertEqual({p.name for p in rows[-1]["path"].iterdir()}, {"sample.json"})
            self.assertTrue((rows[0]["path"]/"labels.u32").exists())
            rows[-1]["die"] = rows[0]["die"]
            with self.assertRaisesRegex(ValueError, "die"):
                nn.validate_manifest(root/"index.json", dict(source="real",samples=rows))

    def test_model_keeps_held_out_samples_separate(self):
        model = SimpleNamespace(split_lineage=splits.lineage([dict(split="train",die="d1",original="f")]))
        with self.assertRaises(ValueError):
            compare.check_held_out(model, [dict(split="test",die="D1",original="q")])
        self.assertTrue(compare.check_held_out(model, [dict(split="test",die="D2",original="q")]))
        self.assertFalse(compare.check_held_out(SimpleNamespace(), []))

    def test_reassigned_release_and_test_as_training_are_blocked(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            p = root/"tiles"/"a"
            (p/"review").mkdir(parents=True)
            (p/"review"/"boundary.png").touch()
            (p/"review"/"review.json").write_text('{"verdict":"accept"}')
            (p/"meta.json").write_text('{"field":"A","source_sha256":"S","doi":"synthetic"}')
            (root/"splits.json").write_text('{"test":["a"]}')
            with self.assertRaises(ValueError):
                splits.check_label_splits(root, [("train","test")])
            prior = splits.check_label_splits(root,[("test","test")])
            (root/"splits.json").write_text('{"train":["a"]}')
            with self.assertRaises(ValueError):
                splits.check_label_splits(root, [("train","train")], prior)


class Measurements(unittest.TestCase):
    def setUp(self):
        self.labels = np.ones((12, 12), np.uint32)
        self.labels[:, 6:] = 2
        self.valid = np.ones_like(self.labels, bool)

    def metric(self, pred):
        return compare.metrics(pred, self.labels, self.valid, 6.)

    def test_missing_within_one_die_cannot_improve_size(self):
        same = self.metric(self.labels)
        merge = self.metric(np.ones_like(self.labels))
        missing = self.metric(np.zeros_like(self.labels))
        rows = lambda m: [dict(id="a", die="D1", metrics=same), dict(id="b", die="D1", metrics=m)]
        after = nn.summarize(rows(missing))
        self.assertIsNone(after["size_error"])
        self.assertEqual(after["ecd_measured"], 1)
        self.assertEqual(after["ecd_missing"], 1)
        self.assertEqual(after["no_detection"], 1)
        self.assertEqual(after["count_error"], .5)
        self.assertEqual(after["ecd_coverage"], .5)
        paired = nn.paired_ecd(rows(merge), list(reversed(rows(missing))))
        self.assertFalse(paired["complete"])
        self.assertEqual(paired["common_images"], 1)
        self.assertEqual(paired["before"], paired["after"])
        self.assertAlmostEqual(nn.summarize(rows(merge))["size_error"], (2**.5-1)/2)

    def test_all_missing_and_die_weights(self):
        rows = [dict(id=str(i), die=d, metrics=dict(size_error=v)) for i, (d,v) in
                enumerate([("A", 0.), ("A", 0.), ("B", 1.)])]
        self.assertEqual(nn.summarize(rows)["size_error"], .5)
        none = [dict(r, metrics=dict(size_error=None)) for r in rows]
        self.assertIsNone(nn.paired_ecd(rows, none)["before"])
        with self.assertRaises(ValueError):
            nn.paired_ecd(rows, none[:-1])
        with self.assertRaises(ValueError):
            nn.summarize([dict(die="A",metrics=dict(size_error=float("nan")))])

    def test_scales_empty_or_wrong_geometry(self):
        for area in (0., -2., float("nan"), float("inf")):
            with self.assertRaises(ValueError):
                compare.metrics(self.labels, self.labels, self.valid, area)
        with self.assertRaises(ValueError):
            self.metric(self.labels[:-1])
        with self.assertRaises(ValueError):
            compare.metrics(self.labels, self.labels, ~self.valid, 6.)
        same = self.metric(self.labels)
        self.assertAlmostEqual(same["predicted_median_ecd_nm"], 2*np.sqrt(72*6/np.pi))
        self.assertEqual(same["instance_f1_50"], 1.)


if __name__ == "__main__":
    unittest.main()
