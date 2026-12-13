"""Local-only transfer smoke test. The v33 file and user's library stay unchanged."""
import hashlib
import json
import os
import subprocess
from tempfile import TemporaryDirectory
from pathlib import Path
import unittest

from test_r3_epoch_cuda import ROOT, fixture

FILE = "cu-grain-0.4.33-final.pt"
MODEL = ROOT/"dist/cu-0.4.33"/FILE
APP = ROOT/"dist/cu-pad-grain-0.4.33.exe"


@unittest.skipUnless(os.environ.get("CU_TEST_V33")=="1", "requires local v33 executable")
class Transfer(unittest.TestCase):
    def invoke(self, folder, checkpoint):
        return subprocess.run(
            [APP,"train","run",folder/"dataset.zip","--epochs","1","--batch","1",
             "--checkpoint",checkpoint,"--existing-dataset",ROOT/"dist/Cu-grain-real-boundaries-0.4.33.zip"],
            env=dict(os.environ,LOCALAPPDATA=str(folder)),capture_output=True,
            encoding="utf8",errors="replace",timeout=300,creationflags=subprocess.CREATE_NO_WINDOW)

    def test_corrupt_rejected_before_training(self):
        with TemporaryDirectory() as location:
            folder=Path(location)
            fixture(folder)
            wrong=folder/FILE
            wrong.write_bytes(b"invalid-checkpoint")
            proc=self.invoke(folder,wrong)
            self.assertNotEqual(proc.returncode,0)
            self.assertIn("SHA-256",proc.stdout+proc.stderr)
            self.assertFalse((folder/"CuPadGrain/training-runs").exists())

    def test_continue_and_reopen(self):
        from grain_annotation import trained_model
        from grain_cu import is_cu
        expected = (ROOT/"models/cu-0.4.33/final.sha256").read_text().strip()
        with TemporaryDirectory() as location:
            folder=Path(location)
            fixture(folder)
            proc=self.invoke(folder,MODEL)
            self.assertEqual(proc.returncode,0,(proc.stdout+proc.stderr)[-1800:])
            run, = (folder/"CuPadGrain/training-runs").iterdir()
            result=json.loads((run/"training-result.json").read_text("utf8"))
            self.assertEqual(result["validation"]["postprocessing"],"r3_ds_pair")
            self.assertEqual(result["existing_dataset"]["version"],"public-cu-0.4.33")
            self.assertEqual(result["best_epoch"],1)
            self.assertFalse((run/"sample-0-3/image.pgm").exists())
            model,_=trained_model(run/"unet.pt","cpu",fingerprint=True)
            self.assertTrue(model.pair_compatible)
            # Validation can discard the affinity head when the DS-only score wins.
            from grain_links import POLICY
            links = getattr(model, "grain_links", None)
            self.assertEqual(result["pair_refinement"], POLICY if links is not None else "none")
            self.assertFalse(is_cu(links))
            self.assertNotEqual(model.starting_checkpoint_sha256,expected)
            with MODEL.open("rb") as stream:
                self.assertEqual(hashlib.file_digest(stream,"sha256").hexdigest(),expected)
