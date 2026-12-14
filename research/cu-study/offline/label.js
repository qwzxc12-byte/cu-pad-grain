(()=>{
'use strict';
const $=i=>document.getElementById(i),d=JSON.parse($('dataset').textContent);
const methods=Object.keys(d.methods),fmt=n=>n.toFixed(2),sign=n=>(n>=0?'+':'')+fmt(n);
const colors={teacher:'#3b62a2',supervised:'#a54b22',ssl:'#007366'};
const shades={teacher:'■',supervised:'●',ssl:'◆'};
const el=(tag,parent,content,cls)=>{
 const e=document.createElement(tag);
 if(content!==undefined)e.textContent=content;
 if(cls)e.className=cls;
 parent.appendChild(e);
 return e;
};
function opt(name,values){for(const [id,s]of Object.entries(values))$(name).add(new Option(s,id))}
opt('arch',d.arch);opt('metric',d.keys);
let n=25;
const selected=(mode,pct=n)=>d.rows.find(q=>q.pct===pct&&q.mode===mode&&q.arch===$('arch').value);
const metric=()=>$('metric').value,phase=()=>$('datasetSelect').value;
const unit=key=>['f1','unique'].includes(key)?'점':'%';
const pass=v=>[v?'충족':'미달',v?'pass':'fail'];
function fill(place,head,rows){
 const out=$(place);out.replaceChildren();
 const table=el('table',out),top=el('tr',el('thead',table)),body=el('tbody',table);
 for(const t of head)el('th',top,t).scope='col';
 for(const cells of rows){
   const record=el('tr',body);
   for(const [i,obj]of cells.entries()){
      let [v,cls,warn]=Array.isArray(obj)?obj:[obj];
      const box=el(i?'td':'th',record,v,cls);
      if(!i)box.scope='row';
      if(warn)box.style.textDecoration='underline 2px';
   }
 }
}
const gap=r=>sign(r[0])+' ['+sign(r[1])+', '+sign(r[2])+']';
function selectRatio(pct){n=pct;update();$('b'+pct).focus({preventScroll:true})}
for(const x of d.ratios){
 const btn=el('button',$('amount'),x+'%');
 btn.id='b'+x;btn.type='button';btn.setAttribute('aria-controls','summary');
 el('small',btn,selected('supervised',x).count+'타일');btn.onclick=()=>selectRatio(x);
}
for(const t of methods)el('span',$('indicators'),shades[t]+' '+d.methods[t]).style.color=colors[t];
function update(){
 const cur=selected('supervised'),a=$('arch').value;
 const key=metric(),p=phase(),dev=p==='dev';
 for(const pct of d.ratios)$('b'+pct).setAttribute('aria-pressed',String(n===pct));
 const all=methods.map(t=>selected(t)),selectedData=all.map(r=>r.stats[key][p]);
 const msg=cur.count+' / 136타일 · 훈련 논문 '+cur.papers+'편 · '+cur.fields+'시야 · 원본 라벨 '+(136-cur.count)+'타일을 가렸습니다.';
 $('slice').textContent=msg;
 const axisName=d.keys[key]+' ('+unit(key)+')';
 $('axis').textContent=d.arch[a]+' · '+(dev?'검증 자료 2편의 4시야':'회귀 자료 7편의 14시야')+' · 세로축은 '+axisName+', 가로축은 사용한 라벨 비율입니다.';
 const avg=r=>fmt(r.stats[key][p])+' ± '+fmt(r.stats[key][dev?'devSD':'sd']);
 const delta=(u,v)=>sign(u.stats[key][p]-v.stats[key][p]);
 const base=selected('supervised',100);
 fill('summary',['방법',axisName,'동일량 지도 대비','전체 지도 대비','개발 유지','회귀 유지'],
   all.map(r=>[d.methods[r.mode],avg(r),delta(r,cur),delta(r,base),pass(r.dev),pass(r.test)]));
 const lower=all.filter(r=>r.both).map(r=>d.methods[r.mode]);
 $('conditions').textContent=(lower.length?'두 자료에서 모두 유지한 방법은 '+lower.join(', ')+'입니다.':'두 자료에서 모두 유지한 방법은 없습니다.')+
  ' 전체 지도학습보다 경계 F1과 일대일 F1은 1점 이내, 정밀도와 약경계 재현율은 2%p 이내까지 하락을 허용했습니다.';
 const check=Object.keys(d.limits);
 fill('guard',['방법','경계 F1 [95%]','정밀도 %p','약경계 %p','일대일 F1','두 자료 모두'],
   all.map(r=>[d.methods[r.mode],...check.map(k=>{
     const v=r.differences[k],warn=v < -d.limits[k];
     return [k==='f1'?gap(r.entire):sign(v),warn?'fail':'',warn];
   }),pass(r.both)]));
 fill('full',['구조','방식','라벨 %','타일','개발 '+axisName,'회귀 '+axisName,'같은 양 지도 대비 F1 [95%]','유지'],
   d.rows.map(r=>[d.arch[r.arch],d.methods[r.mode],r.pct,r.count,fmt(r.stats[key].dev),fmt(r.stats[key].test),gap(r.same),pass(r.both)]));
 plot();
}
function plot(){
 const mount=$('chart'),w=Math.max(250,mount.clientWidth),h=w>640?330:310;
 const left=w<500?32:44,right=w-22,top=26,bottom=h-46,width=right-left;
 const k=metric(),p=phase();
 const ys=methods.flatMap(m=>d.ratios.map(x=>selected(m,x).stats[k][p]));
 const low=Math.max(0,Math.floor((Math.min(...ys)-3)/5)*5);
 const high=Math.min(100,Math.ceil((Math.max(...ys)+3)/5)*5),dy=(high-low)>30?10:5;
 const y=v=>bottom-(v-low)*(bottom-top)/(high-low),x=v=>left+(v-10)*width/90;
 const svg=(tag,p,attrs={},text)=>{
  const node=document.createElementNS('http://www.w3.org/2000/svg',tag);
  for(const [key,val]of Object.entries(attrs))node.setAttribute(key,String(val));
  if(text!=null)node.textContent=text;p.appendChild(node);return node;
 };
 mount.replaceChildren();
 const s=svg('svg',mount,{viewBox:'0 0 '+w+' '+h,role:'group','aria-label':$('axis').textContent});
 const txt=(a,b,t,opts={})=>svg('text',s,{x:a,y:b,'font-size':w<500?12:14,fill:'#40565d','text-anchor':'middle',...opts},t);
 for(let v=low;v<=high;v+=dy){
    svg('line',s,{x1:left,y1:y(v),x2:right,y2:y(v),stroke:'#cfdad7'});
    txt(left-9,y(v)+4,v,{'text-anchor':'end'});
 }
 svg('rect',s,{x:x(n)-Math.min(width*.055,37),y:top-9,width:Math.min(width*.11,74),height:bottom-top+17,fill:'#006c6014',rx:4});
 for(const v of d.ratios){
    svg('line',s,{x1:x(v),y1:top,x2:x(v),y2:bottom,stroke:v===n?'#407a74':'#dbe2e1','stroke-dasharray':'3 4'});
    txt(x(v),bottom+27,v+'%',v===n?{'font-weight':750,fill:'#00594f'}:{});
 }
 for(const m of methods){
   const points=d.ratios.map(v=>[x(v),y(selected(m,v).stats[k][p])]);
   const color=colors[m];
   const line=svg('polyline',s,{points:points.map(pt=>pt.join(',')).join(' '),fill:'none',stroke:color,'stroke-width':2.6,
        'stroke-linejoin':'round','stroke-linecap':'round'});
   if(m==='teacher')line.setAttribute('stroke-dasharray','7 4');
   for(const [i,[a,b]]of points.entries()){
     const props={fill:'white',stroke:color,'stroke-width':2.4};
     const r=d.ratios[i]===n?5.7:4.1;
     if(m==='supervised')svg('circle',s,{cx:a,cy:b,r,...props});
     else svg('rect',s,{x:a-r,y:b-r,width:2*r,height:2*r,transform:m==='ssl'?'rotate(45 '+a+' '+b+')':'',...props});
   }
 }
 for(const [i,v]of d.ratios.entries()){
    const a=i?(x(d.ratios[i-1])+x(v))/2:left-9,b=i<4?(x(d.ratios[i+1])+x(v))/2:right+10;
    const msg=v+'% · '+methods.map(t=>d.methods[t]+' '+fmt(selected(t,v).stats[k][p])).join(' · ');
    const g=svg('g',s,{'aria-label':msg,role:'button',tabindex:0,'aria-pressed':String(v===n)});
    svg('title',g,{},msg);
    svg('rect',g,{x:a,y:top-7,width:b-a,height:bottom-top+40,rx:4,fill:'transparent',cursor:'pointer'});
    g.addEventListener('click',()=>selectRatio(v));
    g.onkeydown=e=>{if(e.key==='Enter'||e.key===' '){e.preventDefault();selectRatio(v)}};
 }
}
for(const i of ['arch','metric','datasetSelect'])$(i).onchange=update;
window.addEventListener('resize',plot);
update();
})();
