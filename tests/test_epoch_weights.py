"""Check the independent weight-sensitivity report against small invented histories."""
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]/"tools"))
from audit_epoch_weights import components, sensitivity


def row(epoch, found, boundary, weak=.7):
    s={"reviewed":4,"merge_excess":1,"split_excess":0,
       "small":{"reviewed":2,"matched":found,"recall":found/2},
       "middle":{"reviewed":2,"matched":2,"recall":1.},
       "large":{"reviewed":0,"matched":0,"recall":None}}
    raw=(20*(1-boundary)+10*.25+12/4+15*(1-(found+1)/3)+10*.4+10*.1)
    score=raw/85 if weak is None else (raw+15*(1-weak))/100
    return dict(size_recall=s,epoch=epoch,pair_refinement="none",ecd_missing=0,
                final_f1=boundary,final_f1_1px=.75,final_weak_recall=weak,instance_f1_50=.6,
                count_error=.15,size_error=.05,mean_count_size_error=.1,selection_loss=score)


def training(*rows):
    return dict(best_epoch=2,pair_refinement="none",validation_history=list(rows),
                validation={"epoch_comparison":{"s5_best_epoch":1,"error_only_best_epoch":1}})


class Sensitivity(unittest.TestCase):
    def test_can_observe_effect_of_size_and_drop_empty_bands(self):
        data=training(row(1,0,.95),row(2,2,.86))
        r=sensitivity(data)
        self.assertEqual((r["equal"]["epoch"],r["selected"]["epoch"],r["no_size"]["epoch"]),(2,2,1))
        self.assertEqual(r["same_selection"],16)
        self.assertEqual(r["epoch_counts"],{"2":16})
        self.assertAlmostEqual(components(data["validation_history"][0])[5],2/3)

    def test_no_weak_labels_and_missing_ecd_and_canonical_route(self):
        a,b,c=row(1,0,.95,None),row(2,2,.90,None),row(3,2,1.,None)
        c.update(ecd_missing=1,size_error=None,selection_loss=None)
        b["with_refinement"]=row(2,0,.98,None)
        r=sensitivity(training(a,b,c))
        self.assertEqual(r["selected"]["epoch"],2)
        self.assertEqual(r["no_size"]["epoch"],2)
        self.assertNotEqual(r["no_size"]["route"],"none")
        self.assertIsNone(r["selected"]["weak"])
        b["selection_loss"]+=.001
        with self.assertRaisesRegex(ValueError,"score mismatch"):
            sensitivity(training(a,b,c))
