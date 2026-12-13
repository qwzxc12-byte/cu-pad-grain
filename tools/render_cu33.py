"""Generate a self-contained, script-only local report from locked v33 predictions."""
from pathlib import Path
from html import escape
import json
import base64
import io
import sys

import numpy as np
from PIL import Image
from scipy import ndimage

sys.path.insert(0,str(Path(__file__).resolve().parent))
from report_cu33 import read, LABELS, OUT, MODELS, PRIMARY, fields
from grain_nn import read_gray, label_boundaries, labeled_region, optional_mask
from train_cu_links import digest


def png(a):
    f=io.BytesIO()
    Image.fromarray(a.astype(np.uint8)).save(f,"PNG")
    return base64.b64encode(f.getvalue()).decode()


def maps(truth,weak,valid,edges):
    yy,xx=np.ogrid[-2:3,-2:3]
    def expand(x):
        return ndimage.binary_dilation(x,structure=xx**2+yy**2<=4)
    truth=truth & valid
    masks=[np.where(truth,np.where(weak,3,2),valid)]
    near=expand(truth)
    for edge in edges:
        p=edge&valid
        masks.append(np.where(p,np.where(near,2,4),np.where(truth&~expand(p),3,valid)))
    return masks


def panel_data(raw,masks,crop,names,marks):
    return dict(raw=png(raw[crop]),panels=[
        dict(name=name,score=mark,map=png(mask[crop])) for mask,name,mark in zip(masks,names,marks,strict=True)])


def real_items(available,labels):
    orig,fs=fields("test")
    items=[]
    names=["검수 경계",*[labels[k] for k in available]]
    for i,f in enumerate(fs):
        raw=read_gray(orig.ROOT/"fields"/f["key"]/"input/image.pgm")
        edges,marks=[],[""]
        for k,(folder,result) in available.items():
            row=result["fields"][i]
            if f["key"]!=row["key"]:
                raise ValueError("Field order changed")
            with np.load(folder/(f["key"]+".npz"),allow_pickle=False) as z:
                edges.append(label_boundaries(z["labels"]))
            marks.append(f'시야 F1 {100*row["f1"]:.2f}')
        masks=maps(f["truth"],f["weak"],f["valid"],edges)
        for j,t in enumerate(f["tiles"]):
            x,y,w,h=t["xywh"]
            crop=np.s_[y:y+h,x:x+w]
            rec=panel_data(raw,masks,crop,names,marks)
            items.append(dict(**rec,name=f'논문 사진 {i+1:02d} · 타일 {j+1} · {f["key"]}',
                   note=f'{f["doi"]} · 시야 내 위치 ({x}, {y}) · {w} × {h} px',
                   detail="수치는 같은 시야의 모든 검수 타일을 합친 경계 F1입니다. 논문별 평균과 다릅니다. 검수 경계는 영상에서 판독한 선입니다. 개별 결정립 번호는 없습니다."))
    return items


