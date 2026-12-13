"""Small fabricated ledgers to test the independent benchmark audit without opening the study test split."""
import csv
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest
import zipfile
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parents[1]/"tools"))
import audit_grain_benchmark as audit
import grain_assessment as ga
from grain_nn import label_boundaries


class BenchmarkChecks(unittest.TestCase):
    def test_resampled_ratio_uses_the_group_support(self):
        n = 4
        table = {k:np.arange(n,dtype=float) for k in audit.AVERAGES}
        for num,den in audit.RATES.values():
            table[num] = np.array([1.,0.,0.,0.])
            table[den] = np.array([1.,9.,0.,0.])
        table["final_weak_recall"] = np.array([1.,0.,np.nan,np.nan])
        w = np.array([[1,1,0,0],[2,1,0,0],[0,0,1,1]],dtype=float)
        result = audit.aggregate(w,table)
        np.testing.assert_allclose(result["small_recall"], [.1,2/11,np.nan], equal_nan=True)
        np.testing.assert_allclose(result["final_weak_recall"], [.5,2/3,np.nan], equal_nan=True)

    def test_replay_anisotropy_partial_grain_and_tampered_ledger(self):
        with TemporaryDirectory() as temp:
            root=Path(temp)
            dataset=root/"example.zip"
            ref=np.ones((10,39),np.uint32)
            ref[:,1:3]=4
            ref[:,3:6]=9
            ref[:,6:]=15
            ref[:3,0]=22
            for j in range(8):
                ref[:,15+3*j:18+3*j]=30+j
            valid=ref>0
            valid[0,0]=False
            weak=label_boundaries(ref)
            entries=[]
            rows=[]
            batches={k:[] for k in ga.METHODS}
            coverage={k:[] for k in ga.METHODS}
            with zipfile.ZipFile(dataset,"x") as z, (root/"per-grain.csv").open("w",newline="",encoding="utf-8-sig") as out:
                writer=csv.writer(out)
                writer.writerow(ga.GRAIN_FIELDS)
                for i in range(108):
                    key=f"dummy-{i}"
                    entries.append(dict(dir=key,id=key,die=key,group=("A" if i%2 else "B"),split="test"))
                    meta={"px_w_nm":7,"px_h_nm":9,"look":"dummy","layout":"plain"}
                    z.writestr(key+"/sample.json",json.dumps(meta))
                    for side in ga.METHODS:
                        pred=ref.copy()
                        if side=="before" and i%2:
                            pred[pred==22]=1
                        values,_,batch=ga.field_details(pred,ref,valid,63,weak=weak if i%3 else None,
                                          grain_writer=writer,identity=(side,key,key),coverage=coverage[side])
                        rows.append(dict(method=side,sample=key,die=key,index=i+1,**values))
                        batches[side].append(batch)
                z.writestr("manifest.json",json.dumps(dict(source="synthetic",samples=entries)))
            base=dict(mode="pair",source="synthetic",test_sha256="1"*64,
                      checkpoints={k:dict(sha256=k,checkpoint_development_ids_checked=True) for k in ga.METHODS})
            report=ga.finalize(base,rows,batches,coverage)
            (root/"comparison.json").write_text(json.dumps(report),encoding="utf8")
            ga.write_csv(root/"per-sample.csv",rows)
            result=audit.analysis(root,dataset,200)
            self.assertEqual(result["groups"]["all"]["after"]["small_partial_recall"],1.)
            self.assertEqual(result["changes"]["small_recall"]["before"],.5)
            self.assertAlmostEqual(result["changes"]["small_recall"]["delta"],.5)
            self.assertEqual(result["groups"]["A"]["n"],54)
            self.assertGreater(result["changes"]["small_recall"]["paired_95"][0],.3)
            self.assertTrue(result["boundary_goal"]["passed"])
            json.dumps(result,allow_nan=False)
            path=root/"per-grain.csv"
            ledger=list(audit.rows(path))
            ledger[0]["area_px"]="12345"
            ga.write_csv(path,ledger)
            with self.assertRaisesRegex(ValueError, "Mismatch"):
                audit.analysis(root,dataset,200)
