"""Test scenario metadata using the balanced design only, without generating an evaluation field."""
from collections import Counter
import sys
from pathlib import Path
import unittest

sys.path.insert(0,str(Path(__file__).resolve().parents[1]/"tools"))
from benchmark_small_grains import scenario


class Conditions(unittest.TestCase):
    def test_36_combinations_are_balanced(self):
        plan=Counter()
        for i in range(108):
            # Hand-written first cycle in the original generator's order.
            group=("clean","degraded","normal")[i%3]
            arrangement="011100"
            meta={"px_w_nm":16,"px_h_nm":16}
            if arrangement[i%6]=="1":
                meta["bond"]={"slope":0.,"y0":125.}
            row=scenario(i,{"group":group},meta)
            self.assertEqual(row["px_w_nm"],16)
            self.assertEqual(row["layout"]=="bonded","bond" in meta)
            plan[row["preset"],row["look"],row["layout"],row["case"]]+=1
        self.assertEqual((len(plan),set(plan.values())),(36,{3}))

    def test_rejects_disagreement(self):
        for override in ({"look":"columnar"},{"case":"c2"},{"width":120},{"bond":{"y0":129.}}):
            with self.assertRaises(ValueError):
                scenario(0,{"group":"clean"},override)
        with self.assertRaises(ValueError):
            scenario(0,{"group":"normal"},{})
