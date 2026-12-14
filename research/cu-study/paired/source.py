"""Public historical training exposure, prohibited as a performance test. Read signal arrays and coordinates, verify against the published metadata."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from common import *
from paired import hdf,copper
import numpy as np

DIR=hdf.DIR
EXPECTED='92f49ee909261e7cc040a0568987666b5a308c2547c6dd3d4840f57f83c77538'
DOI='10.5281/zenodo.16902083'
FS=('Centre','Left','Right')


def read_pair():
    assert sha(hdf.SOURCE)==EXPECTED
    s={}
    with hdf.File() as f:
        def value(src,name):
            return f.numeric(f"1/{src}/Header/{name}").item()
        for short,src in (("EB","EBSD"),("FS","Electron Image")):
            s[short+"_shape"]=tuple(int(value(src,k+" Cells")) for k in ["Y","X"])
            xy=[value(src,k+" Step")for k in ["X","Y"]]
            assert xy[0]>0 and xy[0]==xy[1]
            s[short+"_um"]=float(xy[0])
            s[short+"_tilt"]=float(np.rad2deg(value(src,"Stage Position/Tilt")))
        assert s["EB_shape"]==(547,1031) and s["FS_shape"]==(1280,2048)
        assert abs(s["FS_tilt"]-s["EB_tilt"])<.01
        e=lambda x:f.numeric("1/EBSD/Data/"+x).reshape(s["EB_shape"])
        Y,X=np.indices(s["EB_shape"])
        assert np.allclose(e("X"),X*s["EB_um"]) and np.allclose(e("Y"),Y*s["EB_um"])
        data=dict(bc=e("Band Contrast").astype('f'),indexed=e("Phase")==1,
                  eulers=f.numeric("1/EBSD/Data/Euler").reshape(s["EB_shape"]+(3,)))
        assert data["indexed"].sum()==511713
        for part in FS:
            data[part]=f.numeric(f"1/Electron Image/Data/FSE/Lower {part} 19").reshape(s["FS_shape"]).astype('f')
    assert all(np.isfinite(v).all() for v in data.values())
    return s,data


def grey(a):
    low,high=np.quantile(a,[.005,.995])
    assert low<high
    return np.rint(np.clip((a-low)*(255./(high-low)),0,255)).astype(np.uint8)


def plates(data):
    d={k:grey(data[k])for k in FS}
    d["mean"]=np.rint(np.mean(list(d.values()),axis=0)).astype(np.uint8)
    return d


def orientation_data(data,limits=(5,10,15)):
    q=copper.quaternion(data["eulers"])
    a=data["indexed"]
    angles=copper.bond_angles(q,a)
    return {th:copper.components(angles,a,limit=th)for th in limits}


if __name__=="__main__":
    s,data=read_pair()
    print(s)
    for th,(ids,d) in orientation_data(data).items():
        b=np.bincount(ids.ravel())[1:]
        t=copper.full_ids(ids,np.ones(ids.shape,bool))
        print(th,d,int(copper.seams(ids).sum()),np.quantile(b,[.05,.25,.5,.75,.95,1]),'inner',len(np.unique(t))-1)
    print(copper.validate())
