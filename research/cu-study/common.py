"""Shared locations. No downloads. All input paths are local."""
from pathlib import Path
from datetime import datetime, timezone
import hashlib
import sys
import json
import os

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
if ROOT != Path.cwd():
    raise RuntimeError("Run at the Cu grain project root")
TOOLS = ROOT/"tools"
sys.path[:0] = [str(HERE), str(TOOLS)]
OUT = Path("target/cu-study")
DATA = OUT/"data"
OLD = Path("target/verification-0.4.33")
S33 = Path("target/runtime/study33")
BOOK = Path("research/cu-0.4.33")
SEEDS = (20261214,20261215,20261216)


def now():
    return datetime.now(timezone.utc).isoformat()


def read(p):
    return Path(p).read_text("utf8")


def get(p):
    return json.loads(read(p))


def put(p,x):
    p=Path(p)
    p.parent.mkdir(parents=True,exist_ok=True)
    temp=p.with_suffix(".part")
    temp.write_text(json.dumps(x,ensure_ascii=False,indent=2,allow_nan=False)+"\n",encoding="utf8",newline="\n")
    os.replace(temp,p)


def log(p,x):
    p=Path(p)
    p.parent.mkdir(parents=True,exist_ok=True)
    with p.open("a",encoding="utf8",newline="\n") as stream:
        stream.write(json.dumps(x,ensure_ascii=False,allow_nan=False)+"\n")


def sha(p):
    with Path(p).open("rb") as f:
        return hashlib.file_digest(f,"sha256").hexdigest()


def digest(blob):
    return hashlib.sha256(blob).hexdigest()


def signature(paths):
    return {Path(p).relative_to(ROOT).as_posix() if Path(p).is_absolute() else Path(p).as_posix():sha(p)
            for p in sorted(paths)}


def checked(files):
    for k,v in files.items():
        if sha(k)!=v:
            raise ValueError("Changed input "+k)
