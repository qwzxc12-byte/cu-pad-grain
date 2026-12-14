"""Exercise the field adapter on small development examples and check paired arithmetic."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parent))
from fieldwork import *
from bench import paired,sim_set,compare_sim
from metrology import thresholds
from v35.analysis import pass_labels
from tempfile import TemporaryDirectory
import unittest


class Tests(unittest.TestCase):
    def test_weights(self):
        x=np.array([1.,0.,1.,0.])
        n=np.array([1.,9.,1.,0.])
        r=paired(x,x,n,n)
        self.assertEqual(r["diff_ci"],[0.,0.])
        self.assertAlmostEqual(r["value"],2/11)
        y=paired([1.,.6,np.nan],[.7,.5,.4])
        self.assertEqual(y["missing"],1)
        self.assertEqual(y["n"],2)
        self.assertAlmostEqual(y["diff"],.2)
        self.assertAlmostEqual(y["diff_ci"][0],.1)
        self.assertAlmostEqual(y["diff_ci"][1],.3)
        self.assertEqual(paired([0],[0],[0],[0])["value"],None)
    def test_gates(self):
        v=dict(f1=.84,precision=.87,unique=.82,weak_recall=.61)
        self.assertTrue(pass_labels(v,v))
        self.assertFalse(pass_labels(dict(v,f1=.88,precision=.845),v))
        self.assertFalse(pass_labels(dict(v,weak_recall=.57),v))
        self.assertFalse(pass_labels(dict(v,unique=.789),v))
    def test_fields(self):
        settings(SEEDS[0])
        f=dev_fields()[0]
        x,y,w,h=f["tiles"][0]["xywh"]
        tiny={k:(q[y:y+h,x:x+w].copy() if isinstance(q,np.ndarray) else q) for k,q in f.items()}
        tiny["tiles"]=[f["tiles"][0]]
        sims=list(sim_set("tune"))[:3]
        self.assertEqual(len(sims),3)
        folder=OUT/"v34/plain-r0-s20261214"
        with TemporaryDirectory(dir=OUT) as path:
            d=Path(path)
            a=run_one(folder,d,[tiny],"control",eight=True,simulation=sims,sim_full=True,device="cpu")
            b=run_one(folder,d,[tiny],"control",eight=True,simulation=sims,sim_full=True,device="cpu")
            self.assertEqual(a["results"],b["results"])
            with self.assertRaises(ValueError):run_one(folder,d,[tiny],"other",device="cpu")
            c=compare_sim(a["sim"]["rows"],b["sim"]["rows"])
            for k,v in c.items():
                if v["diff"] is not None:self.assertEqual(v["diff_ci"],[0.,0.])
            cached=np.load(d/(tiny["key"]+".npz"))
            p=cached["prob"].copy()
            self.assertTrue((cached["sd"]>=0).all())
            cached.close()
            self.assertTrue(np.allclose(composite(p,1-p,.5),.5))
            with self.assertRaises(ValueError):composite(None,p,.5)
            m=source33("cpu")
            self.assertFalse(route33(m,f)[0])
            pc=prob33(m,tiny)
            self.assertTrue(np.isfinite(pc).all())
            write_npz(d/"base"/(tiny["key"]+".npz"),p=pc,seconds=1.)
            vals=pair_variants([tiny],d,d/"base",d/"post","test")
            self.assertEqual(len(vals["rows"]),4)
            self.assertEqual(vals["rows"],pair_variants([tiny],d,d/"base",d/"post","test")["rows"])
    def test_history(self):
        rows=[get(OUT/f"history/synthetic/original/{n}.json")["rows"] for n in ("cu33","cu32")]
        ref=get(OLD/"summary.json")["original"]["measures"]
        for k,v in compare_sim(*rows,metrics=["final_f1","merge_excess","split_excess","count_error","size_error","tiny"]).items():
            key="small" if k=="tiny" else k
            self.assertAlmostEqual(v["diff"],ref[key]["cu33"]["differences"]["cu32"]["delta"])


if __name__=="__main__":unittest.main(verbosity=2)
