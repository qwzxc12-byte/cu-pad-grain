"""Offline label-efficiency charts and aligned first-seed field views."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from viewer import *
from v35.analysis import *
from predict import dev_fields
from score import rule

PALETTE={"supervised":"#3b5660","teacher":"#ab4a21","ssl":"#006c64"}


def lines(data,arch,metric,key):
    r=[x for x in data["rows"] if x["arch"]==arch]
    def x(pct):return 58+4.85*pct
    def y(v):return 243-2.12*v
    parts=[f'<svg role="img" aria-label="{arch_name(arch)} {metric} 선 그래프" viewBox="0 0 590 333" width="100%" style="display:block;max-width:660px;background:#fff;border:1px solid #dde3e0" xmlns="http://www.w3.org/2000/svg">',
        f'<text x="18" y="27" fill="#10272d" font-weight="700" font-size="17">{arch_name(arch)} · {metric}</text>']
    for v in [0,20,40,60,80,100]:
        if v==100:continue
        parts+=[f'<path d="M54 {y(v)}H556" stroke="#d5e0de" stroke-width="1"/>',
                f'<text x="44" y="{y(v)+5}" text-anchor="end" fill="#506063" font-size="14">{v}</text>']
    for n in BUDGETS:
        parts.append(f'<text x="{x(n)}" y="266" text-anchor="middle" fill="#34494c" font-size="15">{n}%</text>')
    for j,m in enumerate(LEARN):
        points=[(x(a["pct"]),y(a["full"]["mean"][key]*100),a["pct"],pct(a["full"]["mean"][key])) for a in r if a["mode"]==m]
        assert [z[2] for z in points]==list(BUDGETS)
        c=PALETTE[m]
        style=("","8 4","3 3")[j]
        stroke=f'stroke="{c}" stroke-width="2.4" stroke-linecap="round"'+(f' stroke-dasharray="{style}"' if j else "")
        parts.append('<polyline points="'+" ".join(f"{u:.2f},{v:.2f}"for u,v,_,_ in points)+f'" fill="none" {stroke}/>')
        for u,v,count,val in points:
            shape=(f'circle cx="{u:.2f}" cy="{v:.2f}" r="4.2"' if j==0 else
                   f'rect x="{u-4:.2f}" y="{v-4:.2f}" width="8" height="8"' if j==1 else
                   f'polygon points="{u},{v-5} {u-5},{v+4} {u+5},{v+4}"')
            parts.append(f'<g><title>{LABEL[m]} · {count}% · {val}</title><{shape} fill="{c}" stroke="#fff" stroke-width="1.1"/></g>')
        start=[40,188,373][j]
        parts.append(f'<path d="M{start} 302h39" {stroke}/><text x="{start+47}" y="307" font-size="15" fill="#203537">{LABEL[m]}</text>')
    parts.append('</svg>')
    return "".join(parts)


def plots(data,label,key):
    s="".join(lines(data,a,label,key) for a in CORE)
    return '<div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,440px),1fr));gap:12px;margin-top:12px">'+s+'</div>'


def photos(doc):
    fs=dev_fields()
    names=[(ident(a,m),"DS" if a=="ds" else "Hybrid",LABEL[m],"100%")for a in CORE for m in LEARN]
    names+=[(ident("hybrid",m,25),"Hybrid",LABEL[m],"25%") for m in LEARN]
    base=get(OLD/"tune/cu33/result.json")
    total=[]
    for j,f in enumerate(fs):
        key=f["key"]
        group=[]
        for k,t in enumerate(f["tiles"]):
            x,y,w,h=t["xywh"]
            data=raw_item(f,t["xywh"],f"검증 시야 {j+1} · 타일 {k+1:02d} / {len(f['tiles'])}",
                f"{f['doi']} · ({x}, {y})", "첫 번째 훈련 시드의 결과입니다. DS는 DS U-Net, 교사는 Mean Teacher입니다. 전체 학습 비율을 각 모델 이름에 표시합니다.")
            group.append((data,t["xywh"]))
        for item in [None,*names]:
            if item is None:
                folder=OLD/"tune/cu33"
                label="0.4.33 · 기존 경로"
                r=base["fields"][j]
            else:
                tag,short,method,pctlabel=item
                ident1=doc["groups"][tag]["ids"][0]
                folder=F/ident1
                r=get(folder/"summary.json")["results"]["primary"]["fields"][j]
                label=f"{short} · {method.replace('Mean Teacher','교사').replace('Cu 복원 후 지도','복원 후 지도')} {pctlabel}"
            assert r["key"]==key
            with np.load(folder/(key+".npz"),allow_pickle=False) as z:
                labels=z["labels"]
                uncertain=(z["sd"]>=.12) if "sd" in z.files else None
            c=rule.counts(edges(labels),f["truth"],f["valid"],f["weak"],f["core"])
            assert c.tolist()==r["counts"]
            mask=panel_map(f,labels,uncertain=uncertain)
            for entry,cut in group:
                append_panel(entry,cut,label,"F1 "+pct(r["f1"]),mask,focus=item is None,uncertainty=uncertain is not None)
        total.extend(d for d,_ in group)
    return total


def main():
    doc,fields,decision=load()
    data=compare(doc,fields)
    assert data==get(D/"comparison.json")["budgets"]
    metrics={}
    for p in [25,10,50,75,100]:
        for key,desc,suffix in [("f1","F1","점"),("weak_recall","약경계 재현율","%"),("precision","정밀도","%")]:
            metrics[str(p)+key]=metric(f"라벨 {p}% · {desc}",suffix+" ± 표준편차",
                f"훈련 {len(SUPPORT[str(DRAW)][str(p)]['indices'])}타일 · 3시드 평균과 표본 표준편차입니다. 같은 시야·같은 검수 범위로 비교했습니다.")
    series=[]
    for a,m in product(CORE,LEARN):
        vals={}
        for r in data["rows"]:
            if r["arch"]!=a or r["mode"]!=m:continue
            for key in ("f1","weak_recall","precision"):
                vals[str(r["pct"])+key]=[100*r["full"][v][key] for v in ("mean","sd")]
        series.append(dict(label=("DS" if a=="ds" else "Hybrid")+" · "+LABEL[m],
                       mark="base" if m=="supervised" else "target" if m=="ssl" else "",values=vals))
    lead=primary25(data)[0].replace("점이다.","점입니다.")
    details1=details("라벨 수에 따른 F1과 약경계 재현율",
        para("가로축은 훈련에서 정답을 제공한 타일의 목표 비율입니다. 같은 논문의 타일은 함께 배정했습니다.")+
        plots(data,"경계 F1","f1")+plots(data,"약경계 재현율 (%)","weak_recall"),True)
    details2=details("라벨 수와 실제 검증 수치",
        grid(["구조","학습법","분량","타일","논문","시야","타일 F1","시야 F1","정밀도","약경계","일대일","동일량 대비","전체 지도 대비","두 기준"],tables_label(data)))
    full=fields["groups"][ident("hybrid","supervised")]["primary"]["mean"]["f1"]
    info=render(REPORT/"0.4.35.html",dict(metrics=metrics,scores=series,items=photos(doc)),version="0.4.35  /  학습 방법",
        scope="학습량 비교 · 실제 사진 23편 · 지도 타일 최대 136개",title="라벨 수와 학습 방법에 따른 차이",
        lead=lead,focus="Hybrid 전체 지도 기준",value=pct(full)+"점",base="검증 4시야 · 경계 F1 · 3회 평균",
        charthead="같은 라벨 수로 비교한 학습법",chartnote="검증 문턱을 그대로 적용한 전체 시야입니다. 아래에서 다른 라벨 비율과 지표를 고를 수 있습니다.",
        details=details1+details2,choice="공개 사진의 검증 타일 24개를 모두 실었습니다. 0.4.33은 기존 제품 경로이고 나머지는 동일 유역분할입니다.",
        method=bullets("원본 2편 4시야의 공개 검증 자료로 측정했습니다. 7편 회귀 시험이나 회사 시료의 정확도로 해석할 수 없습니다.",
          "각 방법에 똑같은 수의 지도 손실 갱신을 사용합니다. 반지도 방법은 추가 미표시 영상을 쓰고 복원 사전학습에는 별도의 시간이 듭니다. 학습량은 실제 원본 수나 검수 시간과 비례하지 않습니다.",
          "초록 계열 막대는 Cu 사진을 미리 복원한 뒤 감독 신호로 훈련한 조건입니다. 주황색은 지도 대조군입니다. 회전 방향의 예측 표준편차가 0.12 이상인 화소는 해당 측정이 있는 패널에서만 표시합니다.",
          "공개 원본을 잘라 회색조로 표시하고 정답과 각 방법의 예측을 겹쳤습니다. 원문은 Huang 외 및 Lee 외의 CC BY 4.0 공개 논문이며 해당 DOI는 사진마다 표시됩니다."))
    put(D/"view.json",info)
    print(info,flush=True)


if __name__=="__main__":main()
