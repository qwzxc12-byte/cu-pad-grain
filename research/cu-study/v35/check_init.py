"""Test the fresh-start and existing-plan branches without initializing a device or launching training."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from common import *
os.environ["CUDA_VISIBLE_DEVICES"]=""
from v35.controls import ensure_design,D
from tempfile import TemporaryDirectory
from unittest.mock import patch


def test():
    def unavailable():raise RuntimeError("should not create with pre-existing design")
    actual=get(D/"design.json")
    active=sha(D/"design.json")
    assert ensure_design(D,unavailable)==actual
    with TemporaryDirectory(dir=OUT) as f:
        p=Path(f)
        first=ensure_design(p,lambda:actual["env"])
        assert {**first,'at':actual['at']}==actual
        assert ensure_design(p,unavailable)==first
        for name,bad in (("inputs",{}),("draw",-1),("percentages",[33,100])):
            put(p/"design.json",{**first,name:bad})
            try:ensure_design(p,unavailable)
            except ValueError:pass
            else:raise AssertionError(name)
    assert sha(D/"design.json")==active
    print("Fresh plan, idempotence, 3 altered plans and preserved study design verified")


if __name__=="__main__":test()
