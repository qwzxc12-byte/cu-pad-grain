"""Register the published copper29 electron image to its EBSD grid. Offline conversion only."""
import numpy as np
import cv2
from scipy import ndimage
from scipy.spatial.transform import Rotation


def load(path):
    import h5py
    cv2.setNumThreads(2)
    out={}
    with h5py.File(path,'r') as f:
        g=f["1/EBSD/Header"];d=f["1/EBSD/Data"]
        w,h=[int(g[a+' Cells'][0]) for a in 'XY']
        if g['Phases/1/Phase Name'][0].lower()!=b'copper' or d['Euler'].attrs["Unit"]!='rad':
            raise ValueError("Expected copper phase 1 with Euler angles in radians")
        shape=(h,w)
        out['shape']=shape
        for name in ('Band Contrast','Phase','Error','Mean Angular Deviation','Euler'):
            out[name]=d[name][:].reshape(shape+((3,) if name=='Euler' else ()))
        out['step']=[float(g[k+' Step'][0]) for k in 'XY']
        if '1/Electron Image/Data/SE/ABSinner_0deg' in f:
            head=f['1/Electron Image/Header']
            shape=tuple(int(head[a+' Cells'][0]) for a in 'YX')
            out["raw"]=f['1/Electron Image/Data/SE/ABSinner_0deg'][:].reshape(shape)
            out["sem_step"]=float(head["X Step"][0])
    return out

def misorientation(euler,axis,check=False):
    h,w=euler.shape[:2]
    orientations=Rotation.from_euler('ZXZ',euler.reshape(-1,3))
    index=np.arange(w*h).reshape(h,w)
    a,b = (index[:,:-1],index[:,1:]) if axis==0 else (index[:-1],index[1:])
    q=(orientations[a.ravel()].inv()*orientations[b.ravel()]).as_quat()
    # Maximum dot product over the 24 proper rotations of cubic Cu.
    cub=Rotation.create_group('O').as_quat()
    best=np.empty(len(q))
    for i in range(0,len(q),20000):
        best[i:i+20000]=np.max(np.abs(q[i:i+20000] @ cub.T),axis=1)
    if check:
        vals=np.sort(np.abs(q),axis=1)
        fast=np.maximum.reduce([vals[:,3],(vals[:,2]+vals[:,3])/np.sqrt(2.),vals.sum(axis=1)/2])
        np.testing.assert_allclose(best,fast,atol=1e-7)
    return (2*np.rad2deg(np.arccos(np.clip(best,0.,1.)))).reshape(a.shape)

def ebsd_labels(data,angle=10):
    ok=(data['Phase']==1)&(data['Error']==1)&(np.rad2deg(data['Mean Angular Deviation'])<=1.5)
    h,w=ok.shape
    graph=np.zeros((2*h-1,2*w-1),bool)
    graph[::2,::2]=ok
    target=np.zeros_like(ok)
    unsure=np.zeros_like(ok)
    for i,(a,b,mid) in enumerate(((np.s_[:,:-1],np.s_[:,1:],np.s_[::2,1::2]),(np.s_[:-1,:],np.s_[1:,:],np.s_[1::2,::2]))):
        diff=misorientation(data['Euler'],i,check=True)
        valid=ok[a]&ok[b]
        graph[mid]=valid&(diff<angle)
        target[a]|=valid&(diff>=angle)
        unsure[a]|=valid&(np.abs(diff-angle)<=2)
    labels,n=ndimage.label(graph)
    labels=labels[::2,::2].copy()
    counts=np.bincount(labels.ravel())
    mask=ok&(counts[labels]>=5)&~ndimage.binary_dilation(unsure)
    return labels,mask,target

def stretch(d,limits=(1,99)):
    lo,hi=np.percentile(d,limits)
    return np.clip((d.astype('f')-lo)/(hi-lo),0.,1.).astype('f')
def grad(a,s=1.1):
    gray=ndimage.gaussian_filter(a,s)
    return np.hypot(ndimage.sobel(gray,0),ndimage.sobel(gray,1))


def signals(data):
    bc=stretch(data['Band Contrast'])
    raw=cv2.resize(data['raw'].astype('f'),None,fx=data['sem_step']/data['step'][0],
                   fy=data['sem_step']/data['step'][1],interpolation=cv2.INTER_AREA)
    raw=stretch(raw)
    e=stretch(np.maximum(0,ndimage.gaussian_filter(bc,3.)-bc))
    g=stretch(grad(raw,.8),[5,94])
    g=stretch(np.maximum(0,g-.8*ndimage.gaussian_filter(g,5.)))
    return ndimage.gaussian_filter(e,.85),ndimage.gaussian_filter(g,.8),raw


