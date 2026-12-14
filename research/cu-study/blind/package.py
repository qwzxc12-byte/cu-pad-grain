"""Assemble images and labels into *separate* stores. No inference or private data."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from blind.seal import *
import subprocess
import tempfile

BIN=Path("dist/cu-grain-preprocess-0.4.33.exe")
BASE=HOLD/"signals"
NEG=HOLD/"ebsd"


def prepare(raw):
    with tempfile.TemporaryDirectory(dir=BASE) as tmp:
        s=Path(tmp)/"source"
        s.mkdir()
        dest=Path(tmp)/"ready"
        Image.fromarray(raw).save(s/"image.pgm")
        Image.fromarray(np.full(raw.shape,255,dtype="u1")).save(s/"roi.pgm")
        # Same contrast-only stub used by tools/prepare_public_cu.py. Never derive physical units here.
        put(s/"sample.json",dict(px_w_nm=1,px_h_nm=1))
        subprocess.run([BIN,"prepare",s,dest],check=True,capture_output=True,timeout=180)
        out=crop(dest/"contrast.pgm")
        assert out.shape==raw.shape
        return out


def save(path,parts):
    path.parent.mkdir(exist_ok=True,parents=True)
    if not path.exists():
        with path.with_suffix(".part").open('wb')as out:np.savez_compressed(out,**parts)
        os.replace(path.with_suffix(".part"),path)
    with np.load(path,allow_pickle=False)as z:
        assert set(z.files)==set(parts) and all(np.array_equal(z[k],v)for k,v in parts.items())


def main():
    BASE.mkdir(parents=True,exist_ok=True)
    lock=HOLD/"package.json"
    if lock.exists():
        obj=get(lock)
        checked(obj["inputs"]);checked(obj["images"]);checked(obj["references"])
        print("Locked",len(obj["manifest"]))
        return
    assert not (HERE/"v37/freeze.json").is_file()
    info=load_sealed()
    papers,photos,files=local_panels()
    rules=get(HERE/"heldout.json")["tiles"]
    origin=get(NEG/"source-review.json")
    matching=get(NEG/"overlap.json")
    checked(matching["inputs"])
    assert matching["flags"]==[] and matching["pairs"]==906
    assert sha(BIN)==get(BOOK/"freeze.json")["inputs"][BIN.as_posix()]
    for key,a in photos.items():
        if key in info:assert np.array_equal(info[key]['raw'],a)
        else:
            info[key]=dict(raw=a,key=key,group="pair-only",doi=papers[key]["doi"],tiles=[])
    with np.load(NEG/"thin.npz",allow_pickle=False)as z:
        for k in matching["channels"]:
            name="Cios-"+k
            assert digest(z[k].tobytes())==origin["thin"]["signal"][k]["pixel_hash"]
            info[name]=dict(raw=z[k],key=name,group="low-angle",doi=origin["thin"]["doi"],tiles=[])
    manifest={}
    images={}
    references={}
    for key,r in info.items():
        a=r["raw"]
        assert a.ndim==2 and a.dtype==np.uint8
        print(key,a.shape,r["group"],flush=True)
        path=BASE/(key+".npz")
        save(path,dict(raw=a,contrast=prepare(a)))
        images.update(signature([path]))
        if r["tiles"]:
            lab=HOLD/"references"/(key+".npz")
            save(lab,{n:r[n] for n in ("valid","core","truth","initial","weak","uncertain")})
            references.update(signature([lab]))
        manifest[key]=dict(key=key,group=r["group"],doi=r["doi"],shape=a.shape,pixels=digest(a.tobytes()),
                           tiles=r["tiles"],pairs=key in rules)
    print('Prepared',len(images),len(references),flush=True)
    assert len(images)==18 and len(references)==8 and sum(x["pairs"] for x in manifest.values())==10
    signatures=signature([Path(__file__).resolve(),D/"areas.json",D/"labels.json",HOLD/"lock.json",NEG/"source-review.json",
                         NEG/"overlap.json",HERE/"heldout.json",HERE/"paired/README.md",BIN])
    put(lock,dict(inputs=signatures,images=images,references=references,manifest=manifest,at=now()))


if __name__=="__main__":main()
