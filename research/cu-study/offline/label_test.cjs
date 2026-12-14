const {chromium}=require('playwright');
const fs=require('node:fs'),path=require('node:path'),crypto=require('node:crypto'),assert=require('node:assert/strict');
const url=require('node:url').pathToFileURL(path.resolve(process.argv[2])).href,dir=process.argv[3];
(async()=>{
 const b=await chromium.launch({channel:'chrome',headless:true,args:['--disable-background-networking','--disable-gpu']});
 const p=await b.newPage({viewport:{width:1360,height:861},offline:true,serviceWorkers:'block'});
 const requests=[],errors=[];
 try{
   await p.route('**/*',r=>{const u=r.request().url();if(u===url||u.startsWith('data:'))return r.continue();requests.push(u);return r.abort()});
   p.on('pageerror',e=>errors.push(e.message));await p.goto(url);
   await p.waitForSelector('#summary tbody tr');
   const meta=await p.evaluate(()=>{
    const $=id=>document.getElementById(id),d=JSON.parse($('dataset').textContent);
    let cells=0,charts=0;
    const set=(id,v)=>{$(id).value=v;$(id).dispatchEvent(new Event('change'))};
    for(const k of Object.keys(d.arch))for(const q of ['dev','test'])for(const f of Object.keys(d.keys)){
       set('arch',k);set('datasetSelect',q);set('metric',f);
       for(const r of d.ratios){
         $('b'+r).click();
         if($('b'+r).getAttribute('aria-pressed')!=='true')throw Error('button');
         const list=d.rows.filter(row=>row.arch===k&&row.pct===r),lines=$('summary').querySelectorAll('tbody tr');
         if(lines.length!==3||list.length!==3)throw Error('data');
         list.forEach((row,i)=>{
           const z=row.stats[f],sd=q==='dev'?z.devSD:z.sd;
           if(lines[i].cells[1].textContent!==z[q].toFixed(2)+' ± '+sd.toFixed(2))throw Error('score');
           if((lines[i].cells[4].textContent==='충족')!==row.dev||(lines[i].cells[5].textContent==='충족')!==row.test)throw Error('limit');
           if(!$('slice').textContent.includes(row.count+' / 136타일'))throw Error('size');
           const v=$('guard').querySelectorAll('tbody tr')[i];
           if((v.cells[5].textContent==='충족')!==row.both)throw Error('joint');
           cells++;
         });
       }
       const ticks=[...$('chart').querySelectorAll('svg text')].filter(n=>!n.textContent.includes('%'));
       const a=Number(ticks[0].textContent),y0=Number(ticks[0].getAttribute('y'))-4;
       const scale=(y0-Number(ticks[1].getAttribute('y'))+4)/(Number(ticks[1].textContent)-a);
       const paths=[...$('chart').querySelectorAll('polyline')];
       if(paths.length!==3)throw Error('missing curve');
       for(const [i,line]of paths.entries()){
         const rows=d.rows.filter(row=>row.arch===k&&row.mode===Object.keys(d.methods)[i]);
         for(let j=0;j<5;j++){
            const y=line.points.getItem(j).y;
            if(Math.abs(y0-(rows[j].stats[f][q]-a)*scale-y)>.0001)throw Error('chart differs');
         }
       }
       charts++;
    }
    return {cells,charts,rows:d.rows.length}
   });
   assert.equal(meta.cells,300);assert.equal(meta.charts,20);
   await p.locator('#chart [role=button]').nth(1).press('Enter');assert.equal(await p.getAttribute('#b25','aria-pressed'),'true');
   await p.locator('#chart [role=button]').nth(3).click();assert.equal(await p.getAttribute('#b75','aria-pressed'),'true');
   await p.locator('details').evaluateAll(v=>v.forEach(e=>e.open=true));
   for(const width of [1400,1040,768,521,414,390,320]){
     await p.setViewportSize({width,height:817});
     await p.evaluate(()=>new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(()=>r(true)))));
     const q=await p.evaluate(()=>({spill:document.documentElement.scrollWidth-innerWidth,
       narrow:[...document.querySelectorAll('table tr>:first-child')].some(v=>v.clientWidth>0&&v.clientWidth<93)}));
     assert.ok(q.spill<=1&&!q.narrow,JSON.stringify([q,width]));
   }
   assert.deepEqual(requests,[]);assert.deepEqual(errors,[]);
   const s={...meta,requests,errors,offline:true,sha256:crypto.createHash('sha256').update(fs.readFileSync(process.argv[2])).digest('hex')};
   fs.mkdirSync(dir,{recursive:true});fs.writeFileSync(path.join(dir,'browser.json'),JSON.stringify(s,null,2));console.log(s);
 }finally{await b.close()}
})().catch(e=>{console.error(e);process.exitCode=1});
