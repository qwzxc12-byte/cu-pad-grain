"""Numerical disorientation under the 24 proper rotations of a cubic crystal."""
import numpy as np
from scipy.spatial.transform import Rotation
from scipy import ndimage as ndi


def quaternion(eulers):
    """Bunge ZXZ in radians, crystal to specimen, scalar last."""
    if not np.isfinite(eulers).all() or eulers.shape[-1]!=3:raise ValueError("Bad Euler data")
    return Rotation.from_euler("ZXZ",eulers.reshape(-1,3)).as_quat().reshape(eulers.shape[:-1]+(4,))


def angle(a,b):
    """Least misorientation deg. Max quaternion dot over the cubic proper rotation group."""
    x,y,z,w=np.moveaxis(a,-1,0)
    X,Y,Z,W=np.moveaxis(b,-1,0)
    v=np.stack((w*X-x*W-y*Z+z*Y,w*Y-y*W+x*Z-z*X,w*Z-z*W-x*Y+y*X,w*W+x*X+y*Y+z*Z),-1)
    v=np.sort(np.abs(v),axis=-1)
    dp=np.maximum(np.maximum(v[...,3],v.sum(axis=-1)*.5),(v[...,3]+v[...,2])*np.sqrt(.5))
    return np.rad2deg(2*np.arccos(np.minimum(1.,dp)))


def bond_angles(q,valid):
    if valid.shape!=q.shape[:-1] or valid.dtype!=np.bool_:raise ValueError("Grid")
    out=[]
    for axis in (0,1):
        a=[slice(None)]*2
        a[axis]=slice(None,-1)
        b=[slice(None)]*2
        b[axis]=slice(1,None)
        a=tuple(a)
        b=tuple(b)
        both=valid[a]&valid[b]
        result=np.full(both.shape,np.inf,dtype=np.float32)
        result[both]=angle(q[a][both],q[b][both])
        out.append(result)
    return tuple(out)


def components(angles,valid,limit=10.,minimum=5):
    """Connect observed first neighbours only. Unindexed pixels are never imputed."""
    h,w=valid.shape
    y,x=angles
    nodes=np.zeros((2*h-1,2*w-1),bool)
    nodes[::2,::2]=valid
    nodes[1::2,::2]=(y<limit)&valid[1:]&valid[:-1]
    nodes[::2,1::2]=(x<limit)&valid[:,1:]&valid[:,:-1]
    roots=ndi.label(nodes)[0][::2,::2]
    counts=np.bincount(roots.ravel())
    keep=counts>=minimum
    keep[0]=False
    ids=np.where(keep,np.cumsum(keep),0)[roots].astype(np.uint32)
    assert ((ids==0)|valid).all()
    return ids,dict(total=int(len(counts)-1),accepted=int(ids.max()),
                    discarded_pixels=int(((ids==0)&valid).sum()),observed=int(valid.sum()))


def seams(ids):
    """Count only interfaces between indexed neighbours."""
    take=ids>0
    h=(ids[:-1]!=ids[1:])&take[:-1]&take[1:]
    v=(ids[:,:-1]!=ids[:,1:])&take[:,:-1]&take[:,1:]
    mask=np.zeros_like(take)
    mask[:-1]|=h
    mask[:,:-1]|=v
    return mask


def perimeter_mask(valid):
    return valid&~ndi.binary_erosion(valid,structure=np.ones((3,3),bool),border_value=False)


def full_ids(ids,window):
    """Drop IDs crossing the rectangular field. Retain holes as unmeasured area."""
    cut=np.unique(ids[perimeter_mask(window)|~window])
    return np.where(window&~np.isin(ids,cut),ids,0)


def validate():
    g=Rotation.create_group('O')
    a=Rotation.random(1000,random_state=106)
    b=Rotation.random(1000,random_state=305)
    direct=angle(a.as_quat(),b.as_quat())
    ref=np.rad2deg((a.inv()*b).reduce(left=g,right=g).magnitude())
    assert np.max(np.abs(direct-ref))<1e-9
    assert np.allclose(direct,angle(b.as_quat(),a.as_quat()))
    q=quaternion(np.deg2rad([[0,0,0],[90,0,0],[90,90,90],[30,0,0],[0,0,60]]))
    assert np.allclose(angle(q[:1],q),[0,0,0,30,30],atol=1e-5)
    field=np.broadcast_to(q[0],(12,20,4)).copy()
    field[:,10:]=q[3]
    field[0,0]=q[3]
    valid=np.ones((12,20),bool)
    valid[5:9,4]=False
    labels,info=components(bond_angles(field,valid),valid)
    assert info==dict(total=3,accepted=2,discarded_pixels=1,observed=236)
    assert np.all(seams(labels)[:,9]) and seams(labels).sum()==12
    assert not full_ids(labels,valid|True).any()
    return {"symmetry_test_max_error_deg":float(np.max(np.abs(direct-ref))),"test_components":info}


if __name__=="__main__":print(validate())
