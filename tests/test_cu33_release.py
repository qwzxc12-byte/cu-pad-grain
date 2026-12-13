"""Temporary, offline end-to-end evaluation using the real v33 release binary."""
import hashlib
import io
import json
import os
from pathlib import Path
import unittest
import zipfile
import test_evaluation_release as base


@unittest.skipUnless(os.environ.get("CU_TEST_EVALUATION") == "1", "requires local Windows release")
class FinalRelease(base.EvaluationRelease):
    release = "0.4.33"

    def test_catalog_and_report(self):
        final = "cu-grain-0.4.33-final.pt"
        files = self.api("/api/learning/checkpoints")["files"]
        self.assertEqual(files.count(final),1)
        self.assertIn("r3-ds384.pt",files)
        expected = (base.ROOT/"models/cu-0.4.33/final.sha256").read_text().strip()
        checkpoint = base.ROOT/"dist/cu-0.4.33"/final
        with checkpoint.open("rb") as f:
            self.assertEqual(hashlib.file_digest(f,"sha256").hexdigest(),expected)
        request = dict(self.header,after=dict(kind="catalog",key=final))
        job = self.api("/api/evaluation/start",base.frame(request,self.data))
        completed = self.wait(job)
        self.assertEqual(completed["state"],"done",completed.get("log","")[-900:])
        report = completed["result"]
        entry = report["checkpoints"]["after"]
        self.assertEqual(entry["sha256"],expected)
        self.assertEqual(entry["pair_refinement"],"cu-microscopy-2026/v1")
        data = self.api("/api/evaluation/report?id="+job["id"],raw=True)
        with zipfile.ZipFile(io.BytesIO(data)) as z:
            self.assertIsNone(z.testzip())
            self.assertEqual(json.loads(z.read("comparison.json")),report)
            self.assertIn("0.4.33",z.read("report.html").decode("utf8"))
        self.assertTrue(Path(completed["dir"],"report.html").is_file())
        self.assertEqual(self.api("/api/learning/status")["state"],"idle")
