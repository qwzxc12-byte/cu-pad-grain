"""Offline checks for the lightweight diagnostic and its Windows cleanup."""
import hashlib
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
import grain_diagnostics as diag


class Diagnostics(unittest.TestCase):
    def test_package_failure_names_distribution(self):
        def fake_import(name):
            if name == "skimage":
                raise ModuleNotFoundError("skimage")
            return object()

        with patch.object(diag.importlib, "import_module", fake_import):
            with self.assertRaisesRegex(RuntimeError, "scikit-image"):
                diag.inspect_packages()

    def test_missing_environment_is_not_ready(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            with patch.object(diag, "inspect_packages", side_effect=RuntimeError("missing")):
                result = diag.diagnose(root / "missing.exe", root)
            self.assertEqual(result["state"], "error")
            self.assertEqual([c["name"] for c in result["checks"] if not c["ok"]], ["전처리", "필수 패키지"])

    def test_wrong_or_missing_checkpoint(self):
        with tempfile.TemporaryDirectory() as folder:
            model = Path(folder) / "example.pt"
            digest = hashlib.sha256(b"example").hexdigest()
            with self.assertRaises(FileNotFoundError):
                diag.check_weights(model, digest)
            model.write_bytes(b"example")
            diag.check_weights(model, digest)
            model.write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "SHA-256"):
                diag.check_weights(model, digest)

    def test_cuda_unavailable(self):
        class FakeTorch:
            class cuda:
                @staticmethod
                def is_available():
                    return False

        with self.assertRaisesRegex(RuntimeError, "CUDA"):
            diag.check_cuda(FakeTorch)

    @unittest.skipUnless(os.environ.get("CU_TEST_R3") == "1", "requires the local 0.4.32 release and GPU")
    def test_packaged_r3(self):
        # Running twice also catches leaked PGM handles during temporary directory cleanup.
        runner = ROOT / "dist" / "cu-grain-preprocess-0.4.32.exe"
        models = ROOT / "dist" / "cu-ds-model"
        for _ in range(2):
            result = diag.diagnose(runner, models, full=True)
            self.assertEqual(result["state"], "ready", result)
            self.assertIn("R3 추론과 병합", [c["name"] for c in result["checks"]])


if __name__ == "__main__":
    unittest.main()
