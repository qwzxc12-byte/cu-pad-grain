"""Point-pair explorer. Re-derive center and majority votes from maps, and verify all against the scored CSV."""
from pathlib import Path
import sys,os,csv
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37 import held
from v37.contrasts import *
from viewer import png,STATIC,REPORT,grid,details,para,bullets
from domain import edges
from collections import Counter
from html import escape

AUTHORS={"10.3390/nano13172448":"Wei-You Hsu 외","10.3390/ma17133245":"Tsan-Feng Lu 외","10.3390/ma14102486":"Wu Yue 외",
         "10.3390/ma9060430":"Pay Ying Chia 외","10.1038/s41598-022-16957-y":"Jia-Juen Ong 외","10.3390/nano11071630":"Chia-Hung Lee 외"}


def votes(y,x,z):
    roi=y[z-1:z+2,x-1:x+2]
    assert roi.size==9
    most,n=Counter(map(int,roi.ravel())).most_common(1)[0]
    return int(y[z,x]),most if n>=5 else 0


def outcome(x,z):
    if not x or not z:return "unknown"
    return "same" if x==z else "different"


def read_points():
    old=held.point_inputs(get(BOOK/"sources.json"),get(BOOK/"contacts.json"))
    fresh=held.current_points()
    m=get(OUT/"hold/lock.json")
    assert len(old)==6 and len(fresh)==10 and not set(old)&set(fresh)
    for name,group,rows in (("history","probe",old),("main","external",{k:fresh[k]for k in m["local_primary"]}),
                          ("zoom","external",{k:fresh[k]for k in m["local_zoom"]})):
        for field,items in rows.items():
            yield name,group,field,items


def assemble():
    _,token=locked()
    proof=get(held.ROOT37/"assessed.json")
    assert proof["token"]==token
    with (REPORT/"0.4.37-contacts.csv").open(encoding="utf-8-sig",newline="")as f:csv_data=list(csv.DictReader(f))
    lookup={(row["name"],row["key"],row["id"]):row for row in csv_data}
    assert len(lookup)==len(csv_data)==406*len(METHODS)
    raw={group:dict(held.sources(group))for group in ("probe","external")}
    history=get(BOOK/"sources.json")["fields"]
    extra=held.meta()
    fields={}
    pairs=[]
    kinds=defaultdict(Counter)
    for name,group,k,items in read_points():
        spec=history[k]if name=="history"else extra[k]
        source=raw[group][k]["raw"]
        assert digest(source.tobytes())==spec["pixels"]
        fields[k]=dict(raw=png(source),doi=spec["doi"],maps={},height=source.shape[0],width=source.shape[1])
        points=[dict(group=name,key=k,ref=p["category"],id=p["id"],pt=p["xyxy"],models={})for p in items]
        kinds[name].update(v["ref"]for v in points)
        for t in METHODS:
            y=held.by_id(group,t,k)[0]["labels"]
            assert y.shape==source.shape
            fields[k]["maps"][t]=png(edges(y).astype("u1")*255)
            for p in points:
                u,v,w,b=p["pt"]
                i,a=votes(y,u,v);j,c=votes(y,w,b)
                q=lookup.pop((t,k,p["id"]))
                assert q["category"]==p["ref"] and q["center"]==outcome(i,j) and q["majority"]==outcome(a,c)
                p["models"][t]=[i,j,a,c]
        pairs.extend(points)
    assert not lookup and len(fields)==16 and len(pairs)==406
    assert Counter(p["group"]for p in pairs)=={"history":201,"main":168,"zoom":37}
    expected={}
    for t in METHODS:
        expected[t]={k:proof["results"][t]["scores"][k]for k in ("main","history","zoom")}
    return dict(models={t:NAMES_REAL[t] for t in METHODS},fields=fields,pairs=pairs,expected=expected)


def create():
    data=assemble()
    html=read(STATIC/"frame.html")
    mast=html[html.index("<header>"):html.index("<main")].replace("@@VERSION@@","0.4.37  /  두 점 판정")
    mast=mast.replace("수치 비교","오류 개수").replace("사진 비교","점쌍 보기")
    text=read(STATIC/"pair.html").replace("@@MAST@@",mast)
    desc=bullets("밝은 원 두 개는 추론 전에 고른 위치입니다. 두 지점의 양수 번호가 같으면 연결, 다르면 분리로 셉니다. 0이 하나라도 있으면 미판정입니다. 번호는 한 모델의 한 시야 안에서만 의미가 있습니다.",
        "주 기준은 두 점의 중심입니다. 보조 기준은 각 3×3 구역에서 5화소 이상을 가진 번호입니다. 다수 번호가 없으면 0으로 처리합니다.",
        "분리해야 할 곳을 합치면 과병합, 같은 구역을 갈라 놓으면 과분할입니다. 약한 선은 분리 대상 안의 일부입니다. 내부 띠는 둘로 나눠도 정오를 확정하지 않습니다. 미판정 열은 띠를 제외합니다.",
        "기존 2편은 201쌍, 추가 4편은 8구역 168쌍입니다. 추가 자료 중 2구역 37쌍은 같은 시료의 확대나 중복 가능성이 있어 분리했습니다. 그림 한 장의 점쌍을 독립 표본으로 세지 않았습니다.",
        "관계 판독은 결정립 전체의 실제 번호를 보장하지 않습니다. 흐린 경계와 접합부에 대한 숙련자 재판독이 필요합니다. 숫자는 각 시야의 처음과 끝에서 바뀔 수 있습니다.")
    credits=grid(["저자","DOI","사용 조건"],[[n,k,"CC BY 4.0"]for k,n in AUTHORS.items()])
    assert set(AUTHORS)=={v["doi"]for v in data["fields"].values()}
    method=desc+details("공개 사진 출처",credits+para("원본에서 회색조 구역을 자르고 점과 예측 경계를 겹쳤습니다. 이용 조건은 https://creativecommons.org/licenses/by/4.0/ 에서 확인할 수 있습니다."))
    code=read(STATIC/"pair.js")
    text=text.replace("@@STYLE@@",read(STATIC/"frame.css")).replace("@@METHOD@@",method).replace("@@SCRIPT@@",code)
    assert text.count("@@")==2
    text=text.replace("@@DATA@@",json.dumps(data,ensure_ascii=False,separators=(",",":")).replace("<","\\u003c"))
    dest=REPORT/"0.4.37-pairs.html"
    dest.write_text(text,encoding="utf8",newline="\n")
    meta=dict(token=sha(LOCK),path=dest.as_posix(),sha=sha(dest),size=dest.stat().st_size,pairs=len(data["pairs"]),
              fields=len(data["fields"]),models=len(data["models"]),votes=406*12*2)
    put(D/"0.4.37-pairs-view.json",meta)
    print(meta,flush=True)


def check():
    old=get(OLD/"probes/contacts.json")["results"]
    q=0
    for name,group,k,points in read_points():
        if name!="history":continue
        for t in ("r3","cu32","cu33"):
            with np.load(OLD/"probes"/(t+"-"+k+".npz"),allow_pickle=False)as z:y=z["labels"]
            r={p["id"]:p for p in old[t]["rows"]}
            for p in points:
                u,v,w,b=p["xyxy"]
                i,a=votes(y,u,v);j,c=votes(y,w,b)
                rec=r[p["id"]]
                assert outcome(i,j)==rec["center"] and outcome(a,c)==rec["majority"]
                q+=2
    assert q==1206
    print("Reconstructed center and neighborhood results",q)


if __name__=="__main__":
    if "--check"in sys.argv:check()
    else:create()
