"""Only local synthetic fixtures made from the development generator. Never opens a company image."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from local.workflow import *
from local.records import gray,within
import shutil
import tempfile
import unittest
from hashlib import sha256

BASE=Path("target/verification-0.4.32/expanded").resolve()


def maskfile(dest,a):
    h,w=a.shape
    dest.write_bytes(f"P5\n{w} {h}\n255\n".encode("ascii")+(a.astype('u1')*255).tobytes())


def fixture(root):
    # Training data only. The trial roles are local to this compatibility smoke test.
    source=get(BASE/"manifest.json")
    items=[]
    for i,r in enumerate(source["samples"][:6]):
        assert r["split"]=="train"
        path=BASE/r["dir"]
        d=root/r["dir"]
        d.mkdir()
        meta=get(path/"sample.json")
        for k in ("image.pgm","roi.pgm"):shutil.copyfile(path/k,d/k)
        if i==1:
            meta.update(label_origin="unlabeled",reviewed=False)
        elif i==2:
            meta["partial"]=True
            x=gray(d/"roi.pgm")
            t=np.fromfile(path/"labels.u32",dtype="<u4").reshape(x.shape)
            v=(x!=0)&(np.arange(x.shape[1])<x.shape[1]//2)
            maskfile(d/"valid.pgm",v)
            maskfile(d/"boundary.pgm",edges(t))
            maskfile(d/"weak.pgm",edges(t)&v)
        else:
            shutil.copyfile(path/"labels.u32",d/"labels.u32")
        put(d/"sample.json",meta)
        items.append(dict(r,split="train" if i<3 else "tune" if i<5 else "test",lot=f"trial-group-{i}"))
    manifest=root/"manifest.json"
    put(manifest,dict(samples=items,source="synthetic"))
    return manifest


class Offline(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory(prefix="check-",dir=OUT/"local-qa")
        self.root=Path(self.tmp.name).resolve()
        self.f=fixture(self.root)
    def tearDown(self):self.tmp.cleanup()
    def command(self,c,*args):
        return parser().parse_args([c,str(self.f),*map(str,args)])
    def test_structure(self):
        records,index=inspect(self.f)
        self.assertEqual(len(records),6)
        a=local_audit(self.f)
        self.assertEqual(sum(1 for s in a["samples"] if s["supervised"]),5)
        y,u,n=batches(records)
        self.assertTrue(len(y)>0 and len(u)>0 and len(u)==len(n))
        self.assertTrue((y[:,3]<=y[:,1]).all() and (y[:,1]<=y[:,2]).all())
        self.assertTrue(set(i["id"] for i in n)<={r["id"] for r in records[:3]})
        partial=sample(records[2])
        self.assertFalse(partial["valid"][:,192:].any())
        self.assertTrue(partial["valid"][:,:192].any())
        self.assertFalse(partial["truth"][:,192:].any())
        self.assertIsNone(partial["instance"])
        self.assertFalse(sample(records[0])["wanted"].any())
        self.assertFalse(partial["wanted"][:,:192].any())
        self.assertTrue(partial["wanted"][:,192:].any())
    def test_split(self):
        a=get(self.f)
        rows=a["samples"]
        old=rows[4]["lot"]
        rows[4]["lot"]=rows[1]["lot"]
        put(self.f,a)
        with self.assertRaisesRegex(ValueError,"Lot"):inspect(self.f)
        rows[4]["lot"]=old
        rows[1]["split"]="tune"
        put(self.f,a)
        with self.assertRaisesRegex(ValueError,"훈련 전용"):inspect(self.f)
        rows[1]["split"]="train"
        put(self.f,a)
        src=self.root/rows[1]["dir"]/"image.pgm"
        dst=self.root/rows[4]["dir"]/"image.pgm"
        shutil.copyfile(src,dst)
        with self.assertRaises(ValueError):inspect(self.f)
    def test_recognize_scaled_panels(self):
        from local.records import geometry_flags
        z=get(self.f)["samples"]
        src=gray(self.root/z[0]["dir"]/"image.pgm")
        dst=self.root/z[3]["dir"]/"image.pgm"
        y=np.full_like(src,127)
        g=cv2.resize(np.fliplr(src),None,fx=.82,fy=.82,interpolation=cv2.INTER_AREA)
        y[:g.shape[0],:g.shape[1]]=g
        dst.write_bytes(f"P5\n{y.shape[1]} {y.shape[0]}\n255\n".encode("ascii")+y.tobytes())
        status=geometry_flags(self.f)
        self.assertTrue(any(p["left"]==z[0]["id"] and p["right"]==z[3]["id"] for p in status["review"]))
    def test_provenance(self):
        z=get(self.f)["samples"]
        p=self.root/z[0]["dir"]/"sample.json"
        m=get(p)
        m.update(label_origin="pseudo",reviewed=True)
        put(p,m)
        with self.assertRaises(ValueError):inspect(self.f)
        self.assertRaises(ValueError,within,self.root,"../escape")
        self.assertRaises(ValueError,local,r"\\example.invalid\course")
        self.assertRaises(RuntimeError,network_barrier,"socket.connect",())
        self.assertRaises(RuntimeError,network_barrier,"socket.getaddrinfo",())
    def test_reject_unreviewed_test(self):
        z=get(self.f)["samples"][-1]
        p=self.root/z["dir"]/"sample.json"
        m=get(p)
        m.update(agent_assisted=True)
        put(p,m)
        with self.assertRaises(ValueError):inspect(self.f)
    def test_recovery_and_workflow(self):
        def run_args(out,mode,n,extra=()):
            return self.command("train","--mode",mode,"--arch","plain","--epochs",n,
                               "--batch",2,"--out",self.root/out,*extra)
        ma=run_args("ma","mask",1)
        self.assertEqual(train(ma)["labeled"],0)
        extra=["--initial",self.root/"ma"]
        ss=run_args("ss","teacher",2,extra)
        self.assertEqual(train(ss,interrupt_after=1)["paused"],1)
        ss.resume=True
        train(ss)
        train(run_args("straight","teacher",2,extra))
        m1=reload(self.root/"ss/model.pt")["model"]
        m2=reload(self.root/"straight/model.pt")["model"]
        for k,v in m1.items():torch.testing.assert_close(v,m2[k],rtol=1.e-6,atol=1.e-6)
        with self.assertRaises(ValueError):train(ss)
        earlier=sha(self.root/"ss/model.pt")
        train(run_args("updated","supervised",1,["--initial",self.root/"ss"]))
        self.assertEqual(earlier,sha(self.root/"ss/model.pt"))
        def command(mode,file,*extra):
            return self.command(mode,"--model",self.root/"updated","--out",self.root/file,*extra)
        score_or_queue(command("rank","review.json"))
        accepted=get(self.root/"review.json")["items"]
        self.assertTrue(accepted and all(x["status"]=="review_requested" for x in accepted))
        self.assertTrue(all(x["id"] in ["synthetic-640001","synthetic-640002"] for x in accepted))
        score_or_queue(command("evaluate","dev.json"))
        self.assertEqual(len(get(self.root/"dev.json")["dies"]),2)
        with self.assertRaisesRegex(ValueError,"고정"):
            score_or_queue(command("evaluate","final.json","--split","test"))
        score_or_queue(command("lock","lock.json"))
        score_or_queue(command("evaluate","final.json","--split","test","--lock",self.root/"lock.json"))
        self.assertEqual(len(get(self.root/"final.json")["dies"]),1)
        self.assertIsNotNone(get(self.root/"final.json")["per_field"][0]["size"]["count_error"])
        with self.assertRaises(FileExistsError):score_or_queue(command("lock","lock.json"))
        with (self.root/"updated/model.pt").open("ab") as f:f.write(b"fixture-only")
        with self.assertRaisesRegex(ValueError,"불일치"):verify_source(self.root/"updated")


if __name__=="__main__":
    sys.addaudithook(network_barrier)
    (OUT/"local-qa").mkdir(exist_ok=True)
    unittest.main(verbosity=2)
