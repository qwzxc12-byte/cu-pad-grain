// Compile only the study's local notes. The resulting pages work without Node or an HTTP server.
'use strict';
const fs=require('node:fs'),path=require('node:path'),assert=require('node:assert/strict');
const {marked}=require('marked');
const root=process.cwd(),study=path.resolve('research/cu-study'),report=path.resolve('target/cu-study/reports');
const home=path.join(report,'guide'),scratch=path.resolve('target/cu-study/v37'),probe=process.argv.includes('--probe');
const plain=k=>fs.readFileSync(k,'utf8');
const escape=s=>s.replaceAll('&','&amp;').replaceAll('<','&lt;').replaceAll('>','&gt;').replaceAll('"','&quot;');
const rel=s=>path.relative(root,s).replaceAll('\\','/');
const entries=new Map(),ids=new Set(),problems=[];
const trail={'':'연구 개요','v34':'0.4.34 · 모델 구조','v35':'0.4.35 · 학습 방법','v36':'0.4.36 · 결정립 측정',
 'v37':'0.4.37 · 최종 시험','blind':'보조 판독','paired':'검출기 차이','local':'오프라인 활용','legacy':'이전 검증'};
const style=plain(path.join(study,'offline/frame.css'))+'\n'+plain(path.join(study,'offline/notes.css'));
function add(p,folder,stem){
 const file=path.resolve(p),markdown=plain(file);
 const title=(markdown.match(/^#\s+(.+?)\s*$/m)||[])[1]||stem;
 const id=[folder||'intro',stem.toLowerCase()].join('-');
 assert.match(id,/^[a-z0-9.-]+$/);assert(!ids.has(id));ids.add(id);
 entries.set(file,{title,folder,group:trail[folder],id,path:id+'.html',markdown});
}
for(const folder of Object.keys(trail)){
 if(folder==='legacy')continue;
 const at=path.join(study,folder);
 for(const f of fs.readdirSync(at).sort()){
   if(!f.endsWith('.md')||f==='HANDOFF.md')continue;
   add(path.join(at,f),folder,path.basename(f,'.md'));
 }
}
for(const [p,id]of Object.entries({'docs/0.4.33-검증-결과.md':'results33','research/cu-0.4.33/README.md':'replay33',
 'tools/label192/GUIDE.md':'guide192','docs/공개-구리-자료.md':'public','docs/데이터-분할과-ECD.md':'split'}))add(p,'legacy',id);
const unescape=s=>s.replace(/&amp;/g,'&').replace(/&#39;/g,"'").replace(/&quot;/g,'"');
const strip=s=>s.replace(/<[^>]*>/g,'');
const refs=new Set();
function labels(src,d){
 let doc=marked.parse(d.markdown,{gfm:true,async:false});
 doc=doc.replace(/<a href="([^"]*)"(?: title="[^"]*")?>([\s\S]*?)<\/a>/g,(all,href,name)=>{
  let raw=decodeURI(unescape(href));
  if(/^https?:\/\//.test(raw)){
   refs.add(raw);return '<a href="'+escape(raw)+'" rel="noopener noreferrer" target="_blank" class="outbound">'+name+'</a>';
  }
  if(raw.startsWith('#'))return all;
  const actual=path.resolve(path.dirname(src),raw.split('#')[0]);
  if(entries.has(actual))return '<a href="'+entries.get(actual).path+'">'+name+'</a>';
  if(path.dirname(actual)===report&&/\.(csv|html)$/.test(actual)){
    if(!fs.existsSync(actual)&&path.basename(actual)!=="index.html")problems.push([rel(src),rel(actual)]);
    return '<a href="../'+path.basename(actual)+'">'+name+'</a>';
  }
  if(src.startsWith(study+path.sep)&&!fs.existsSync(actual))problems.push([rel(src),raw]);
  assert(actual.startsWith(root+path.sep),actual);
  return name+' <small class="source">('+escape(rel(actual))+')</small>';
 });
 const headings=[];
 doc=doc.replace(/<h2>(.*?)<\/h2>/g,(_,val)=>{
  const name='section-'+(headings.length+1);
  headings.push('<a href="#'+name+'">'+strip(val)+'</a>');
  return '<h2 id="'+name+'">'+val+'</h2>';
 });
 doc=doc.replaceAll('<table>','<div class="scroll" role="region" tabindex="0" aria-label="비교표 가로 이동"><table>')
   .replaceAll('</table>','</table></div>').replaceAll('<th>','<th scope="col">').replaceAll('<pre>','<pre tabindex="0">');
 if(!doc.includes('<h1>'))doc='<h1>'+escape(d.title)+'</h1>'+doc;
 assert(!/<(?:script|img|link|iframe|object|video|input|form|embed)\b|\son\w+=/i.test(doc),rel(src));
 const toc=headings.length>1?'<details class="toc"><summary>이 문서의 목차</summary><div>'+headings.join('')+'</div></details>':'';
 const pageTitle=d.title.replace(/[*_\x60]/g,'');
 doc=doc.replace('</h1>','</h1>'+toc);
 return '<!doctype html><html lang="ko"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">'+
    '<meta http-equiv="x-dns-prefetch-control" content="off"><meta name="referrer" content="no-referrer">'+
    '<meta http-equiv="Content-Security-Policy" content="default-src \'none\'; style-src \'unsafe-inline\'; connect-src \'none\'; form-action \'none\'; base-uri \'none\'">'+
    '<title>'+escape(pageTitle)+' · Cu Grain</title><style>'+style+'</style></head>'+
    '<body class="reader"><a href="#document" class="skip">문서 바로가기</a><header><div class="width mast">'+
    '<a class="brand" href="../index.html">Cu Grain</a><span>'+escape(d.group)+'</span>'+
    '<nav aria-label="보고서 탐색"><a href="../index.html#read">보고서 목록</a><a href="../0.4.37.html#compare">사진 비교</a></nav></div></header>'+
    '<main id="document" class="width"><p class="kicker">'+escape(d.group)+'</p><article>'+doc+'</article>'+
    '<footer><a href="../index.html">처음으로</a><a href="#document">맨 위로 ↑</a></footer></main></body></html>';
}
const rendered=[];
for(const [src,d]of entries){
 const html=labels(src,d);
 rendered.push({title:d.title,source:rel(src),id:d.id,url:'guide/'+d.path,group:d.group,folder:d.folder,html});
}
if(!probe){
 assert.equal(problems.length,0,JSON.stringify(problems));fs.mkdirSync(home,{recursive:true});
 for(const z of rendered)fs.writeFileSync(path.join(report,z.url),z.html);
 fs.writeFileSync(path.join(scratch,'pages.json'),JSON.stringify(rendered.map(({html,...info})=>info),null,2));
}
console.log('pages',rendered.length,'public links',refs.size,'unresolved',problems.slice(0,6));
