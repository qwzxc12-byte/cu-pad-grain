"""Offline smoke tests. No access to regression or held-out panels."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from predict import *
from audit_public_boundaries import score as legacy
from common import *
import unittest


class Tests(unittest.TestCase):
    def setUp(self):
        self.x=np.random.default_rng(4050).integers(0,256,(417,275),dtype="u1")
        self.identity=lambda m,t:t[:,None].astype('f')/255.
    def test_windows(self):
        for h,w in [(1,1),(11,46),(97,193),(192,192),(368,257),(417,275)]:
            x=self.x[:h,:w]
            y=tiled(None,x,op=self.identity)
            self.assertEqual(y.shape,(1,h,w))
            np.testing.assert_allclose(y[0],x/255.,atol=5.e-7)
    def test_views(self):
        x=self.x
        for i in range(8):np.testing.assert_array_equal(x,invert(transform(x,i),i))
        y,sd=views(None,x,8,op=self.identity)
        np.testing.assert_allclose(y[0],x/255.,atol=5.e-7)
        self.assertLess(sd.max(),.001)
    def test_oom(self):
        def limited(m,x):
            if len(x)>1:raise torch.cuda.OutOfMemoryError("synthetic batch size limit")
            return self.identity(m,x)
        log=[]
        z=tiled(None,self.x,events=log,op=limited)
        self.assertGreater(len(log),0)
        np.testing.assert_allclose(z[0],self.x/255.,atol=5e-7)
        def none(m,x):raise torch.cuda.OutOfMemoryError()
        with self.assertRaises(torch.cuda.OutOfMemoryError):adaptive(None,self.x[None],[],none)
    def test_frozen_rule(self):
        fields=dev_fields()
        labels=[]
        rows=[]
        for f in fields:
            with np.load(OLD/"tune/cu33"/(f["key"]+".npz")) as a:y=a["labels"]
            labels.append(y)
            rows.append(evaluate_map(f,label_boundaries(y),True))
        cur=aggregate(rows)["macro"]
        expected=get(OLD/"dev-check.json")["paper"]
        ref=legacy(rule,fields,labels)
        self.assertEqual(cur["unique"],ref["field_unique_f1"])
        for k,v in expected.items():
            self.assertAlmostEqual(cur[k],v,places=12)
            self.assertAlmostEqual(cur[k],ref["paper_macro"][k],places=12)
    def test_inputs(self):
        for x in (np.empty((0,3),"u1"),self.x[...,None],self.x.astype('f')):
            with self.assertRaises(ValueError):tiled(None,x,op=self.identity)
    def test_checkpoint(self):
        settings(SEEDS[0])
        m,c=load_model(OUT/"v34/plain-r0-s20261214")
        p=tiled(m,self.x[:192,:192],batch=2)[0]
        self.assertTrue(np.isfinite(p).all())
        self.assertTrue(np.all(grow(p,np.ones_like(p,bool),c)>0))
        self.assertFalse(grow(p,np.zeros_like(p,bool),c).any())


if __name__=="__main__":unittest.main(verbosity=2)
