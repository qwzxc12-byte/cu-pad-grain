(()=>{
'use strict';
const $=id=>document.getElementById(id),data=JSON.parse($('dataset').textContent);
const model=$('model'),grid=$('grid'),W=1024,H=704;
const clear=v=>v.replaceChildren(),clamp=(x,a,b)=>Math.min(b,Math.max(a,x));
const append=(parent,tag,text,cls)=>{const e=document.createElement(tag);if(text!=null)e.textContent=text;if(cls)e.className=cls;parent.appendChild(e);return e};
for(const [k,v]of Object.entries(data.models))model.add(new Option(v,k));
const format=(x,n=0)=>x.toLocaleString('ko-KR',{minimumFractionDigits:n,maximumFractionDigits:n});
let key=0,scale=1,cx=.5,cy=.5,drawQueued=false,tiles=[],drag=null;
const names={pieces:'개',edge:'%',largest:'%',empty:'%'};
function chart(){
 const m=$('metric').value,scope=model.value,place=$('chart');clear(place);
 const v=data.pictures.map(x=>x.models[scope][m]);
 const max=m==='pieces'?Math.max(4,Math.ceil(Math.max(...v)/4)*4):100;
 $('current').textContent=data.models[scope]+' · '+$('metric').selectedOptions[0].textContent;
 const header=append(place,'div',null,'camera axis');
 append(header,'span','검출기');
 const ticks=append(header,'div',null,'ticks');for(let i=0;i<5;i++)append(ticks,'span',format(max*i/4));
 append(header,'span',names[m]);append(header,'span','분할 경로');
 data.pictures.forEach((p,i)=>{
    const row=append(place,'div',null,'camera');
    append(row,'span',p.label);
    const bar=append(append(row,'div',null,'track'),'i',null,i===3||i===4?'top':'');
    bar.style.width=(v[i]/max*100)+'%';
    append(row,'b',format(v[i],m==='pieces'?0:3));
    append(row,'span',p.models[scope].path);
 });
 $('axis').textContent='아래 세 검출기와 평균은 녹색, 위 두 검출기는 주황색입니다. '+(m==='pieces'?'축 범위는 모델에 따라 바뀝니다.':'표시 범위는 0부터 100%까지입니다.');
}
async function channel(v){
 const img=new Image();img.src='data:image/png;base64,'+v;await img.decode();
 if(img.width!==W||img.height!==H)throw Error('shape');
 const c=document.createElement('canvas');c.width=W;c.height=H;
 const ctx=c.getContext('2d',{willReadFrequently:true});ctx.drawImage(img,0,0);
 const p=ctx.getImageData(0,0,W,H).data,a=new Uint8Array(W*H);
 for(let i=0;i<a.length;i++)a[i]=p[4*i];
 return a;
}
function extent(raw){
 const counts=new Uint32Array(256);for(const v of raw)counts[v]++;
 let low=0,high=255,n=0,m=0;
 while(low<254&&n+counts[low]<=raw.length*.01)n+=counts[low++];
 while(high>0&&m+counts[high]<=raw.length*.01)m+=counts[high--];
 return low<high?[low,high]:[0,255];
}
const base=Promise.all(data.pictures.map(async p=>{const a=await channel(p.image);return {raw:a,span:extent(a)}}));
function refresh(){
 if(drawQueued)return;drawQueued=true;
 requestAnimationFrame(()=>{
   for(const view of tiles){
      const ctx=view.el.getContext('2d');
      ctx.imageSmoothingEnabled=scale<2;
      ctx.drawImage(view.buffer,(.5-cx*scale)*W,(.5-cy*scale)*H,W*scale,H*scale);
   }
   drawQueued=false;
 });
}
function zoom(f){
 scale=clamp(f,1,12);
 cx=clamp(cx,.5/scale,1-.5/scale);cy=clamp(cy,.5/scale,1-.5/scale);
 $('zoom').value=String(scale);$('ratio').value=scale+'×';refresh();
}
function shift(x,y){cx+=x/scale;cy+=y/scale;zoom(scale)}
function paint(){
 for(const t of tiles){
  const a=t.raw,flags=t.edge,ctx=t.buffer.getContext('2d'),src=ctx.createImageData(W,H);
  const image=src.data,overlay=$('edge').checked,[lo,hi]=$('range').checked?t.span:[0,255];
  const ratio=255/(hi-lo);
  for(let i=0;i<a.length;i++){
   const x=i*4,val=(a[i]-lo)*ratio;
   if(overlay&&flags[i]){image[x]=41;image[x+1]=237;image[x+2]=185}
   else image[x]=image[x+1]=image[x+2]=val;
   image[x+3]=255;
  }
  ctx.putImageData(src,0,0);
 }
 refresh();
}
function bind(v){
 v.onpointerdown=e=>{v.setPointerCapture(e.pointerId);drag=[e.clientX,e.clientY];v.focus({preventScroll:true})};
 v.onpointermove=e=>{if(!drag)return;const b=v.getBoundingClientRect();shift((drag[0]-e.clientX)/b.width,(drag[1]-e.clientY)/b.height);drag=[e.clientX,e.clientY]};
 v.onlostpointercapture=v.onpointerup=v.onpointercancel=()=>drag=null;
 v.onkeydown=e=>{
  const moves={ArrowLeft:[-.07,0],ArrowRight:[.07,0],ArrowUp:[0,-.07],ArrowDown:[0,.07]};
  if(Object.hasOwn(moves,e.key))shift(...moves[e.key]);
  else if(e.key==='Home')zoom(1);
  else if(e.key==='+'||e.key==='=')zoom(scale+.5);
  else if(e.key==='-')zoom(scale-.5);else return;
  e.preventDefault();
 };
}
async function update(){
 const frame=++key,t=model.value;
 grid.setAttribute('aria-busy','true');chart();
 const imgs=await base,crit=await Promise.all(data.pictures.map(p=>channel(data.rasters[p.models[t].map])));
 if(frame!==key)return;
 clear(grid);tiles=[];drag=null;
 for(const [i,p]of data.pictures.entries()){
    const z=p.models[t],box=append(grid,'figure'),head=append(box,'figcaption',p.label);
    append(head,'span',format(z.pieces)+'개 · '+z.path);
    const c=append(box,'canvas');c.width=W;c.height=H;c.tabIndex=0;
    c.setAttribute('aria-label',p.label+' · '+data.models[t]+' · 방향키로 이동, +/− 확대·축소');bind(c);
    append(box,'p','선 '+format(z.edge,3)+'%　가장 큰 구역 '+format(z.largest,2)+'%');
    const cache=document.createElement('canvas');cache.width=W;cache.height=H;
    tiles.push({...imgs[i],edge:crit[i],el:c,buffer:cache});
 }
 paint();requestAnimationFrame(()=>{if(key===frame)grid.setAttribute('aria-busy','false')});
}
model.onchange=update;$('metric').onchange=chart;
$('edge').onchange=$('range').onchange=paint;
$('zoom').oninput=()=>zoom(Number($('zoom').value));$('reset').onclick=()=>zoom(1);
$('out').onclick=()=>zoom(scale-.5);$('in').onclick=()=>zoom(scale+.5);
update();
})();
