"""Reprepare the same ROI and use only public fields and fixed non-geometric stressors."""
from pathlib import Path
import sys,os
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.registry import *
from history import historical_fields
from predict import write_npz,read_npz
from grain_nn import run_rust,read_gray
from evaluate_cu33 import RUNNER
from tempfile import TemporaryDirectory
from PIL import Image
import cv2

STRESS=D/"robust"
PIX=STRESS/"input"


def contrast(gray,mask):
    # Scale placeholders are only required by the prepare utility; no real measurement uses them.
    with TemporaryDirectory(dir=STRESS)as temp:
        root=Path(temp)
        source=root/"source"
        source.mkdir()
        Image.fromarray(gray).save(source/"image.pgm")
        Image.fromarray((mask.astype("u1")*255)).save(source/"roi.pgm")
        put(source/"sample.json",dict(px_w_nm=1.,px_h_nm=1.))
        run_rust(RUNNER,"prepare",source,root/"ready")
        return read_gray(root/"ready/contrast.pgm")


def main():
    doc,key=locked()
    cv2.setNumThreads(1)
    verify(RUNNER)
    STRESS.mkdir(exist_ok=True,parents=True)
    start=STRESS/"inputs.json"
    if start.exists():
        v=get(start);assert v["token"]==key
        checked(v["files"])
        return
    cases=historical_fields()
    info=[]
    keep=[]
    for i,f in enumerate(cases):
        k=f["key"]
        for setting in SETTINGS:
            raw=apply_change(f["raw"],setting,i)
            assert raw.dtype==np.uint8 and raw.shape==f["raw"].shape
            path=PIX/setting/(k+".npz")
            if path.is_file():
                data=read_npz(path,key)
                assert np.array_equal(data["raw"],raw) and np.array_equal(data["roi"],f["roi"])
                view=data["contrast"]
            else:
                view=contrast(raw,f["roi"])
                write_npz(path,key=key,raw=raw,roi=f["roi"],contrast=view)
            assert view.shape==raw.shape
            if setting=="nominal"and not np.array_equal(f["contrast"],view):
                raise ValueError("Preprocessor mismatch "+k+" "+str(np.sum(f["contrast"]!=view)))
            keep.append(path)
            valid=f["core"]&f["valid"]
            info.append(dict(condition=setting,key=k,doi=f["doi"],mean=float(raw[valid].mean()),
               deviation=float(raw[valid].std()),saturated=float(np.isin(raw[valid],[0,255]).mean()),
               pixels=digest(raw.tobytes()),roi=digest(f["roi"].tobytes()),support=int(valid.sum())))
        print(i+1,k,flush=True)
    assert len(keep)==98
    put(start,dict(files=signature([*keep,Path(__file__).resolve()]),rows=info,token=key))
    print("14 exact nominal contrasts, 84 stress images. All masks unchanged.",flush=True)

if __name__=="__main__":main()
