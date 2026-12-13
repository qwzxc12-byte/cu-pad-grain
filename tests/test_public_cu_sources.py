"""Audit the shipped supplement through the same ZIP reader the desktop application uses."""
from collections import Counter
import io
import json
import os
from pathlib import Path
import sys
import unittest
import zipfile

import numpy as np

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT/"tools"))
import grain_nn as nn
from grain_splits import add900_rows, lineage, merge, INDEX


@unittest.skipUnless(os.environ.get("CU_TEST_ADD900") == "1", "requires the local public training ZIP")
class PublicCuData(unittest.TestCase):
    def test_public_sources_masks_and_fit(self):
        file = ROOT/"dist"/"Cu-grain-public-boundaries-0.4.32.zip"
        (context, target), details = nn.read_existing_patches(file, bundled=True)
        self.assertEqual(details["sha256"], nn.PUBLIC_CU_SHA256)
        self.assertEqual(context.shape, (681, 96, 96))
        self.assertEqual(target.shape, (681, 3, 32, 32))
        with zipfile.ZipFile(file) as z:
            self.assertEqual(z.namelist().count("dataset/manifest.json"),1)
            manifest = json.loads(z.read("dataset/manifest.json"))
            qa = json.loads(z.read("quality.json"))
            credits = z.read("CREDITS.md").decode()
            with np.load(io.BytesIO(z.read("dataset/public.npz")),allow_pickle=False) as raw:
                np.testing.assert_array_equal(raw["contrast"], context)
                np.testing.assert_array_equal(np.stack([raw[k] for k in ("boundary","valid","weak")],axis=1),target)
        self.assertIn("creativecommons.org/licenses/by/4.0",credits)
        for parent in manifest["parents"]:
            self.assertIn(parent["doi"],credits)
            self.assertEqual(parent["license"],"CC BY 4.0")
        rows = list(add900_rows(manifest))
        self.assertEqual(len(set(r["pixel_sha256"] for r in rows)),681)
        self.assertEqual(len(set(r["field"] for r in rows)),5)
        self.assertEqual(Counter(r["doi"] for r in rows),
                         {"10.3390/coatings15080969":342, "10.5281/zenodo.16902083":339})
        self.assertEqual(set(s["split"] for s in rows), {"train"})
        self.assertEqual(details["split_lineage"],lineage(rows))
        for previous in json.loads(INDEX.read_text("utf8")).values():
            merge(previous,lineage(rows))
        edge, valid, weak = target.transpose(1,0,2,3)
        self.assertTrue(np.all((edge <= valid) & (weak <= edge)))
        self.assertTrue(np.all(valid.sum(axis=(1,2)) >= 384))
        self.assertEqual(int((edge.sum(axis=(1,2))==0).sum()),44)
        for k, plane, total in (("boundary_px",edge,23597),("valid_px",valid,509934),("weak_px",weak,6875)):
            self.assertEqual(qa["totals"][k],total)
            self.assertEqual(int(plane.sum()),total)
            np.testing.assert_array_equal(plane.sum(axis=(1,2)),[s[k] for s in rows])
        check = qa["ebsd"]["registration"][-1]
        self.assertEqual(check["check_n"],32)
        self.assertGreaterEqual(check["check_confident"],16)
        self.assertLessEqual(check["median_px"],1)
        self.assertLessEqual(check["p90_px"],2)
        for i in range(1,5):
            self.assertLessEqual(max(map(abs,qa[f"bse-{i}"]["best_shift"])),1)


class CopperOrientation(unittest.TestCase):
    def test_cubic_symmetry_and_twin(self):
        from cu_register import misorientation
        from scipy.spatial.transform import Rotation
        angles = np.zeros((2, 4, 3))
        angles[0, :, 0] = np.deg2rad([0., 90., 95., 115.])
        around_111 = Rotation.from_rotvec(np.ones(3)*np.pi/(3*np.sqrt(3)))
        angles[1, 1] = around_111.as_euler("ZXZ")
        # 90° about a crystal axis is equivalent. 60° around [111] is a distinct twin orientation.
        expected = [[0., 5., 20.], [60., 60., 0.]]
        np.testing.assert_allclose(misorientation(angles, 0, check=True), expected, atol=2.e-6)
        np.testing.assert_allclose(misorientation(angles.transpose(1,0,2), 1, check=True),
                                   np.array(expected).T, atol=2.e-6)

    def test_boundary_threshold_and_uncertainty(self):
        from cu_register import ebsd_labels
        angles = np.zeros((12, 24, 3))
        angles[:, 8:16, 0] = np.deg2rad(15)
        angles[:, 16:, 0] = np.deg2rad(26)
        mask = np.ones(angles.shape[:2], np.uint8)
        mad = np.zeros_like(mask,dtype=float)
        mad[2, 2] = np.deg2rad(2)
        phase = mask.copy()
        phase[3, 3] = 0
        error = mask.copy()
        error[4, 4] = 2
        labels, valid, target = ebsd_labels({"Euler":angles, "Error":error, "Phase":phase,
                                           "Mean Angular Deviation":mad})
        self.assertFalse(valid[2,2] or valid[3,3] or valid[4,4])
        self.assertTrue(target[:,7].all() and target[:,15].all())
        self.assertTrue(valid[:,7:9].all())
        self.assertFalse(valid[:,14:17].any())
        self.assertNotEqual(labels[7,0],labels[7,10])
        labels, _, _ = ebsd_labels({"Euler":angles, "Error":error, "Phase":phase,
                                    "Mean Angular Deviation":mad},angle=13)
        self.assertEqual(labels[7,10],labels[7,20])
