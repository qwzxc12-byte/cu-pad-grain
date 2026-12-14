"""Read-only numeric HDF5 access using the already installed HDF5 C runtime. No download."""
from pathlib import Path
import ctypes as c
import os
import shutil
import hashlib
import numpy as np

HERE=Path(__file__).resolve().parents[1]
DIR=Path("target/cu-study/hold/ebsd")
TRAIN=Path('target/runtime/public32')
SOURCE=TRAIN/'copper29.h5oina'
THIN=TRAIN/'cu-thinfilm.h5oina'
THIN_SHA='2a4b63066b063449aec3bfe42e8b26d6b4297ef5181910e86688ed12e1cf4a52'
MD5="ffe617d5cb3d2e4ed1a5e3b7d27d6e11"


def confirm(path=SOURCE,digest=MD5):
    with path.open("rb") as stream:
        if hashlib.file_digest(stream,"md5").hexdigest()!=digest:raise ValueError("Source data mismatch")


class File:
    """Minimal reader for the numeric datasets in the published file. No objects deserialized."""
    def __init__(self,path=SOURCE):
        os.environ["HDF5_PLUGIN_PRELOAD"]="::"
        if path==SOURCE:confirm()
        elif path==THIN:
            with path.open('rb') as stream:
                if hashlib.file_digest(stream,'sha256').hexdigest()!=THIN_SHA:raise ValueError('Archive mismatch')
        else:raise ValueError('Only the two pinned archives are supported')
        lib=Path(shutil.which("matlab")).resolve().parent/"win64"
        with os.add_dll_directory(str(lib)):
            self.dll=d=c.CDLL(str(lib/"hdf5.dll"))
        h=c.c_longlong
        v=c.c_void_p
        self.callback=c.CFUNCTYPE(c.c_int,h,c.c_char_p,v,v)
        for name,rt,args in (
            ("H5Fopen",h,[c.c_char_p,c.c_uint,h]), ("H5Fclose",c.c_int,[h]),
            ("H5Dopen2",h,[h,c.c_char_p,h]), ("H5Dclose",c.c_int,[h]),
            ("H5Dget_space",h,[h]), ("H5Sclose",c.c_int,[h]), ("H5Sget_simple_extent_ndims",c.c_int,[h]),
            ("H5Sget_simple_extent_dims",c.c_int,[h,v,v]), ("H5Dread",c.c_int,[h,h,h,h,h,v]),
            ("H5Lvisit2",c.c_int,[h,c.c_int,c.c_int,self.callback,v]),
            ("H5Eset_auto2",c.c_int,[h,v,v])):
            f=getattr(d,name)
            f.restype=rt
            f.argtypes=args
        if d.H5open()<0:raise RuntimeError("HDF5 unavailable")
        d.H5Eset_auto2(0,None,None)
        self.id=d.H5Fopen(str(path).encode('ascii'),0,0)
        if self.id<0:raise ValueError("Cannot read HDF5 data")
        self.dtype=h.in_dll(d,"H5T_NATIVE_DOUBLE_g").value

    def keys(self):
        paths=[]
        def collect(group,name,info,context):
            paths.append(name.decode("utf8",errors="replace"))
            return 0
        if self.dll.H5Lvisit2(self.id,0,0,self.callback(collect),None)<0:raise ValueError("Listing archive")
        return paths

    def numeric(self,key,shape_only=False):
        d=self.dll
        ds=d.H5Dopen2(self.id,key.encode('utf8'),0)
        if ds<0:raise KeyError(key)
        try:
            space=d.H5Dget_space(ds)
            if space<0:raise ValueError("Missing space")
            try:
                n=d.H5Sget_simple_extent_ndims(space)
                if n<0 or n>4:raise ValueError(n)
                sizes=(c.c_ulonglong*n)()
                if d.H5Sget_simple_extent_dims(space,sizes,None)!=n:raise ValueError("Missing shape")
                shape=tuple(sizes)
            finally:d.H5Sclose(space)
            if shape_only:return shape
            if np.prod(shape)>20_000_000:raise ValueError("Unexpected dataset size")
            out=np.empty(shape,np.float64)
            if d.H5Dread(ds,self.dtype,0,0,0,c.c_void_p(out.ctypes.data))<0:raise ValueError("Non-numeric field")
            return out
        finally:d.H5Dclose(ds)

    def __enter__(self):return self
    def __exit__(self,*a):self.dll.H5Fclose(self.id)


if __name__=="__main__":
    with File() as f:
        for k in f.keys():
            if "/Data/" in k or any(x in k for x in ["Step","Cells","Dimension","Tilt"]):
                try:print(k,f.numeric(k,True))
                except KeyError:pass
