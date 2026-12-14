"""Known geometries, independent pair counting and historical formula equivalence checks."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parent))
from metrology import *
from itertools import combinations
import unittest
from math import pi,log2,sqrt

class Measure(unittest.TestCase):
    lim=[3.,6.,10.,16.]
    def setUp(self):
        self.truth=np.zeros((8,16),"u4")
        self.truth[:,:8]=4000000001
        self.truth[:,8:]=7
        self.gray=(self.truth==7).astype("u1")*180
        self.v=self.truth>0
    def detail(self,p):
        return instance_detail(self.truth,p,self.v,self.gray,2.,3.,self.lim)
    def test_perfect(self):
        p=np.where(self.truth==7,1234,999991).astype("u4")
        r=self.detail(p)
        for name in ["instance_f1","ap","pq","ari","best_iou","matched_iou","ap50","ap75"]:
            self.assertAlmostEqual(r[name],1.)
        self.assertEqual(r["vi"],0)
        self.assertEqual(r["wasserstein_nm"],0.)
        self.assertAlmostEqual(r["truth"]["boundary_nm"],24.)
        self.assertAlmostEqual(r["truth"]["area_nm2"],384.)
        self.assertAlmostEqual(r["truth"]["mean_nm"],2*sqrt(384/pi))
        self.assertAlmostEqual(r["truth"]["aspect"],1.5)
        self.assertAlmostEqual(r["truth"]["circularity"],4*pi*384/(80**2))
        self.assertIsNone(r["errors"]["whole_d50_nm"])
        self.assertEqual(r["truth"]["cut_count"],2)
        self.assertEqual(r["errors"]["count"],0.)
        json.dumps(summary([r]),allow_nan=False)
    def test_exactly_half(self):
        p=np.ones_like(self.truth)
        r=self.detail(p)
        self.assertAlmostEqual(r["instance_precision"],1.)
        self.assertAlmostEqual(r["instance_recall"],.5)
        self.assertAlmostEqual(r["matched_iou"],.5)
        self.assertAlmostEqual(r["instance_f1"],2/3)
        self.assertAlmostEqual(r["ap50"],51/101)
        self.assertAlmostEqual(r["ap"],51/1010)
        self.assertEqual(r["pq"],0.)
        self.assertEqual(r["merged"],1)
        self.assertEqual(r["merge_excess"],1)
        self.assertAlmostEqual(r["vi_merge"],1.)
        self.assertAlmostEqual(r["vi_split"],0.)
        self.assertAlmostEqual(r["ari"],0.)
        self.assertAlmostEqual(r["errors"]["count"],.5)
    def test_split(self):
        p=self.truth.copy()
        p[4:,:8]=10
        r=self.detail(p)
        self.assertEqual(r["split_excess"],1)
        self.assertEqual(r["over_split"],1)
        self.assertEqual(r["merged"],0)
        self.assertAlmostEqual(r["vi_split"],.5)
        self.assertAlmostEqual(r["vi_merge"],0.)
        self.assertAlmostEqual(r["pred"]["boundary_nm"],40.)
    def test_empty(self):
        p=np.zeros_like(self.truth)
        r=self.detail(p)
        self.assertIsNone(r["instance_precision"])
        self.assertIsNone(r["matched_iou"])
        self.assertIsNone(r["errors"]["d50_nm"])
        self.assertIsNone(r["wasserstein_nm"])
        self.assertEqual(r["missing_px"],128)
        self.assertEqual(r["ap"],0.)
        self.assertEqual(r["pq"],0.)
        self.assertEqual(r["instance_f1"],0.)
        self.assertEqual(summary([r])["errors"]["d50_nm"]["missing"],1)
    def test_cut(self):
        p=np.ones_like(self.truth)
        self.truth[2:6,6:10]=3
        self.v[2,2]=False
        r=self.detail(p)
        self.assertEqual(r["truth"]["whole_count"],1)
        self.assertAlmostEqual(r["truth"]["whole_d50_nm"],2*sqrt(96/pi))
    def test_limits(self):
        self.assertEqual(bands(np.arange(2,18,dtype=float),self.lim).tolist(),[0,1,1,1,2,2,2,2,2,3,3,3,3,3,3,4])
        with self.assertRaises(ValueError):scales({"px_w_nm":0,"px_h_nm":10})
        with self.assertRaises(KeyError):scales({"px_h_nm":10})
        with self.assertRaises(ValueError):
            instance_detail(self.truth,self.truth,self.v,self.gray,-1.,2.,self.lim)
    def test_ari_and_vi(self):
        rng=np.random.default_rng(301)
        for _ in range(5):
            p=rng.integers(0,5,self.truth.shape,dtype="u4")
            r=self.detail(p)
            a,b=self.truth.ravel(),p.ravel()
            pairs=list(combinations(range(len(a)),2))
            X=np.array([a[i]==a[j] for i,j in pairs])
            Y=np.array([b[i]==b[j] for i,j in pairs])
            chance=X.mean()*Y.mean()
            independent=((X&Y).mean()-chance)/(.5*(X.mean()+Y.mean())-chance)
            self.assertAlmostEqual(independent,r["ari"],places=11)
            def entropy(x):
                _,n=np.unique(x,return_counts=True)
                return -sum(c/len(a)*log2(c/len(a)) for c in n)
            joint=entropy(a.astype("u8")*10+b)
            self.assertAlmostEqual(r["vi"],2*joint-entropy(a)-entropy(b))
    def test_tune_and_legacy(self):
        q=get(OUT/"size-limits.json")
        self.assertEqual(q,thresholds())
        lim=q["limits_nm"]
        roles=[]
        rows=[]
        for i in range(740000,740018):
            name=f"synthetic-{i}"
            path=TUNE/name
            roles.append(dict(id=name,path=path,split="tune"))
            sx,sy=scales(get(path/"sample.json"))
            with np.load(DATA/"sim-tune"/(name+".npz"),allow_pickle=False) as z:
                t,v,g=z["labels"],z["valid"],z["gray"]
            pred=t.copy()
            pred[(pred%3)==0]=4
            pred[:5]=0
            o=nn.grain_overlap(pred,t,v)
            ref=nn.size_counts(o,sx*sy,(lim[0],lim[-1]))
            data=nn.instance_metrics(pred,t,v,overlap=o)
            my=instance_detail(t,pred,v,g,sx,sy,lim,o)
            rows.append(my)
            for old,modern in [("small","tiny"),("large","huge")]:
                self.assertEqual(ref[old]["matched"],my["bins"][modern]["tp"])
                self.assertEqual(ref[old]["reviewed"],my["bins"][modern]["n"])
            for k in ("merge_excess","split_excess","merged","over_split"):self.assertEqual(ref[k],my[k])
            self.assertAlmostEqual(data["instance_f1_50"],my["instance_f1"])
            self.assertAlmostEqual(data["size_error"],my["errors"]["d50_nm"])
            self.assertAlmostEqual(data["count_error"],my["errors"]["count"])
            self.assertEqual(sum(b["n"] for b in my["bins"].values()),my["n"])
        json.dumps(summary(rows),allow_nan=False)
        self.assertEqual(nn.tune_size_limits(roles),(lim[0],lim[-1]))
        self.assertEqual(sum(r["n"] for r in rows),q["n"])


if __name__=="__main__":unittest.main(verbosity=2)
