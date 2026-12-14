(()=>{
'use strict';
const $=id=>document.getElementById(id);
const data=JSON.parse($('dataset').textContent),labels=data.metrics;
const el=(t,p,s,cls)=>{const e=document.createElement(t);if(s!=null)e.textContent=s;if(cls)e.className=cls;p.append(e);return e};
const fmt=x=>x.toFixed(2),signed=x=>(x>=0?'+':'')+fmt(x);
const screen=$('picture');
async function load(uri){
 const img=new Image();img.src='data:image/png;base64,'+uri;await img.decode();
 const c=document.createElement('canvas');c.width=img.width;c.height=img.height;
 const ctx=c.getContext('2d');ctx.drawImage(img,0,0);
 return {img:c,pixels:ctx.getImageData(0,0,c.width,c.height)}
}
async function compare(){
 const [source,q]=await Promise.all([load(data.hero.raw),load(data.hero.color)]);
 const W=source.img.width,H=source.img.height;
 if(q.img.width!==W||q.img.height!==H)throw Error('shape');
 const colors=[[0,0,0],null,[48,227,184],[255,173,70],[255,84,112]];
 const image=q.pixels.data,a=source.pixels.data;
 for(let i=0;i<image.length;i+=4){
   const n=image[i]&7;
   for(let j=0;j<3;j++)image[i+j]=n===0?a[i]*.22:n===1?a[i]:colors[n][j];
 }
 q.img.getContext('2d').putImageData(q.pixels,0,0);
 const range=$('reveal');
 function paint(){
   const ctx=screen.getContext('2d'),w=screen.width,h=screen.height,v=Number(range.value),f=w*v/100;
   ctx.imageSmoothingEnabled=false;
   ctx.drawImage(source.img,0,0,w,h);
   ctx.save();ctx.beginPath();ctx.rect(f,0,w-f,h);ctx.clip();ctx.drawImage(q.img,0,0,w,h);ctx.restore();
   $('edge').style.left=v+'%';
   range.setAttribute('aria-valuetext','원본 '+v+'%, 경계 표시 '+(100-v)+'%');
   screen.dataset.ready='1';
 }
 range.oninput=paint;
 const move=e=>{const r=range.getBoundingClientRect();range.value=String(Math.round(100*(e.clientX-r.left)/r.width));paint()};
 range.addEventListener('pointerdown',e=>{range.setPointerCapture(e.pointerId);move(e)});
 range.addEventListener('pointermove',e=>{if(range.hasPointerCapture(e.pointerId))move(e)});
 paint();
}
compare().catch(err=>{screen.dataset.ready='error';throw err});
let active='original';
for(const [id,n]of Object.entries(labels))$('metric').add(new Option(n.label,id));
function score(){
 const r=data.sets[active],k=$('metric').value,unit=labels[k].unit;
 for(const child of $('set').children)child.setAttribute('aria-pressed',String(child.dataset.scope===active));
 $('desc').textContent=r.source;
 const root=$('metricRows');root.replaceChildren();
 const top=el('div',root,null,'head');el('span',top,'비교 방법');
 const ticks=el('span',top);
 for(const n of [0,25,50,75,100])el('span',ticks,String(n));
 el('span',top,unit);el('span',top,'기존 대비');
 const maximum=Math.max(...Object.values(r.values).map(a=>a[k]));
 const base=r.values.cu33[k];
 for(const [id,v]of Object.entries(r.values)){
    const num=v[k],row=el('div',root,null,'score'+(id==='cu33'?' highlight':num===maximum?' best':''));
    row.dataset.id=id;
    el('span',row,data.names[id]);
    const mark=el('span',row,null,'length');mark.setAttribute('aria-hidden','true');
    el('i',mark).style.width=num+'%';
    el('b',row,fmt(num));
    el('span',row,id==='cu33'?'기준':signed(num-base),'diff');
 }
 $('rule').textContent=labels[k].note+' 차이는 0.4.33을 뺀 값이며, 반올림 전에 계산합니다. 단위는 '+(unit==='점'?'점':'%p')+'입니다.';
 $('interpret').textContent=r.title;
 const f=$('finding');f.replaceChildren();
 for(const s of r.notes)el('p',f,s);
 $('compare').href=r.link+'#compare';
}
for(const [tag,item]of Object.entries(data.sets)){
 const btn=el('button',$('set'),item.label);btn.type='button';btn.dataset.scope=tag;
 btn.setAttribute('aria-controls','metricRows');
 btn.onclick=()=>{active=tag;score()};
}
$('metric').onchange=score;score();
const groups=[...$('notes').querySelectorAll('details')],pick=$('sectionPick');
groups.forEach(g=>pick.add(new Option(g.dataset.label,g.dataset.group)));
const total=$('notes').querySelectorAll('li').length;
function find(){
 const query=$('find').value.trim().toLowerCase().normalize('NFC');
 let n=0;
 for(const group of groups){
   const ok=!pick.value||group.dataset.group===pick.value;
   let hits=0;
   for(const row of group.querySelectorAll('li')){
     const str=(row.textContent+' '+row.dataset.source).normalize('NFC').toLowerCase();
     row.hidden=!ok||!str.includes(query);
     if(!row.hidden)hits++;
   }
   group.hidden=!hits;n+=hits;
   group.open=hits>0&&(query.length>0||!!pick.value||group.dataset.group==='intro');
 }
 $('count').value=n+' / '+total+'개';
}
pick.onchange=find;$('find').oninput=find;
find();
})();
