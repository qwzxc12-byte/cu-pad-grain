"""Opt-in end-to-end check using the packaged executable, temporary synthetic fields and CUDA."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest
from types import SimpleNamespace
import zipfile

import numpy as np

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
from grain_dataset_zip import bundle
import grain_nn as nn


def fixture(root, *, extra_test_dies=(), weak_preview=False):
    y, x = np.indices((128, 128))
    roles = ("train", "tune", "tune", "test") + ("test",) * len(extra_test_dies)
    for i, split in enumerate(roles):
        rng = np.random.default_rng(429+i)
        centers = rng.integers(5, 124, (16, 2))
        labels = 1 + np.argmin([(y-cy)**2 + (x-cx)**2 for cy, cx in centers], axis=0)
        roi = (y > 3) & (x < 124)
        gray = rng.integers(55, 220, 17)[labels] + rng.normal(0, 3, x.shape)
        gray[nn.label_boundaries(labels)] = 18
        raw = gray.astype(np.uint8).tobytes()
        sid = f"field-{i}"
        original = hashlib.sha256(raw).hexdigest()
        meta = dict(file_name=sid+".png", crop_xywh=[0, 0, 128, 128], reviewed=True,
                    original_sha256=original, source="synthetic", label_origin="synthetic_truth",
                    px_w_nm=7, px_h_nm=9)
        row = dict(id=sid, dir=sid, original=original, split=split, die=f"synthetic-{i}" if i<4 else extra_test_dies[i-4], group="lab")
        pgm = b"P5\n128 128\n255\n"
        with zipfile.ZipFile(root/f"input-{i}.zip", "x") as z:
            z.writestr(sid+"/manifest-entry.json", json.dumps(row))
            z.writestr(sid+"/sample.json", json.dumps(meta))
            z.writestr(sid+"/image.pgm", pgm + raw)
            z.writestr(sid+"/roi.pgm", pgm + (roi * 255).astype(np.uint8).tobytes())
            z.writestr(sid+"/labels.u32", (labels * roi).astype("<u4").tobytes())
            if weak_preview and i in (3, 5):
                # Deterministic display exercise, not a measured contrast label.
                subset = nn.label_boundaries(labels * roi) & (x < 65)
                z.writestr(sid+"/weak.pgm", pgm + np.uint8(subset * 255).tobytes())
    bundle(root)


@unittest.skipUnless(os.environ.get("CU_TEST_EPOCHS") == "1", "requires local Windows release and CUDA")
class PackagedEpochs(unittest.TestCase):
    def invoke(self, root, *args):
        app = ROOT/"dist/cu-pad-grain-0.4.32.exe"
        p = subprocess.run([app, "train", *args], env=dict(os.environ, LOCALAPPDATA=str(root)),
                           capture_output=True, encoding="utf8", errors="replace", timeout=300)
        self.assertEqual(p.returncode, 0, p.stdout[-1600:] + p.stderr[-1800:])

    def test_r3_epoch_replay_and_held_out_compare(self):
        import torch
        from grain_annotation import boundary_scores, trained_model
        from r3_pair import segment
        with TemporaryDirectory() as temp:
            root = Path(temp)
            fixture(root)
            start = ROOT/"dist/cu-ds-model/checkpoints/r3-ds384.pt"
            self.invoke(root, "run", root/"dataset.zip", "--epochs", "2", "--batch", "1", "--checkpoint", start)
            run, = (root/"CuPadGrain/training-runs").iterdir()
            result = nn.json_read(run/"training-result.json")
            val, history = result["validation"], result["validation_history"]
            self.assertEqual((val["count"], val["dies"], len(history)), (2, 2, 2))
            self.assertEqual(val["postprocessing"], "r3_ds_pair")
            self.assertFalse((run/"sample-0-3/image.pgm").exists())
            self.assertFalse((run/"sample-0-3/labels.u32").exists())
            self.assertEqual(result["best_epoch"], max(history, key=nn.selection_rank)["epoch"])
            for item in history:
                self.assertEqual(item["size_recall"]["reviewed"],32)
                self.assertEqual(item["s5"]["size_recall"]["reviewed"],32)
                self.assertEqual(item["size_recall"]["d10_nm"], item["s5"]["size_recall"]["d10_nm"])
                self.assertTrue(np.isfinite(item["selection_loss"]))
                self.assertTrue("with_refinement" in item or "without_refinement" in item)
            self.assertEqual(len(result["link_loss"]),2)
            self.assertEqual(val["epoch_comparison"]["s5_best_epoch"],
                             max(history, key=lambda r: nn.selection_rank(r["s5"]))["epoch"])
            saved = run/"unet.pt"
            ckpt = torch.load(saved, weights_only=True, map_location="cpu")
            self.assertEqual(ckpt["pair_threshold"], 0.4)
            self.assertEqual(ckpt["threshold"], ckpt["starting_threshold"])
            self.assertEqual(ckpt["validation_history"], history)
            self.assertEqual(ckpt["validation"]["epoch_comparison"], val["epoch_comparison"])
            model, cutoff = trained_model(saved, "cuda", fingerprint=True)
            self.assertTrue(model.pair_compatible)
            replay = []
            for i in (1, 2):
                row = dict(id=str(i), die=str(i), path=run/f"sample-0-{i}")
                roi, valid, truth = nn.labeled_region(row)
                contrast = nn.read_gray(run/f"validation-{i-1}/contrast.pgm")
                pred = segment(boundary_scores(model, contrast), nn.read_gray(row["path"]/"image.pgm"), roi,
                               links=getattr(model, "grain_links", None), contrast=contrast)
                replay.append(dict(die=row["die"], metrics=nn.region_metrics(pred, truth, valid, 63)))
            del model
            for key, value in nn.summarize(replay).items():
                self.assertEqual(val["methods"]["trained"][key], value, key)
            self.invoke(root, "compare", "--mode", "pair", "--dataset", root/"dataset.zip",
                        "--before", start, "--after", saved, "--output", root/"comparison")
            report = nn.json_read(root/"comparison/comparison.json")
            self.assertEqual(report["pair_threshold"], val["pair_threshold"])
            self.assertEqual(report["paired_ecd"]["images"], 1)
            self.assertTrue(report["checkpoints"]["after"]["checkpoint_development_ids_checked"])
            print(val["epoch_comparison"], "S5 cutoff", cutoff, "held-out ECD", report["paired_ecd"])

    def test_other_s5_models_restore_size_winner(self):
        import torch
        for kind in ("convnext", "local"):
            with self.subTest(kind=kind), TemporaryDirectory() as temp:
                root = Path(temp)
                fixture(root)
                if kind == "convnext":
                    start = ROOT/"dist/cu-ds-model/checkpoints/r3-convnext384.pt"
                    self.invoke(root, "run", root/"dataset.zip", "--epochs", "2", "--batch", "1", "--checkpoint", start)
                    run, = (root/"CuPadGrain/training-runs").iterdir()
                else:
                    run = root/"scratch-model"
                    run.mkdir()
                    args = SimpleNamespace(dataset=run/"inputs.json", run=run, epochs=2, batch=1,
                                           ds_checkpoint=None, ds_base=None, ds_head=None, existing_dataset=None,
                                           seed=20261201, runner=ROOT/"dist/cu-grain-preprocess-0.4.32.exe")
                    nn.json_write(args.dataset, dict(archive=str(root/"dataset.zip")))
                    nn.train_from_window(args)
                result = nn.json_read(run/"training-result.json")
                best = max(result["validation_history"], key=nn.selection_rank)
                self.assertEqual(best["epoch"], result["best_epoch"])
                self.assertTrue(np.isfinite(best["selection_loss"]))
                self.assertEqual(best["size_recall"], result["validation"]["methods"]["trained"]["size_recall"])
                self.assertEqual(best["postprocessing"], "runner-default-S5")
                self.assertEqual(result["validation"]["threshold"], best["threshold"])
                self.assertFalse((run/"sample-0-3/labels.u32").exists())
                checkpoint = torch.load(run/"unet.pt", weights_only=True, map_location="cpu")
                self.assertEqual(checkpoint["validation_history"], result["validation_history"])
                self.assertEqual(checkpoint["best_epoch"], result["best_epoch"])
                del checkpoint

    @unittest.skipUnless(os.environ.get("CU_TEST_ADD900") == "1", "requires the original local add900 archive")
    def test_link_head_can_train_with_partial_centerline_patches(self):
        with TemporaryDirectory() as temp:
            root=Path(temp)
            fixture(root)
            self.invoke(root, "run",root/"dataset.zip","--batch","1","--epochs","1",
                        "--checkpoint","r3-ds384.pt","--existing-dataset",ROOT/"dist/Cu-grain-training-dataset-add900.zip")
            run, = (root/"CuPadGrain/training-runs").iterdir()
            result = nn.json_read(run/"training-result.json")
            self.assertEqual(result["existing_dataset"]["train_count"],4800)
            self.assertEqual(result["validation_count"],2)
            self.assertEqual(len(result["link_loss"]),1)
            self.assertEqual(result["validation"]["methods"]["trained"]["size_recall"]["reviewed"],32)
