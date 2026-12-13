"""Opt-in, loopback-only regression of the packaged final evaluation. No training is needed."""
import hashlib
import http.client
import io
import json
import os
from pathlib import Path
import re
import subprocess
from tempfile import TemporaryDirectory
import time
import unittest
import zipfile

from test_r3_epoch_cuda import fixture, ROOT


def frame(header, *sections):
    meta = json.dumps(header, ensure_ascii=False).encode("utf8")
    return len(meta).to_bytes(4,"little")+meta+b"".join(sections)


@unittest.skipUnless(os.environ.get("CU_TEST_EVALUATION") == "1", "requires local Windows release")
class EvaluationRelease(unittest.TestCase):
    release = "0.4.32"
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        fixture(self.root, extra_test_dies=("synthetic-3", "다른-Die"))
        self.data = (self.root/"dataset.zip").read_bytes()
        self.header = dict(source="dataset", mode="pair", sizes=[len(self.data)],
                           before=dict(kind="catalog", key="r3-ds384.pt"),
                           after=dict(kind="catalog", key="r3-ds384.pt"))
        app = ROOT/f"dist/cu-pad-grain-{self.release}.exe"
        self.server = subprocess.Popen(
            [app, "--training", "--no-browser", "--port", "0", "--threads", "2"],
            env=dict(os.environ,LOCALAPPDATA=str(self.root)),
            stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            creationflags=subprocess.CREATE_NO_WINDOW)
        self.addCleanup(self.close)
        url = self.server.stdout.readline().decode().strip()
        match = re.fullmatch(r"http://127\.0\.0\.1:(\d+)/training.html",url)
        self.assertIsNotNone(match)
        self.port = int(match[1])
        self.headers = {}
        html = self.api("/training.html",raw=True)
        token = re.search(rb'name="session-token" content="([^"]+)"',html)[1].decode()
        self.headers = {"X-Session-Token":token, "Origin":f"http://127.0.0.1:{self.port}"}

    def api(self, path, body=None, *, code=200, raw=False):
        conn = http.client.HTTPConnection("127.0.0.1", self.port,timeout=90)
        try:
            conn.request("GET" if body is None else "POST", path, body=body,
                         headers={**self.headers, "Content-Type":"application/octet-stream"})
            response = conn.getresponse()
            data = response.read()
            self.assertEqual(response.status, code, data[:220])
            return data if raw else json.loads(data)
        finally:
            conn.close()

    def close(self):
        try:
            self.api("/api/close",b"{}", raw=True)
            self.server.wait(timeout=10)
        finally:
            if self.server.poll() is None:
                self.server.terminate()
                self.server.wait(timeout=10)
            self.server.stdout.close()

    def wait(self, job):
        start = time.monotonic()
        while time.monotonic()-start < 160:
            status = self.api("/api/evaluation/status")
            self.assertEqual(status["id"],job["id"])
            if status["state"]!="running":
                return status
            time.sleep(.3)
        self.fail("평가 시간 초과")

    def test_isolation_download_reuse_and_recovery(self):
        active = self.api("/api/evaluation/status")
        self.assertEqual(active["state"],"idle")
        self.api("/api/evaluation/start",frame(self.header,self.data[:-1]),code=400)
        self.api("/api/evaluation/start",frame(dict(self.header,after=dict(kind="training",id="stale")),self.data),code=409)
        request = frame(self.header,self.data)
        first = self.api("/api/evaluation/start",request)
        self.api("/api/evaluation/start",request,code=409)
        # Use an empty, invalid sample as a guard against unintended training on regression.
        self.api("/api/learning/start",frame(dict(epochs=1,source="zip",model="local-unet",sizes=[4]),
                                            b"PK\x03\x04"),code=409)
        status = self.wait(first)
        self.assertEqual(status["state"], "done", status.get("log","")[-600:])
        r = status["result"]
        self.assertEqual(r["totals"]["before"],r["totals"]["after"])
        self.assertEqual(r["die_macro"]["before"]["dies"],2)
        self.assertFalse(r["previous_test_overlap"])
        self.assertIn("same_identity",r["decision"]["reasons"])
        self.assertEqual(r["decision"]["status"],"hold")
        self.assertEqual(r["paired_ecd"]["common_images"],3)
        self.assertEqual(self.api("/api/learning/status")["state"],"idle")
        rid = first["id"]
        self.api("/api/evaluation/report?id=stale",code=409)
        self.api(f"/api/evaluation/preview?id={rid}&view=errors&index=0",code=400)
        self.api(f"/api/evaluation/model?id={rid}&side=other",code=400)
        report = self.api(f"/api/evaluation/report?id={rid}", raw=True)
        with zipfile.ZipFile(io.BytesIO(report)) as z:
            self.assertIsNone(z.testzip())
            members = set(z.namelist())
            self.assertEqual(len(members), 7+2*3)
            self.assertTrue({"report.html","comparison.json","per-grain.csv","ecd-bands.csv"} <= members)
            self.assertFalse(any(n.endswith((".pt",".py",".pgm",".u32")) for n in members))
            self.assertNotIn("test-keys.json",members)
            self.assertEqual(json.loads(z.read("comparison.json")),r)
            for view,folder in (("contours","overlays"),("errors","errors")):
                image = self.api(f"/api/evaluation/preview?id={rid}&view={view}&index=2",raw=True)
                self.assertEqual(image,z.read(folder+"/field-0002.png"))
        sha = hashlib.sha256(self.api(f"/api/evaluation/model?id={rid}&side=before",raw=True)).hexdigest()
        self.assertEqual(sha,r["checkpoints"]["before"]["sha256"])
        self.assertEqual(sha,r["checkpoints"]["after"]["sha256"])

        # A failed run cannot serve a stale comparison or publish a partial report.
        incompatible = dict(self.header, after=dict(kind="catalog",key="r3-convnext384.pt"))
        failed = self.wait(self.api("/api/evaluation/start",frame(incompatible,self.data)))
        self.assertEqual(failed["state"], "failed")
        self.assertIn("후보 모델",failed["log"])
        self.assertNotIn("result",failed)
        self.api(f"/api/evaluation/report?id={rid}",code=409)
        self.assertTrue(Path(status["dir"],"report.html").is_file())

        # Reopen the same fields as separate archives, keeping one model on the local catalog.
        sections = [p.read_bytes() for p in sorted(self.root.glob("input-*.zip"))]
        file = ROOT/"dist/cu-ds-model/checkpoints/r3-convnext384.pt"
        header = dict(self.header,mode="s5",source="samples",sizes=list(map(len,sections)),
                      after=dict(kind="file",name="후보.pt",size=file.stat().st_size))
        new = self.wait(self.api("/api/evaluation/start",frame(header,*sections,file.read_bytes())))
        self.assertEqual(new["state"],"done",new.get("log","")[-600:])
        self.assertEqual(new["result"]["mode"],"s5")
        self.assertEqual(new["result"]["test_sha256"],r["test_sha256"])
        self.assertIsNone(new["result"]["pair_threshold"])
        self.assertIn("reused",new["result"]["decision"]["reasons"])
        with file.open("rb") as model:
            self.assertEqual(hashlib.file_digest(model,"sha256").hexdigest(),
                             new["result"]["checkpoints"]["after"]["sha256"])


if __name__ == "__main__":
    unittest.main()