def synthetic_items(key,available,labels,anchor,base="cu32"):
    items=[]
    rows=available[anchor][1]["rows"]
    group=available[base][1]["rows"]
    diff=np.array([r["metrics"]["final_f1"]-s["metrics"]["final_f1"] for r,s in zip(rows,group,strict=True)])
    seq = list(np.argsort(diff))
    for i,caption in [(seq[0],"가장 큰 하락"),(seq[len(seq)//2],"변화 중앙 사례"),(seq[-1],"가장 큰 상승")]:
        row=rows[i]
        source=OUT/key/row["id"]
        raw=read_gray(source/"image.pgm")
        roi,valid,truth=labeled_region(dict(path=source,id=row["id"]))
        weak=optional_mask(source/"weak.pgm",raw.shape)
        edges,marks,names=[],[""],["생성 정답"]
        for k,(folder,result) in available.items():
            m=result["rows"][i]
            if row["id"]!=m["id"]:
                raise ValueError("Die order changed")
            with np.load(folder/(row["id"]+".npz"),allow_pickle=False) as z:
                edges.append(label_boundaries(z["labels"]))
            names.append(labels[k])
            marks.append(f'Die F1 {100*m["metrics"]["final_f1"]:.2f}')
        masks=maps(label_boundaries(truth),weak,valid,edges)
        title="기존 합성" if key=="original" else "신규 합성"
        items.append(dict(**panel_data(raw,masks,np.s_[:,:],names,marks),
                      name=title+" · "+caption+" · "+row["id"],
                      note=f'{title} · {" / ".join(row["case"])} · {labels[anchor]} 대 {labels[base]} 차이 {100*diff[i]:+.2f}점',
                      detail="모델 고정 후 108개 시야를 두 모델의 경계 F1 변화 순으로 정렬해 처음, 55번째, 마지막을 골랐습니다."))
    return items


def table(headers,rows,highlight=None):
    heads="".join("<th scope=col>"+escape(str(s))+"</th>" for s in headers)
    body=""
    for row in rows:
        cls=' class="focus"' if row[0]==highlight else ''
        cells="".join("<td>"+escape(str(s))+"</td>" for s in row[1:])
        body+=f'<tr{cls}><th scope="row">{escape(str(row[0]))}</th>{cells}</tr>'
    return ('<div class="scroll" tabindex="0" role="region" aria-label="비교표, 가로 이동 가능"><table><thead><tr>'
             +heads+'</tr></thead><tbody>'+body+'</tbody></table></div>')


def pt(value):
    return "미측정" if value is None else f"{100*value:.2f}"


def change(item):
    d=item["delta"]*100
    a,b=np.array(item["interval"])*100
    return f"{d:+.2f}점 (95% 구간 {a:+.2f} ~ {b:+.2f})"


def html(dest,title,version,lead,results,synthetic,methods,items):
    page=Path(__file__).with_name("cu_compare_page.html").read_text("utf8")
    values=dict(TITLE=escape(title),VERSION=escape(version),LEAD=escape(lead),
                RESULTS=results,SYNTH=synthetic,METHODS=methods,
                DATA=json.dumps(dict(items=items),ensure_ascii=False,separators=(',',':'),allow_nan=False)
                         .replace("<",r"\u003c"))
    for k,v in values.items():
        page=page.replace("__"+k+"__",v)
    dest.write_text(page,encoding="utf8")


def main():
    d=read(OUT/"summary.json")
    real=d["real"]
    klist=["r3","cu31","cu32","photo","cu33"]
    main=real["measures"]["f1"]["cu33"]
    lead=f'공개 논문 7편의 경계 F1은 {pt(main["value"])}점입니다. 0.4.32 대비 {change(main["differences"]["cu32"])}입니다. 개발 자료와 시험 자료를 구분했습니다.'
    results='<h2>공개 구리 사진 14개 시야</h2>'
    results+=table(["모델","경계 F1","정밀도 %","재현율 %","약경계 재현율 %","일대일 F1"],
        [[LABELS[k],*[pt(real["measures"][m][k]["value"]) for m in ["f1","precision","recall","weak_recall"]],
          pt(real["models"][k]["field_unique_f1"])] for k in klist],LABELS["cu33"])
    results+='<p class="note">경계 F1은 2 px 이내 일치를 100점으로 환산했습니다. 같은 논문의 검수 수를 합친 뒤 논문별로 균등 평균했습니다. 일대일 F1은 시야별 평균입니다.</p>'
    results+='<details><summary>논문별 경계 F1 보기</summary>'+table(["DOI",*[LABELS[k] for k in klist]],
        [[doi,*[pt(real["models"][k]["papers"][doi]["f1"]) for k in klist]] for doi in real["doi"]])+'</details>'
    results+='<h2>별도 논문 2편의 점쌍 판정</h2>'
    def show(z):
        return f'{z["errors"]} / {z["n"]} (미판정 {z["unknown"]})'
    results+=table(["모델","같은 영역 분할 오류","다른 영역 병합 오류","그중 약경계 병합 오류"],
        [[LABELS[k],*[show(entry["center"][cat]) for cat in ("same","different","weak")]]
        for k,entry in d["probes"]["results"].items()],LABELS["cu33"])
    results+='<p class="note">점쌍 양 끝의 결정립 번호를 비교했습니다. 전체 영역의 개수나 입경 측정 정확도와 구분합니다.</p>'
    items=real_items({k:(OUT/"test"/k,real["models"][k]) for k in klist},LABELS)
    synth=""
    for kind,heading in [("original","기존"),("second","신규")]:
        metrics=d[kind]["measures"]
        synth+=f'<h2>{heading} 합성 시야 108장</h2>'
        synth+=table(["모델","F1 2 px","F1 1 px","약경계 %","결정립 F1","소형 %","병합/100","분할/100","개수 오차 %","중앙 ECD 오차 %"],
          [[LABELS[k],*[pt(metrics[m][k]["value"]) for m in ("final_f1","final_f1_1px","final_weak_recall",
             "instance_f1_50","small","merge_excess","split_excess","count_error","size_error")]]
             for k in PRIMARY],LABELS["cu33"])
        synth+=f'<p class="note">경계 F1의 0.4.32 대비 변화는 {change(metrics["final_f1"]["cu33"]["differences"]["cu32"])}입니다.</p>'
        items.extend(synthetic_items(kind,{k:(OUT/kind/k,read(OUT/kind/k/"result.json")) for k in PRIMARY},LABELS,"cu33"))
    methods='<h2>무엇을 확인했나</h2><p>시험 전 정한 0.4.33 모델은 실제 사진 14개 시야 모두에서 현미경 모델을 사용했습니다. F1 90점 초과 목표에 미달했습니다. 시험 사진은 이전 버전과의 회귀 비교용입니다. 같은 데이터를 반복 사용했으므로 독립적인 현장 성능을 의미하지 않습니다.</p><p>실제 사진은 논문, 합성은 Die 단위로 같은 표본을 10,000회 쌍체 재표집하고 2.5, 97.5 백분위수를 표시했습니다. 검수 100개당 병합·분할은 초과 개수입니다. 작은 결정립은 검증 D10 미만입니다. ECD는 유효 면적에서 얻은 등가원 직경입니다.</p>'
    methods+=f'<p>최종 파일 <strong>cu-grain-0.4.33-final.pt</strong><br>SHA-256 <code>{digest(MODELS["cu33"])}</code></p>'
    html(OUT/"RESULTS.html","Cu 결정립 경계 검증","0.4.33",lead,results,synth,methods,items)


if __name__=="__main__":
    main()
