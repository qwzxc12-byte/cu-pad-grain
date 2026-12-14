(()=>{
'use strict';
const $=id=>document.getElementById(id);
const data=JSON.parse($('dataset').textContent);
const text=(tag,txt,parent,cls)=>{
  const elem=document.createElement(tag);
  if(txt!==null)elem.textContent=txt;
  if(cls)elem.className=cls;
  if(parent)parent.appendChild(elem);
  return elem;
};
const fmt=(v,n=2)=>v==null?'—':v.toLocaleString('ko-KR',{minimumFractionDigits:n,maximumFractionDigits:n});
const add=(id,k,label)=>$(id).add(new Option(label,k));
for(const [k,m] of Object.entries(data.metrics))add('metric',k,m.label);
function chart(){
  const key=$('metric').value,m=data.metrics[key],prec=m.digits??2;
  const rows=data.scores.map(r=>({...r,value:r.values[key]?.[0]??null,sd:r.values[key]?.[1]??null}));
  if(m.sorted!==false)rows.sort((a,b)=>(a.value==null)-(b.value==null)||(m.lower?1:-1)*(a.value-b.value));
  const max=m.max||Math.max(.1,...rows.map(r=>r.value||0))*1.1,part=v=>Math.max(0,Math.min(100,(v||0)/max*100));
  const el=$('bars');
  el.replaceChildren();
  const axis=text('div',null,el,'axis');
  text('span',data.axis||'모델',axis);
  const ticks=text('div',null,axis);
  for(let i=0;i<5;i++)text('span',fmt(max*i/4,Number.isInteger(max*i/4)?0:(max<5?2:1)),ticks);
  text('span',m.unit,axis);
  for(const r of rows){
    const bar=text('div',null,el,'bar '+(r.mark==='target'?'isTarget':r.mark==='base'?'isBase':''));
    text('span',r.label,bar);
    const track=text('div',null,bar,'track');track.setAttribute('aria-hidden','true');
    if(r.value!=null){
      text('i',null,track).style.width=part(r.value)+'%';
      if(r.sd!=null&&r.sd>0){
        const left=part(r.value-r.sd),right=part(r.value+r.sd),err=text('em',null,track);
        err.style.left=left+'%';err.style.width=(right-left)+'%';
      }
    }
    const b=text('b',fmt(r.value,prec),bar);
    if(r.sd!=null)text('small','± '+fmt(r.sd,prec),b);
  }
  $('legendNote').textContent=m.note;
}
$('metric').addEventListener('change',chart);
chart();
const colors={
  hit:[19,240,191],miss:[255,166,50],extra:[255,74,132],weak:[255,216,80],truth:[90,226,255],
  merge:[181,136,255],split:[255,110,63],tiny:[255,133,241],uncertain:[159,183,255],absent:[240,66,100]
};
const keyNames={hit:'일치',miss:'누락',extra:'과검출',weak:'약경계',truth:'정답 경계',merge:'과병합',split:'과분할',tiny:'초소형 누락',uncertain:'불확실',absent:'미판정'};
const layers={errors:'전체 경계 오류',edges:'모델이 그린 경계',miss:'놓친 경계',extra:'잘못 그은 경계',weak:'약경계만',merge:'과병합 구역',split:'과분할 구역',tiny:'초소형 누락',uncertain:'예측 불일치',valid:'검수 범위'};
const layerKeys={errors:['hit','miss','extra'],edges:['hit'],miss:['miss'],extra:['extra'],weak:['weak','miss'],merge:['merge'],split:['split'],tiny:['tiny'],uncertain:['uncertain'],valid:[]};
const makeLegend=()=>{
  const legend=$('legend'),layer=$('layer').value;
  legend.replaceChildren();
  const keys=[...new Set(['truth','weak',...layerKeys[layer]])];
  for(const k of keys){
    const swatch=text('span',null,legend);
    const b=text('b',null,swatch);
    b.style.backgroundColor='rgb('+colors[k].join(',')+')';
    swatch.append(document.createTextNode(k==='hit'&&layer==='edges'?'예측선':keyNames[k]));
  }
};
const names=data.items.map(x=>x.name);
if(!names.length)throw Error('No comparisons');
names.forEach((s,i)=>add('sample',String(i),s));
let index=0,position={x:.5,y:.5},factor=1,drag=null,cursor=null,panels=[],ticket=0,base=null;
let frame=0;
const inc=()=>{if(!frame)frame=requestAnimationFrame(()=>{frame=0;panels.forEach(draw);});};
const clamp=(x,lo,hi)=>Math.max(lo,Math.min(hi,x));
const setZoom=n=>{
  factor=clamp(Math.round(2*n)/2,1,8);
  $('zoom').value=String(factor);$('ratio').textContent=factor+'×';inc();
};
function reset(){position={x:.5,y:.5};cursor=null;setZoom(1)}
function move(x,y){position={x:clamp(position.x+x,0,1),y:clamp(position.y+y,0,1)};inc()}
function draw(panel){
  if(!panel.image)return;
  const c=panel.canvas,ctx=c.getContext('2d');
  const dpr=Math.min(2,window.devicePixelRatio||1);
  const width=Math.round(c.clientWidth*dpr),height=Math.round(c.clientHeight*dpr);
  if(!width||!height)return;
  if(c.width!==width||c.height!==height){c.width=width;c.height=height}
  const w=panel.image.width,h=panel.image.height;
  const scale=Math.min(width/w,height/h)*factor;
  const dx=Math.round(width/2-position.x*w*scale),dy=Math.round(height/2-position.y*h*scale);
  panel.view={dx,dy,scale,w,h,dpr};
  ctx.fillStyle='#091014';ctx.fillRect(0,0,width,height);
  ctx.imageSmoothingEnabled=scale<1;
  ctx.drawImage(panel.image,dx,dy,w*scale,h*scale);
  if(panel.tinyPoints?.length && $('layer').value==='tiny' && scale<6*dpr){
    ctx.save();
    for(const [u,v] of panel.tinyPoints){
      const x=dx+(u+.5)*scale,y=dy+(v+.5)*scale;
      ctx.beginPath();ctx.arc(x,y,5*dpr,0,Math.PI*2);
      ctx.lineWidth=3*dpr;ctx.strokeStyle='#121021db';ctx.stroke();
      ctx.lineWidth=1.6*dpr;ctx.strokeStyle='rgb('+colors.tiny.join(',')+')';ctx.stroke();
    }
    ctx.restore();
  }
  if(cursor&&cursor.x>=0&&cursor.y>=0&&cursor.x<w&&cursor.y<h){
    const x=Math.round(dx+(cursor.x+.5)*scale)+.5,y=Math.round(dy+(cursor.y+.5)*scale)+.5;
    ctx.beginPath();
    for(let n of [-1,1]){
      ctx.moveTo(x+n*5*dpr,y);ctx.lineTo(x+n*13*dpr,y);
      ctx.moveTo(x,y+n*5*dpr);ctx.lineTo(x,y+n*13*dpr);
    }
    ctx.lineWidth=3*dpr;ctx.strokeStyle='#000a';ctx.stroke();ctx.lineWidth=dpr;ctx.strokeStyle='#fff';ctx.stroke();
  }
}
function bind(c,panel){
  c.addEventListener('pointerdown',e=>{
    if(e.button!==0||!panel.view)return;
    c.setPointerCapture(e.pointerId);c.focus({preventScroll:true});drag={id:e.pointerId,x:e.clientX,y:e.clientY};cursor=null;
  });
  c.addEventListener('pointermove',e=>{
    if(!panel.view)return;
    const {dx,dy,scale,w,h,dpr}=panel.view;
    if(drag&&drag.id===e.pointerId){
      move((drag.x-e.clientX)*dpr/(w*scale),(drag.y-e.clientY)*dpr/(h*scale));
      drag.x=e.clientX;drag.y=e.clientY;
    }else if(!drag){
      const rect=c.getBoundingClientRect();
      cursor={x:Math.floor(((e.clientX-rect.left)*dpr-dx)/scale),y:Math.floor(((e.clientY-rect.top)*dpr-dy)/scale)};
      inc();
    }
  });
  c.addEventListener('pointerleave',()=>{cursor=null;inc()});
  for(const t of ['pointerup','pointercancel','lostpointercapture'])c.addEventListener(t,()=>{drag=null});
  c.addEventListener('keydown',e=>{
    const step=(e.shiftKey ? .2 : .055)/factor;
    const ops={ArrowLeft:()=>move(-step,0),ArrowRight:()=>move(step,0),ArrowUp:()=>move(0,-step),ArrowDown:()=>move(0,step),
      '+':()=>setZoom(factor+.5),'=':()=>setZoom(factor+.5),'-':()=>setZoom(factor-.5),Home:reset};
    if(Object.prototype.hasOwnProperty.call(ops,e.key)){
      e.preventDefault();cursor=null;ops[e.key]();
    }
  });
  c.addEventListener('wheel',e=>{
    if(!e.shiftKey)return;
    e.preventDefault();setZoom(factor+(e.deltaY<0 ? .5 : -.5));
  },{passive:false});
}
const pixels=async encoded=>{
  const img=new Image();img.src='data:image/png;base64,'+encoded;
  await img.decode();
  const c=document.createElement('canvas');c.width=img.width;c.height=img.height;
  const ctx=c.getContext('2d',{willReadFrequently:true});ctx.drawImage(img,0,0);
  const rgba=ctx.getImageData(0,0,img.width,img.height).data;
  const a=new Uint8Array(img.width*img.height);
  for(let i=0;i<a.length;i++)a[i]=rgba[i*4];
  return {w:c.width,h:c.height,a};
};
function tint(panel){
  const {w,h,a}=base,layer=$('layer').value,truth=panels[1].mask;
  const c=panel.image||document.createElement('canvas');
  c.width=w;c.height=h;
  const ctx=c.getContext('2d'),out=ctx.createImageData(w,h);
  for(let i=0;i<a.length;i++){
    const value=panel.mask?.[i]||0,state=value&7;
    const invalid=!truth[i]&&panel.type!=='raw';
    const g=invalid?a[i]*.22:a[i],ref=truth[i],field=panel.type==='model';
    let hit=null,fade=1;
    if(panel.type==='truth'){
      if(ref===3)hit='weak';else if(ref===2&&layer!=='weak')hit='truth';
    }else if(field&&!invalid){
      if(layer==='errors')hit=state===2?'hit':state===3?'miss':state===4?'extra':null;
      if(layer==='edges'&&(state===2||state===4))hit='hit';
      if(layer==='miss'&&state===3)hit='miss';
      if(layer==='extra'&&state===4)hit='extra';
      if(layer==='weak'&&ref===3)hit=state===3?'miss':'weak';
      if(layer==='merge'&&(value&8))hit='merge';
      if(layer==='split'&&(value&16))hit='split';
      if(layer==='tiny'&&(value&32))hit='tiny';
      if(layer==='uncertain'&&(value&64))hit='uncertain';
      if(hit&&['merge','split','tiny','uncertain'].includes(hit))fade=.66;
    }
    if(field&&layer==='uncertain'&&!panel.uncertain)hit=null;
    const rgb=hit?colors[hit]:null;
    for(let j=0;j<3;j++)out.data[i*4+j]=rgb?rgb[j]*fade+g*(1-fade):g;
    out.data[i*4+3]=255;
  }
  ctx.putImageData(out,0,0);panel.image=c;
  const noData=panel.type==='model'&&layer==='uncertain'&&!panel.uncertain;
  panel.scoreNode.textContent=noData?'불확실성 미측정':panel.score;
  draw(panel);
}
function paint(){
  if(!base||!panels.length)return;
  makeLegend();panels.forEach(tint);
}
async function select(i){
  const key=++ticket;index=(i+data.items.length)%data.items.length;
  const item=data.items[index],grid=$('grid');
  grid.setAttribute('aria-busy','true');$('sample').value=String(index);
  const previous=$('layer').value;
  $('layer').replaceChildren();
  for(const [k,v] of Object.entries(layers)){
    if(['merge','split','tiny'].includes(k)&&!item.hasIds)continue;
    if(k==='uncertain'&&!item.panels.some(p=>p.uncertain))continue;
    add('layer',k,v);
  }
  if(Array.from($('layer').options).some(o=>o.value===previous))$('layer').value=previous;
  const docs=[{type:'raw',name:'원본',score:item.shape},{type:'truth',...item.truth},...item.panels.map(p=>({type:'model',...p}))];
  const decoded=await Promise.all([pixels(item.raw),...docs.slice(1).map(p=>pixels(p.map))]);
  if(key!==ticket)return;
  const raw=decoded[0];
  if(decoded.some(r=>r.w!==raw.w||r.h!==raw.h))throw Error('Map shape differs');
  base=raw;panels=[];grid.replaceChildren();drag=null;reset();
  $('position').textContent=(index+1)+' / '+names.length;
  $('caption').textContent=item.detail;
  $('source').textContent=item.note;
  for(let j=0;j<docs.length;j++){
    const p=docs[j];
    const fig=text('figure',null,grid,p.selected?'selected':'');
    const cap=text('figcaption',p.name,fig);
    const scoreNode=text('span',p.score,cap);
    const canvas=text('canvas',null,fig);canvas.tabIndex=0;
    canvas.setAttribute('aria-label',p.name+' · '+item.name+' · 방향키로 이동, 더하기와 빼기로 확대 축소');
    const panel={...p,canvas,scoreNode,mask:j?decoded[j].a:null};
    panels.push(panel);bind(canvas,panel);
  }
  paint();grid.setAttribute('aria-busy','false');
}
function open(i){select(i).catch(e=>{$('caption').textContent='자료를 읽지 못했습니다. '+e.message;$('grid').setAttribute('aria-busy','false');throw e})}
$('prev').onclick=()=>open(index-1);$('next').onclick=()=>open(index+1);
$('sample').onchange=e=>open(Number(e.target.value));$('layer').onchange=paint;
$('zoom').oninput=e=>setZoom(Number(e.target.value));$('in').onclick=()=>setZoom(factor+.5);
$('out').onclick=()=>setZoom(factor-.5);$('reset').onclick=reset;
window.addEventListener('resize',inc);
new ResizeObserver(inc).observe($('grid'));
open(0);
})();
