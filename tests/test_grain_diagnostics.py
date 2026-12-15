"""Offline checks for the lightweight diagnostic and its Windows cleanup."""
import hashlib
import os
from pathlib import Path
import sys
import tempfile
import unittest
from types import SimpleNamespace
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

    def test_missing_gpu_stops_before_opening_a_worker(self):
        torch = SimpleNamespace(cuda=SimpleNamespace(is_available=lambda: False))
        with patch.dict(sys.modules, {"torch": torch}), patch("runpy.run_path") as run:
            for name in ("r3_pair/detect.py", "grain_annotation.py"):
                with self.assertRaisesRegex(RuntimeError, "CUDA"):
                    diag.run_inference(ROOT / "tools" / name, [])
            with self.assertRaisesRegex(ValueError, "내장"):
                diag.run_inference(ROOT / "other.py", [])
            run.assert_not_called()

    def test_full_diagnostics_does_not_substitute_cpu(self):
        torch = SimpleNamespace(cuda=SimpleNamespace(is_available=lambda: False), __version__="test")
        modules = dict.fromkeys(diag.PACKAGES, torch)
        pair = SimpleNamespace(default_model=lambda: {
            "cnn": {"phase6_checkpoint_sha256": "test"}, "pair_threshold": 0.4
        })
        fake = {"grain_annotation": SimpleNamespace(R3_DS_SHA256="test"), "r3_pair": pair}
        with patch.dict(sys.modules, fake), patch.object(diag, "inspect_packages", return_value=modules), \
                patch.object(diag, "check_weights"), patch.object(diag, "smoke_test") as predict:
            report = diag.diagnose(Path(__file__), ROOT, full=True, final_sha256="test")
        self.assertEqual(report["state"], "error")
        self.assertEqual([c["name"] for c in report["checks"] if not c["ok"]], ["GPU 연산"])
        predict.assert_not_called()

    def test_r3_only_is_explicit_and_partial_installation_is_an_error(self):
        torch = SimpleNamespace(__version__="test")
        modules = dict.fromkeys(diag.PACKAGES, torch)
        pair = SimpleNamespace(default_model=lambda: {
            "cnn": {"phase6_checkpoint_sha256": "test"}, "pair_threshold": 0.4
        })
        fake = {"grain_annotation": SimpleNamespace(R3_DS_SHA256="test"), "r3_pair": pair}

        def verify(path, expected):
            if not path.is_file() or path.read_bytes() != b"valid":
                raise RuntimeError("파일 확인 실패")

        with tempfile.TemporaryDirectory() as tmp, patch.dict(sys.modules, fake), \
                patch.object(diag, "inspect_packages", return_value=modules), \
                patch.object(diag, "check_cuda", return_value="test GPU"), \
                patch.object(diag, "check_weights", side_effect=verify), \
                patch.object(diag, "smoke_test", return_value="ok") as predict:
            models = Path(tmp) / "cu-ds-model"
            r3 = models / "checkpoints" / "r3-ds384.pt"
            r3.parent.mkdir(parents=True)
            r3.write_bytes(b"valid")
            runner = Path(__file__)
            result = diag.diagnose(runner, models, full=True, final_sha256="test")
            self.assertEqual(result["state"], "ready", result)
            self.assertEqual(result["optional_missing"], ["0.4.33 최종 학습 모델", "기본 DS"])
            predict.assert_called_once_with(runner, r3)
            alt = models.parent / "cu-0.4.33" / "cu-grain-0.4.33-final.pt"
            alt.parent.mkdir()
            for data in (None, b"wrong"):
                if data:
                    alt.write_bytes(data)
                result = diag.diagnose(runner, models, final_sha256="test")
                self.assertEqual(result["state"], "error")
                self.assertEqual([c["name"] for c in result["checks"] if not c["ok"]], ["0.4.33 최종 학습 모델"])
            alt.write_bytes(b"valid")
            r3.unlink()
            result = diag.diagnose(runner, models, final_sha256="test")
            self.assertEqual(result["state"], "error")
            self.assertEqual([c["name"] for c in result["checks"] if not c["ok"]], ["R3 가중치"])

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
