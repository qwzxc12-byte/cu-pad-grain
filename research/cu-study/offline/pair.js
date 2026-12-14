(()=>{
'use strict';
const $=id=>document.getElementById(id);
const d=JSON.parse($('dataset').textContent), names=d.models;
const el=(tag,p,txt,cls)=>{const e=document.createElement(tag);if(txt!=null)e.textContent=txt;if(cls)e.className=cls;if(p)p.append(e);return e};
const clamp=(x,a,b)=>Math.max(a,Math.min(b,x));
const reference={strong:'뚜렷한 분리',clear:'뚜렷한 분리',weak:'약한 분리',band:'내부 띠 · 정오 미확정',same:'같은 구역'};
const label={same:'같은 번호',different:'다른 번호',unknown:'미판정',merge:'과병합',split:'과분할',correct:'일치',band:'참고'};
const select=$('methodPick'),canvas=$('grid');
let source=[],items=[],cur,swatch={},cards=[],cx=0,cy=0,initialX=0,initialY=0,scale=1,basis=0.7,rev=0;
const tested='v36',base='cu33';
for(const [id,n]of Object.entries(names))select.add(new Option(n,id));
select.value=tested;
function vote(p,t){
 const j=$('mode').value==='center'?0:2;
 const [u,v]=p.models[t].slice(j,j+2);
 const kind=!u||!v?'unknown':u===v?'same':'different';
 const expected=p.ref==='same'?'same':'different';
 const status=kind==='unknown'?'unknown':p.ref==='band'?'band':kind===expected?'correct':kind==='same'?'merge':'split';
 return {u,v,kind,status};
}
const shown=v=>v.status==='correct'||v.status==='band'?label[v.kind]:label[v.status];
function keep(p){
 const ref=vote(p,base),r=vote(p,select.value);
 switch($('filter').value){
 case 'all':return true;
 case 'merge':case 'split':return r.status===$('filter').value;
 case 'weak':case 'band':return p.ref===$('filter').value;
 case 'unresolved':return r.kind==='unknown';
 case 'win':return r.status==='correct'&&ref.status!=='correct';
 case 'loss':return r.status!=='correct'&&ref.status==='correct';
 default:throw Error('filter');
 }
}
function summarize(t){
 const group=$('group').value,mode=$('mode').value;
 const exp=d.expected[t][group][mode],r=source.map(p=>({...vote(p,t),ref:p.ref}));
 const cells=[];
 for(const key of ['different','weak','same','band']){
   const rows=r.filter(v=>key==='different'?['strong','clear','weak'].includes(v.ref):key===v.ref);
   const k=key==='same'?'same':'different';
   const n=rows.length,good=rows.filter(v=>v.kind===k).length,empty=rows.filter(v=>v.kind==='unknown').length;
   const q=exp[key];
   if((n&&!q)||(q&&(n!==q.n||good!==q.correct||empty!==q.unknown||q.errors!==n-good-empty)))throw Error('Mismatched votes in '+key);
   cells.push([key==='band'?good:n-good-empty,n]);
 }
 const local=r.filter(v=>v.ref!=='band');
 cells.splice(3,0,[local.filter(v=>v.kind==='unknown').length,local.length]);
 return cells;
}
function score(){
 source=d.pairs.filter(p=>p.group===$('group').value);
 const holder=$('totals');holder.replaceChildren();
 const sc=el('div',holder,null,'scroll');sc.tabIndex=0;
 sc.setAttribute('role','region');sc.setAttribute('aria-label','비교표 가로 이동');
 const table=el('table',sc),head=el('tr',el('thead',table)),body=el('tbody',table);
 for(const key of ['모델','과병합','약경계 병합','과분할','미판정','띠 분리'])el('th',head,key).scope='col';
 const front=['cu33','v36','v35','r3','cu32'];
 const order=[...front,...Object.keys(names).filter(k=>!front.includes(k))];
 for(const id of order){
   const tr=el('tr',body,null,id===select.value?'current':id===base?'anchor':'');
   tr.dataset.tag=id;
   const h=el('th',tr);h.scope='row';
   const b=el('button',h,names[id],'jump');
   b.setAttribute('aria-pressed',String(id===select.value));
   b.onclick=()=>{
    select.value=id;score();filter(true);$('compare').scrollIntoView();select.focus({preventScroll:true});
   };
   const values=summarize(id);
   for(let i=0;i<values.length;i++){
     const [a,n]=values[i],cell=el('td',tr,n?a+' / '+n:'—');
     if(n&&i<3)el('i',el('span',cell,null,'track')).style.width=100*a/n+'%';
   }
 }
 const [a,b,c,,e]=summarize(base);
 $('denom').textContent='분리해야 하는 '+a[1]+'쌍 중 '+b[1]+'쌍은 약한 선입니다. 같은 구역 '+c[1]+'쌍에서 과분할을 셉니다. '+(e[1]?'띠 '+e[1]+'쌍은 분리한 수만 보여 줍니다.':'이 묶음에는 띠 판정이 없습니다.');
}
function filter(keepLast=false){
 items=source.filter(keep);
 const list=$('sample'),p=cur;
 list.replaceChildren();
 for(const [i,a]of items.entries()){
   const value=vote(a,select.value);
   list.add(new Option(a.id+' · '+reference[a.ref]+' · '+shown(value),String(i)));
 }
 const same=keepLast&&p?items.indexOf(p):-1;
 if(same>=0)list.value=String(same);
 const empty=items.length===0;
 for(const id of ['sample','prev','next','zoom','in','out','reset'])$(id).disabled=empty;
 $('empty').hidden=!empty;
 if(empty){
   rev++;cur=null;cards=[];canvas.replaceChildren();canvas.setAttribute('aria-busy','false');
   for(const id of ['source','target','caption'])$(id).textContent='';
   $('position').textContent='0 / 0';return;
 }
 show();
}
function asset(uri){
 const a=new Image();a.src='data:image/png;base64,'+uri;
 return a.decode().then(()=>a);
}
async function picture(key,methods){
 const f=d.fields[key],a=await asset(f.raw),images={raw:a};
 await Promise.all(methods.filter(x=>x!=='raw').map(async id=>{
   const mark=await asset(f.maps[id]);
   const out=document.createElement('canvas');out.width=f.width;out.height=f.height;
   const g=out.getContext('2d');g.drawImage(mark,0,0);
   const flags=g.getImageData(0,0,f.width,f.height).data;
   g.drawImage(a,0,0);
   const photo=g.getImageData(0,0,f.width,f.height);
   for(let i=0;i<flags.length;i+=4){
    if(flags[i]){photo.data[i]=42;photo.data[i+1]=243;photo.data[i+2]=194}
   }
   g.putImageData(photo,0,0);images[id]=out;
 }));
 return images;
}
function reset(){
 if(!cur)return;
 const [a,b,c,h]=cur.pt;
 initialX=(a+c+1)/2;initialY=(b+h+1)/2;
 basis=Math.max(100,Math.abs(c-a)+54,(Math.abs(h-b)+36)*1.74);
 cx=initialX;cy=initialY;scale=1;$('zoom').value='1';paint();
}
function paint(){
 if(!cur||!cards.length)return;
 $('ratio').value=scale+'×';
 const [a,b,c,h]=cur.pt;
 for(const o of cards){
  const v=o.el,g=v.getContext('2d'),m=v.width*scale/basis;
  const dx=v.width/2-cx*m,dy=v.height/2-cy*m;
  g.fillStyle='#0c161a';g.fillRect(0,0,v.width,v.height);g.imageSmoothingEnabled=m<3;
  const pic=swatch[$('line').checked?o.id:'raw'];
  g.drawImage(pic,dx,dy,pic.width*m,pic.height*m);
  for(const [i,x,y]of [[1,a,b],[2,c,h]]){
    const xp=dx+(x+.5)*m,yp=dy+(y+.5)*m,rad=clamp(m*.75,9,16);
    const tone=i===1?'#ffcc58':'#fff8ec';
    g.beginPath();g.arc(xp,yp,rad,0,Math.PI*2);
    g.strokeStyle='#152329';g.lineWidth=7;g.stroke();
    g.strokeStyle=tone;g.lineWidth=3.8;g.stroke();
    g.beginPath();g.arc(xp,yp,1.75,0,Math.PI*2);g.fillStyle=tone;g.fill();
    const sign=(i===1?(a>c?1:-1):(c>=a?1:-1));
    const tx=xp+(rad+17)*sign,ty=yp;
    g.beginPath();g.arc(tx,ty,11,0,Math.PI*2);g.fillStyle='#12212a';g.fill();
    g.fillStyle=tone;g.font='bold 16px system-ui';g.textAlign='center';g.textBaseline='middle';g.fillText(String(i),tx,ty);
  }
 }
}
function zoom(z){scale=clamp(z,1,8);$('zoom').value=String(scale);paint()}
function pan(x,y){
 if(!cur)return;
 const f=d.fields[cur.key];
 cx=clamp(cx+x,0,f.width);cy=clamp(cy+y,0,f.height);
 paint();
}
function bind(v){
 let grab;
 v.onpointerdown=e=>{grab=[e.clientX,e.clientY];v.setPointerCapture(e.pointerId);v.focus({preventScroll:true})};
 v.onpointermove=e=>{
  if(!grab)return;
  const r=v.getBoundingClientRect();
  pan((grab[0]-e.clientX)*basis/(scale*r.width),(grab[1]-e.clientY)*basis/(scale*r.height)*(v.height/v.width));
  grab=[e.clientX,e.clientY];
 };
 v.onlostpointercapture=v.onpointercancel=v.onpointerup=()=>{grab=null};
 v.onkeydown=e=>{
  let amount=basis/scale/10;
  switch(e.key){
   case 'Home':reset();break;
   case '+':case '=':zoom(scale+.5);break;
   case '-':zoom(scale-.5);break;
   case 'ArrowLeft':pan(-amount,0);break;
   case 'ArrowRight':pan(amount,0);break;
   case 'ArrowUp':pan(0,-amount);break;
   case 'ArrowDown':pan(0,amount);break;
   default:return;
  }
  e.preventDefault();
 };
}
async function show(){
 if(!items.length)return;
 const i=Number($('sample').value),p=items[i],ticket=++rev;
 const others=['r3','cu32','cu33','v35','v36','V','hybrid'].filter(k=>k!==select.value);
 const methods=['raw',...others.slice(0,4),select.value];
 canvas.setAttribute('aria-busy','true');
 const imgs=await picture(p.key,methods);
 if(ticket!==rev)return;
 cur=p;swatch=imgs;cards=[];canvas.replaceChildren();
 const f=d.fields[p.key];
 $('position').textContent=(i+1)+' / '+items.length;
 $('source').textContent=f.doi+' · '+p.key+' · ('+p.pt[0]+', '+p.pt[1]+') → ('+p.pt[2]+', '+p.pt[3]+')';
 $('target').textContent='판독  '+reference[p.ref];
 for(const id of methods){
   const box=el('figure',canvas,null,id===select.value?'current':'');
   const cap=el('figcaption',box),name=id==='raw'?'원본':names[id];
   el('strong',cap,name);
   const result=id==='raw'?null:vote(p,id);
   if(result)el('span',cap,shown(result),result.status==='correct'?'ok':result.status==='unknown'?'unknown':result.status==='band'?'':'bad');
   else el('span',cap,'두 지점');
   const v=el('canvas',box);
   v.width=696;v.height=400;v.tabIndex=0;v.setAttribute('aria-label',name+' · 함께 이동 및 확대');bind(v);
   if(result){
      const tail=result.status==='correct'?' · 판독과 일치':result.status==='band'?' · 참고':'';
      el('div',box,'① '+result.u+'　② '+result.v+tail);
   }else el('div',box,'노란 원 ①　흰 원 ②');
   cards.push({el:v,id});
 }
 $('caption').textContent=names[select.value]+'에서 '+shown(vote(p,select.value))+' · '+$('mode').selectedOptions[0].textContent+' 기준';
 reset();canvas.setAttribute('aria-busy','false');
}
function nav(by){
 if(!items.length)return;
 $('sample').selectedIndex=($('sample').selectedIndex+by+items.length)%items.length;
 show();
}
$('prev').onclick=()=>nav(-1);$('next').onclick=()=>nav(1);$('sample').onchange=show;
$('line').onchange=paint;$('zoom').oninput=e=>zoom(Number(e.target.value));
$('in').onclick=()=>zoom(scale+.5);$('out').onclick=()=>zoom(scale-.5);$('reset').onclick=reset;
$('filter').onchange=()=>filter(true);
$('group').onchange=()=>{score();filter()};
$('mode').onchange=select.onchange=()=>{score();filter(true)};
score();filter();
})();
