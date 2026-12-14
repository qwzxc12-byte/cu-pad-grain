"""Offline compatibility probes using only prior study checkpoints and synthetic fixtures."""
from pathlib import Path
import sys,os
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.product import *
from v36.multi import decode_model
from grain_nn import unpack_reviewed_zip,read_gray,read_labels
from predict import batches
from collections import Counter
from tempfile import TemporaryDirectory
import zipfile,subprocess,shutil

sys.path.insert(0,str(ROOT/"tests"))
from test_r3_epoch_cuda import fixture
UI=ROOT/"crates/pg_app/ui/js/screens/results/reviewed-sample.js"
SCRIPT=HERE/"offline/open_archive.mjs"
CHECK=D/"compatibility"


def archive(folder):
    fixture(folder,weak_preview=True)
    code=subprocess.run(["node",str(SCRIPT),str(folder)],check=True,capture_output=True,encoding="utf8",timeout=30)
    details=json.loads(code.stdout)
    saved=folder/"dataset.zip"
    before=sha(saved)
    meta=unpack_reviewed_zip(saved,folder/"combined")
    assert len(meta)==4
    dev=unpack_reviewed_zip(saved,folder/"develop",include_test=False)
    val=unpack_reviewed_zip(saved,folder/"eval",include_development=False)
    fields=[]
    for i,(src,r)in enumerate(meta):
        assert src=="synthetic"and r["split"]==details["split"][i]
        y=folder/r["dir"]
        separated=folder/f"separated-{i}.zip"
        split=unpack_reviewed_zip(separated,folder/f"part-{i}")
        assert len(split)==1 and split[0][0]==src
        target=folder/split[0][1]["dir"]
        with zipfile.ZipFile(folder/f"input-{i}.zip")as a,zipfile.ZipFile(separated)as b:
            assert set(a.namelist())==set(b.namelist())
            for key in a.namelist():
                name=key.split("/")[1]
                assert a.read(key)==b.read(key)==(y/name).read_bytes()==(target/name).read_bytes()
        img=read_gray(y/"image.pgm")
        roi=read_gray(y/"roi.pgm")>0
        truth=read_labels(y/"labels.u32",img.shape)
        assert np.all((truth>0)==roi)
        assert digest(img.tobytes())==r["original"]
        for f in ("image.pgm","labels.u32","roi.pgm"):
            assert (folder/dev[i][1]["dir"]/f).exists()==(r["split"]!="test")
            assert (folder/val[i][1]["dir"]/f).exists()==(r["split"]=="test")
        assert (y/"weak.pgm").is_file()==(i==3)
        fields.append(dict(id=r["id"],split=r["split"],label_sha=sha(y/"labels.u32"),positive=int(roi.sum()),
                      shape=img.shape,objects=int(len(np.unique(truth[roi]))),weak=(y/"weak.pgm").is_file()))
    assert sha(saved)==before
    return dict(ui=details,fields=fields,zip_unchanged=True,restricted_pixel_extraction=True),arrays(img,img.copy(),roi)


def restore(f):
    hashes=signature(list(MODELS.values()))
    tests={}
    before=None
    for tag in ("cu33","r3","cu31","cu32","photo","cu33"):
        m,_=trained_model(MODELS[tag],"cpu",fingerprint=True)
        target=verify(MODELS[tag])
        assert m.starting_checkpoint_sha256==target
        y,p,tr=infer(m,f["raw"],f["contrast"],f["roi"])
        assert np.isfinite(p).all() and p.shape==y.shape==f["raw"].shape
        rec=dict(sha=target,labels=digest(y.tobytes()),boundary=digest(p.tobytes()),compat=bool(m.pair_compatible),route=tr["route"])
        if tag=="cu33":
            if before is None:before=rec.copy()
            else:assert rec==before
        tests[tag]=rec
        del m
        gc.collect()
    checked(hashes)
    return dict(tested=tests,rollback=True)


def new_models(plan):
    by_arch={}
    for k,r in plan["regression"].items():
        if r["seed"]==FIRST and r["stage"]==34:by_arch.setdefault(k.split("-")[0],k)
    by_arch.update(transfer=next(k for k,r in plan["regression"].items() if k.startswith("r50-supervised-p100") and r["seed"]==FIRST),
                 pseudo=SINGLE["pseudo"][1],mask=SINGLE["ssl"][1],V=SINGLE["V"][1],T=f"links-T-s{FIRST}")
    assert len(by_arch)==13
    tested={}
    x=np.random.default_rng(37).integers(0,256,(1,192,192),"u1")
    for tag,k in by_arch.items():
        path=Path((plan["synthetic"]if tag=="T"else plan["regression"])[k]["path"])
        h=verify(path/"model.pt");verify(path/"run.json")
        if tag=="T":
            from v36.multi import probability
            m=decode_model(path,"cpu")
            y=probability(m,x[0])
            cut=None
        else:
            if tag=="V":m,cut=photo.load_model(path,"cpu")
            else:m,cut=load_model(path,"cpu",build35)
            y=batches(m,x)[0]
        assert y.shape[1:]==x.shape[1:] and np.isfinite(y).all() and y.min()>=0 and y.max()<=1
        if tag=="V":
            try:trained_model(path/"model.pt","cpu",fingerprint=True)
            except (ValueError,RuntimeError,KeyError,TypeError,AssertionError)as exc:rejected=type(exc).__name__
            else:raise AssertionError("Research checkpoint accepted as app checkpoint")
        tested[tag]=dict(model=k,sha=h,channels=int(y.shape[0]),cut=cut,bytes=(path/"model.pt").stat().st_size)
        print("loaded",k,y.shape,flush=True)
        del m
        gc.collect()
    return dict(arms=tested,incompatible_V=rejected)


def run():
    plan,token=locked();config()
    assert not torch.cuda.is_available()
    CHECK.mkdir(parents=True,exist_ok=True)
    start=now()
    print("Start",start,flush=True)
    with TemporaryDirectory(dir=CHECK)as temp:
        saved,f=archive(Path(temp))
        print(saved["ui"],flush=True)
        if "--zip"in sys.argv:return
        resume=restore(f)
        print("Original path restored",resume["rollback"],flush=True)
        models_checked=new_models(plan)
    partial=signature([Path(__file__).resolve(),SCRIPT,UI,ROOT/"tests/test_r3_epoch_cuda.py",TOOLS/"grain_dataset_zip.py",
         TOOLS/"grain_nn.py",TOOLS/"grain_annotation.py",HERE/"v37/product.py",LOCK,*MODELS.values()])
    put(CHECK/"compat.json",dict(start=start,end=now(),token=token,inputs=partial,archive=saved,restore=resume,models=models_checked))
    print("Complete",len(models_checked["arms"]),models_checked["incompatible_V"],flush=True)


if __name__=="__main__":run()
