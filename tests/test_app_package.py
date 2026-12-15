"""실제 가중치 없이 공개판의 파일 범위와 덮어쓰기 방지를 확인한다."""
import contextlib
import hashlib
import io
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import package_app as app


class AppPackage(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        root = Path(folder.name)
        self.dist = root / "dist"
        self.output = root / "output"
        self.version = app.VERSION
        v = self.version
        script = f"cu-pad-grain-{v}.exe"
        self.common = {script, f"cu-grain-preprocess-{v}.exe", f"Cu-grain-training-{v}.cmd",
                       "tools/setup_cu_python.ps1", "tools/requirements-cu128.txt", "사용안내.md"}
        for name in self.common | {app.R3, "private.pt", "input.tif", "data/sample.json"}:
            file = (root / f"docs/{v}-Windows.md" if name == "사용안내.md" else
                    (root if name.startswith("tools/") else self.dist) / name)
            file.parent.mkdir(exist_ok=True, parents=True)
            file.write_bytes(script.encode("ascii") if name.endswith(".cmd") else b"synthetic")
        replace = patch.multiple(app, ROOT=root, DIST=self.dist, R3_SHA=hashlib.sha256(b"synthetic").hexdigest())
        replace.start()
        self.addCleanup(replace.stop)

    def test_only_approved_files_and_no_replacement(self):
        with contextlib.redirect_stdout(io.StringIO()):
            app.package(self.output)
        primary = self.output / f"Cu-grain-{self.version}-windows-x64.zip"
        update = self.output / f"Cu-grain-{self.version}-update-windows-x64.zip"
        for file, expected in [(primary, self.common | {app.R3}), (update, self.common)]:
            with zipfile.ZipFile(file) as archive:
                self.assertEqual(set(archive.namelist()), expected | {"SHA256SUMS.txt"})
                lines = archive.read("SHA256SUMS.txt").decode("utf-8").splitlines()
                self.assertEqual(len(lines), len(expected))
                for line in lines:
                    checksum, name = line.split("  ")
                    self.assertEqual(hashlib.sha256(archive.read(name)).hexdigest(), checksum)
        primary.write_bytes(b"keep")
        with self.assertRaises(FileExistsError):
            app.package(self.output)
        self.assertEqual(primary.read_bytes(), b"keep")

    def test_wrong_default_weight_is_rejected_before_archiving(self):
        (self.dist / app.R3).write_bytes(b"different")
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            app.package(self.output)
        self.assertEqual(list(self.output.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
