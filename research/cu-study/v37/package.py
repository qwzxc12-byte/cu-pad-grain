"""Create a reports-only local archive and verify every included byte, local hyperlink and QA hash."""
from pathlib import Path
import csv,io,os,sys,re,posixpath
from html.parser import HTMLParser
from urllib.parse import urlsplit,unquote
from zipfile import ZipFile,ZipInfo,ZIP_DEFLATED
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.home import MENU,REPORT
from v37.registry import D,locked
from common import OUT,get,sha,digest,put,read,now,checked,signature

DEST=OUT/"Cu-Grain-0.4.34-0.4.37-reports.zip"
EXPECTED={"runs":393,"scores":520,"fields":7280,"camera":72,"contacts":4872,"supplement":96,
          "synthetic":90,"synthetic-fields":9720,"runtime":36,"devices":12,"stability":490}


class Page(HTMLParser):
    def __init__(self,source):
        super().__init__()
        self.ids=set()
        self.links=[]
        self.external=set()
        self.feed(source)
        self.close()
        assert "default-src 'none'"in source and "connect-src 'none'"in source
    def handle_starttag(self,tag,pairs):
        a=dict(pairs)
        if "id"in a:
            assert a["id"]not in self.ids,a["id"]
            self.ids.add(a["id"])
        assert tag not in {"iframe","embed","object","base","link","form"}
        if "src"in a:assert a["src"].startswith("data:"),tag
        if tag=="a" and "href"in a:
            link=urlsplit(a["href"])
            if link.scheme:
                assert link.scheme in ("http","https")and link.netloc and "noreferrer"in a.get("rel","")
                self.external.add(a["href"])
            else:
                assert not link.netloc and not link.query
                self.links.append((unquote(link.path),unquote(link.fragment)))


def check_rows(name,data):
    r=csv.reader(io.StringIO(data.decode("utf-8-sig"),newline=""),strict=True)
    h=next(r)
    assert h and len(h)==len(set(h)),(name,h)
    n=0
    for row in r:
        assert len(row)==len(h),(name,n)
        for v in row:
            if v.strip().startswith(("=","@","+","-")):
                try:float(v)
                except ValueError:raise ValueError((name,n,v[:48]))
        n+=1
    assert n>0
    return n


def audit(blobs):
    docs={}
    rows={}
    public=set()
    for name,data in blobs.items():
        assert re.fullmatch(r'(?:guide/)?[a-z0-9.-]+\.(html|csv)',name),name
        assert not re.search(rb'(?i)\b[a-z]:[\\/]users[\\/]',data),name
        if name.endswith(".html"):
            page=Page(data.decode("utf8"))
            docs[name]=page
            public.update(page.external)
        else:rows[name]=check_rows(name,data)
    refs=0
    for name,doc in docs.items():
        for href,anchor in doc.links:
            target=posixpath.normpath(posixpath.join(posixpath.dirname(name),href))if href else name
            assert target in blobs,(name,href,target)
            if anchor:assert anchor in docs[target].ids,(name,href,anchor)
            refs+=1
    for k,n in EXPECTED.items():
        name="0.4.37-"+k+".csv"
        if name in blobs:assert rows[name]==n,(name,rows[name],n)
    return dict(html=len(docs),tables=len(rows),rows=sum(rows.values()),links=refs,references=len(public),counts=rows)


def checked_file(name,expected):
    path=REPORT/name
    assert path.is_file()and path.resolve().is_relative_to(REPORT.resolve()),name
    data=path.read_bytes()
    assert digest(data)==expected,name
    return data


def checked_page(name,f):
    x=get(f)
    assert x["offline"]and not x["requests"]and not x["errors"],name
    return checked_file(name,x["sha256"])


def build(probe):
    _,token=locked()
    blobs={}
    for k in MENU:
        page="0.4."+k+".html"
        if probe and not(REPORT/page).exists():continue
        blobs[page]=checked_page(page,OUT/("v"+k)/"qa/browser.json")
    for p in sorted(REPORT.glob("*.csv")):
        if p.name.startswith(("0.4.34-","0.4.35-","0.4.36-","0.4.37-")) or p.name=="size-history.csv":
            blobs[p.name]=checked_file(p.name,sha(p))
    if probe:
        print("Available views and numeric data",audit(blobs))
        return
    pages=get(D/"pages.json")
    home=get(D/"home.json")
    index=get(D/"qa/index.json")
    reader=get(D/"qa/reader.json")
    assert not reader["errors"]and not reader["requests"]
    assert home["token"]==token and home["html"]==index["sha256"]
    assert len(MENU)==home["charts"]==index["charts"]==12
    assert len(pages)==len(reader["summary"])==home["pages"]==index["pages"]
    for p in pages:
        name=p["url"]
        assert name.startswith("guide/")and name.endswith(".html")
        blobs[name]=checked_file(name,reader["summary"][name]["hash"])
    blobs["index.html"]=checked_page("index.html",D/"qa/index.json")
    for path in ("decision.json","answers.json"):
        info=get(D/path)
        assert info["token"]==token
        checked(info["inputs"])
    assert info["count"]==20
    stats=audit(blobs)
    assert stats["html"]==1+len(pages)+len(MENU)
    assert stats["tables"]==index["csv"]==home["raw"]
    assert all("0.4.37-"+k+".csv"in blobs for k in EXPECTED)
    assert set(blobs)-{"index.html"}<={p for p,_ in Page(blobs["index.html"].decode()).links}
    hashes={n:digest(data)for n,data in sorted(blobs.items())}
    blobs["SHA256SUMS.txt"]="".join(f"{h}  {n}\n"for n,h in hashes.items()).encode("ascii")
    buf=io.BytesIO()
    with ZipFile(buf,"w")as z:
        for name in ["index.html",*sorted(set(blobs)-{"index.html"})]:
            f=ZipInfo(name,date_time=(2026,12,14,0,0,0))
            f.create_system=0
            z.writestr(f,blobs[name],compress_type=ZIP_DEFLATED,compresslevel=6)
    final=buf.getvalue()
    checksum=digest(final)
    if DEST.exists():
        if sha(DEST)!=checksum:
            old=get(D/"bundle.json")
            assert old["token"]==token and sha(DEST)==old["sha256"]
            temp=DEST.with_suffix(".zip.part")
            with temp.open("xb")as f:f.write(final)
            os.replace(temp,DEST)
    else:
        with DEST.open("xb")as f:f.write(final)
    assert sha(DEST)==checksum
    with ZipFile(DEST,"r")as z:
        assert set(z.namelist())==set(blobs)and len(z.namelist())==len(blobs)
        assert z.testzip()is None
        for name,data in blobs.items():assert z.read(name)==data
    stats.update(size=DEST.stat().st_size,sha256=checksum,files=len(blobs),token=token,generated=now(),hashes=hashes,
        inputs=signature([Path(__file__).resolve(),D/"home.json",D/"pages.json",D/"qa/reader.json",D/"qa/index.json",D/"answers.json"]))
    put(D/"bundle.json",stats)
    print(DEST,{k:v for k,v in stats.items()if k not in ("inputs","counts","hashes")})


if __name__=="__main__":build("--probe"in sys.argv)
