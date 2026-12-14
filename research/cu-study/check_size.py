"""Independent numerical controls for ECD-stratified comparison."""
import sys
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parent))
from size_scores import *
import unittest
import math


def example(t,y,b=(2.,3.,5.,7.),sx=1,sy=1):
    v=np.ones(t.shape,bool)
    raw=((t*29)%255).astype("u1")
    field=dict(valid=v,truth=t,raw=raw,sx=sx,sy=sy)
    original=mt.instance_detail(t,y,v,raw,sx,sy,b)
    row=compute(field,y,b,original)
    return summarize([row]),original


def independent(x,y):
    x=x.ravel()
    y=y.ravel()
    a,b=np.triu_indices(len(x),1)
    xx=x[a]==x[b]; yy=y[a]==y[b]
    chance=np.mean(xx)*np.mean(yy)
    den=.5*(xx.mean()+yy.mean())-chance
    ari=float(((xx&yy).mean()-chance)/den) if den else 1.
    def entropy(*labels):
        q=np.unique(np.column_stack(labels),axis=0,return_counts=True)[1]/len(x)
        return -float(np.dot(q,np.log2(q)))
    h=entropy(x,y)
    return ari,h-entropy(y),h-entropy(x)


class Controls(unittest.TestCase):
    def test_perfect_and_empty_bins(self):
        t=np.repeat(np.arange(1,7,dtype=int).reshape(2,3),2,axis=1)
        a,old=example(t,t*314)
        self.assertEqual(a["band_change"],0.)
        for name,v in a["bins"].items():
            if name=="tiny":
                for key in ("ap","ari","exact_precision","exact_recall","exact_f1","exact_pq"):
                    self.assertEqual(v[key],1.)
                self.assertEqual(v["truth"],6)
            else:
                for key in ("ap","ari","exact_f1","exact_pq"):self.assertIsNone(v[key])

    def test_absent_and_merged(self):
        t=np.array([[1,1,1,2,2,2],[1,1,1,2,2,2]],int)
        r,_=example(t,np.zeros_like(t))
        b=r["bins"]["small"]
        self.assertEqual((b["ap"],b["exact_f1"],b["exact_pq"],b["missing_rate"]),(0.,0.,0.,1.))
        self.assertIsNone(b["exact_precision"])
        a,old=example(t,np.full_like(t,91))
        self.assertEqual(a["movement"][1][2],1)
        self.assertEqual(a["bins"]["small"]["merge_rate"],1)
        self.assertIsNone(a["bins"]["medium"]["ap"])
        self.assertEqual(a["bins"]["medium"]["exact_pq"],0.)
        self.assertEqual(a["band_change"],1.)
        self.assertEqual(a["bins"]["small"]["exact_f1"],0.)
        self.assertEqual(old["instance_recall"],.5)

    def test_half_strict_metric(self):
        t=np.array([[1,1,2,2]])
        a,_=example(t,np.ones_like(t),(3.,4.,6.,7.))
        r=a['bins']['tiny']
        self.assertEqual(r["exact_recall"],.5)
        self.assertEqual(r["exact_pq"],0.)
        self.assertAlmostEqual(r["ap50"],51/101)
        self.assertAlmostEqual(r["ap"],51/1010)

    def test_subset_partition(self):
        rng=np.random.default_rng(3520)
        for loop in range(40):
            t=rng.integers(1,10,(8,8))
            y=rng.integers(0,7,(8,8))
            bounds=(1.9,2.8,3.2,3.6)
            x,_=example(t,y,bounds)
            mt_ecd=2*np.sqrt(np.bincount(t.ravel())[t]/np.pi)
            g=mt.bands(mt_ecd,bounds)
            for n,k in enumerate(mt.BANDS):
                sub=(g==n)
                if sub.sum()<2:continue
                v=x['bins'][k]
                ref=independent(t[sub],y[sub])
                np.testing.assert_allclose([v[m]for m in ("ari","vi_merge","vi_split")],ref,atol=1e-12)

    def test_same_band_equals_all(self):
        for i in range(9):
            t=np.arange(30).reshape(5,6)//4+1
            y=np.roll(t,i,axis=1)
            a,r=example(t,y,(10.,20.,30.,40.),1.5,2.)
            b=a["bins"]["tiny"]
            for key in ALT:self.assertAlmostEqual(b[key],r[key])
            self.assertAlmostEqual(b["exact_pq"],r["pq"])
            self.assertAlmostEqual(b["exact_f1"],r["instance_f1"])


if __name__=="__main__":unittest.main(verbosity=2)