def match_grid(e,g,start,side=80,step=68,search=45):
    # start maps BC coordinates to the downsampled electron image.
    matches=[]
    r=side//2
    for cy in range(r+8,e.shape[0]-r,step):
        for cx in range(r+8,e.shape[1]-r,step):
            patch=e[cy-r:cy+r,cx-r:cx+r]
            x,y=np.rint(start@np.array([cx,cy,1.])).astype(int)
            x0=max(0,x-r-search);y0=max(0,y-r-search)
            area=g[y0:y+r+search,x0:x+r+search]
            if min(area.shape)<side+1:continue
            response=cv2.matchTemplate(area,patch,cv2.TM_CCOEFF_NORMED)
            _,score,_,(u,v)=cv2.minMaxLoc(response)
            def refine(q,n):
                if 0<n<len(q)-1:
                    a,b,c=q[n-1:n+2]
                    if 2*b>a+c:return .5*(c-a)/(2*b-a-c)
                return 0.
            px,py=u+r+x0+refine(response[v],u),v+r+y0+refine(response[:,u],v)
            response[max(0,v-4):v+5,max(0,u-4):u+5]=-1
            matches.append((cx,cy,px,py,score,float(score-response.max())))
    return np.asarray(matches)



def register(data):
    from scipy.interpolate import RBFInterpolator
    e,g,raw=signals(data)
    H,W=e.shape
    Y,X=np.indices(e.shape,dtype='f')
    coords=np.stack((X,Y),-1)
    start=np.array([[1.,0.,0.],[0.,1.,70.]])
    I=np.array([[1.,0.,0.],[0.,1.,0.]])
    p=match_grid(e,g,start,side=64,step=64,search=140)
    partition=lambda p:(p[:,0]//64+2*(p[:,1]//64))%4!=0
    train=partition(p)
    affine,inliers=cv2.estimateAffine2D(p[train,:2],p[train,2:4],ransacReprojThreshold=4.)
    if affine is None or inliers is None or inliers.sum()<40:
        raise ValueError('Insufficient image-registration inliers')
    print('affine',affine)
    stats=[]
    def warp(d):
        return cv2.remap(d,remap[:,:,0],remap[:,:,1],cv2.INTER_LINEAR,borderMode=cv2.BORDER_CONSTANT)
    remap=(coords@affine[:,:2].T+affine[:,2]).astype('f')
    def evaluate():
        match=match_grid(e,warp(g),I,side=48,step=64,search=9)
        inside=warp(np.ones_like(g,dtype='f'))>.99
        inside=ndimage.minimum_filter(inside,size=49,mode="constant")
        good=inside[match[:,1].astype(int),match[:,0].astype(int)]&(match[:,4]>.24)&(match[:,5]>.045)
        train=partition(match)
        delta=match[:,2:4]-match[:,:2]
        residual=np.linalg.norm(delta,axis=1)
        for sel in (train,~train):
            vals=residual[sel&good]
            print('train' if sel is train else 'check',int(sel.sum()),len(vals),np.round(np.percentile(vals,[50,90,100]),3))
        hold=good&~train
        stats.append(dict(check_n=int((~train).sum()),check_confident=int(hold.sum()),
                          median_px=float(np.median(residual[hold])),p90_px=float(np.percentile(residual[hold],90)),
                          max_px=float(np.max(residual[hold]))))
        return match,good,train,delta,residual
    for it in range(1):
        match,good,train,delta,residual=evaluate()
        fit=good&train&(residual<6)
        # A smooth displacement field at a scale larger than a grain.
        rbf=RBFInterpolator(match[fit,:2]/64,delta[fit],kernel='thin_plate_spline',smoothing=.14)
        small=rbf(coords[::4,::4].reshape(-1,2)/64).reshape(*coords[::4,::4].shape)
        d=cv2.resize(small,(W,H),interpolation=cv2.INTER_CUBIC)
        remap=remap + (d@affine[:,:2].T).astype('f')
    match,good,train,delta,residual=evaluate()
    inside=warp(np.ones_like(g,dtype='f'))>.99
    qa=good&(residual<=1.5)
    good_tiles=np.zeros((H,W),bool)
    for cx,cy in match[qa,:2].astype(int):
        good_tiles[cy-32:cy+32,cx-32:cx+32]=True
    sem=warp(raw)
    return (sem*255).round().astype(np.uint8),good_tiles & ndimage.binary_erosion(inside,iterations=4),stats,remap

