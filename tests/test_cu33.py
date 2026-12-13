"""Small fabricated images for the 0.4.33 inference contract."""
from pathlib import Path
import sys
import unittest
from unittest.mock import patch
from types import SimpleNamespace

import numpy as np
import torch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]/"tools"))
from cu_affinity import load_cost, complete, group_regions
from grain_contours import CuContours, contours
from grain_cu import validate_profile, spatial_profile, detail_supported
from grain_links import _contacts
from r3_pair import segment


def profile(intercept):
    return validate_profile(dict(mean=[0.]*39,scale=[100.]*39,weights=[0.]*39,
                                 intercept=intercept, cutoff=.9,max_norm=12.5))


def cost():
    return dict(center=[0.]*33,scale=[1.]*33,layers=[
        [np.zeros((b,a)).tolist(),np.zeros(b).tolist()] for a,b in ((33,32),(32,16),(16,1))])


class Cu33(unittest.TestCase):
    def test_gate_and_unknown(self):
        raw=np.arange(48*48,dtype=np.uint8).reshape(48,48)
        roi=np.ones_like(raw,bool)
        x=spatial_profile(raw,roi)
        self.assertEqual(x.shape,(39,))
        self.assertTrue(detail_supported(profile(6.),x)[0])
        self.assertFalse(detail_supported(profile(-6.),x)[0])
        self.assertIsNone(spatial_profile(np.full_like(raw,97),roi))
        self.assertIsNone(spatial_profile(raw[:8],roi[:8]))
        self.assertFalse(detail_supported(profile(6.),None)[0])
        with self.assertRaises(ValueError):
            validate_profile(dict(profile(1.),weights=[float("nan")]*39))

    def test_malformed_contact_weights(self):
        self.assertEqual(len(load_cost(cost())[2]),3)
        for bad in [None,dict(cost(),scale=[0.]*33),dict(cost(),center=[1.]*34),
                    dict(cost(),layers=[]),dict(cost(),center=[np.inf]*33)]:
            with self.assertRaises(ValueError):
                load_cost(bad)

    def test_no_silent_fallback(self):
        raw=np.arange(40*48,dtype=np.uint8).reshape(40,48)
        roi=np.ones_like(raw,bool)
        roi[:3]=False
        roi[:,24]=False
        p=np.zeros_like(raw,dtype=np.float32)
        links=SimpleNamespace(cu_profile=profile(6.),cu_cost=load_cost(cost()),cu_contour=None)
        with patch("grain_links.link_scores",return_value=np.zeros((8,*raw.shape),np.float32)):
            trace={}
            labels=segment(p,raw,roi,links=links,trace=trace)
            self.assertEqual(trace["route"],"cu_affinities")
            self.assertTrue(np.array_equal(labels>0,roi))
            self.assertNotEqual(labels[20,8],labels[20,32])
        links.cu_profile=profile(-6.)
        with patch("grain_contours.contours",side_effect=ValueError("corrupt")):
            with self.assertRaisesRegex(ValueError,"corrupt"):
                segment(p,raw,roi,links=links,trace=trace)
        self.assertEqual(trace["route"],"cu_microscope")

    def test_contact_and_missing_island(self):
        ids=np.array([[1,1,2,2,0,0],[1,1,2,2,0,0]],dtype=np.int32)
        roi=ids>0
        roi[0,-1]=True
        tables=_contacts(ids,roi,np.zeros((8,*ids.shape),np.float32))
        got=complete(group_regions(ids,tables,load_cost(cost()),prior=.5),roi)
        self.assertEqual(got[0,0],got[0,2])
        self.assertNotEqual(got[0,0],got[0,-1])
        self.assertEqual(got[0,-2],0)
        self.assertTrue(np.array_equal(got>0,roi))

    def test_contour_nonsquare(self):
        torch.set_num_threads(1)
        m=CuContours()
        raw=np.full((19,31),76,dtype=np.uint8)
        result=contours(m,raw)
        self.assertEqual(result.shape,raw.shape)
        self.assertTrue(np.all((result>=0) & (result<=1)))
        with self.assertRaises(ValueError):
            contours(m,raw.astype(float))


if __name__=="__main__":
    unittest.main()
