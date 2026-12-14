"""Local, frozen model adapters. Inference signatures accept only the image, contrast and ROI."""
from pathlib import Path
import sys,os
os.environ["CUBLAS_WORKSPACE_CONFIG"]=":4096:8"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.registry import *
from v36 import photo_fields as photo
from evaluate_cu33 import MODELS,infer
from grain_annotation import trained_model,boundary_scores
from grain_cu import native_regions
from grain_links import link_scores
from v35.encoders import build35
from predict import (torch,settings,process_memory,sync,load_model,calibrated,tiled,write_npz,read_npz,map_identity,
                     cv2,perf_counter)
from fieldwork import calibrated_pair,prob33,route33
import gc


def config():
    settings(FIRST)
    cv2.setNumThreads(1)
    cv2.ocl.setUseOpenCL(False)
    torch.use_deterministic_algorithms(True)


def arrays(raw,contrast,roi):
    if not (raw.ndim==2 and raw.shape==contrast.shape==roi.shape and raw.size and raw.dtype==np.uint8
            and contrast.dtype==np.uint8 and roi.dtype==bool and roi.any()):
        raise ValueError("Aligned image inputs and a nonempty ROI required")
    return dict(raw=raw,roi=roi,contrast=contrast)


def check_label(y,f):
    if y.shape!=f["raw"].shape or y.dtype.kind not in "ui" or np.any(y[~f["roi"]])or y.min()<0:
        raise ValueError("Invalid region map")
    return y.astype("u4",copy=False)


def open_single(tag,device):
    stage,name=SINGLE[tag]
    folder=root(stage)/name
    verify(folder/"model.pt");verify(folder/"run.json")
    if stage==36:return photo.load_model(folder,device)
    return load_model(folder,device,build35)


def open_legacy(tag,device):
    p=MODELS[tag]
    h=verify(p)
    model,_=trained_model(p,device,fingerprint=True)
    assert model.starting_checkpoint_sha256==h
    if not model.pair_compatible:raise ValueError("Incompatible R3")
    if tag=="cu33":assert getattr(model.grain_links,"cu_merge",None)is None
    return model


def active(model,f):
    yes,stat=route33(model,f)
    return ("cu_affinities"if yes else "cu_microscope"),float(stat)


def predict_single(model,f,tag,cut,events,full=True,batch=4):
    t=perf_counter()
    planes=tiled(model,f["raw"],batch=batch,events=events)
    q=planes[0].copy()
    seconds=dict(forward=perf_counter()-t)
    payload=dict(prob=q)
    if tag=="V":
        assert planes.shape[0]==9
        payload["error"]=planes[7].copy()
    if full:
        post=perf_counter()
        payload["labels"]=check_label(calibrated(q,f["roi"],cut),f)
        seconds["post"]=perf_counter()-post
    return payload,dict(route="watershed",cut=cut,seconds=sum(seconds.values()),**seconds)


def original(model,f,tag):
    labels,ds,trace=infer(model,f["raw"],f["contrast"],f["roi"])
    items=dict(labels=check_label(labels,f))
    if tag=="cu33":
        route,gate=active(model,f)
        assert route==trace["route"] and np.isclose(trace["affinity_score"],gate)
        if route=="cu_microscope":
            p=prob33(model,f,ds)
            items["base"]=p
    return items,trace


def join(base,route,q,f,tag):
    if route=="cu_affinities":
        return dict(labels=check_label(base["labels"],f)),dict(route=route,unchanged=True,seconds=0.)
    if route!="cu_microscope":raise ValueError("Unregistered route")
    start=perf_counter()
    merged=refined(base["base"],q,tag)
    y=check_label(calibrated_pair(merged,f),f)
    return dict(labels=y),dict(route=route,unchanged=False,seconds=perf_counter()-start)


def standalone(model,hybrid,f,events):
    # Direct end-to-end evaluation of the registered primary. No truth, source label or filename.
    t=perf_counter()
    route,score=active(model,f)
    ds=boundary_scores(model,f["contrast"])
    if route=="cu_affinities":
        callback={}
        labels=native_regions(model.grain_links,f["raw"],f["roi"],callback)
        assert callback["route"]==route and labels is not None
    else:
        base=prob33(model,f,ds)
        q=tiled(hybrid,f["raw"],events=events)[0]
        p=refined(base,q,"v36")
        labels=calibrated_pair(p,f)
    return check_label(labels,f),dict(route=route,affinity_score=score,seconds=perf_counter()-t)
