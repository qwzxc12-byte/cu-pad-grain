const {chromium}=require('playwright');
const fs=require('node:fs'),path=require('node:path'),crypto=require('node:crypto'),assert=require('node:assert/strict');
const file=path.resolve(process.argv[2]),dest=path.resolve(process.argv[3]),url=require('node:url').pathToFileURL(file).href;
(async()=>{
 const b=await chromium.launch({channel:'chrome',headless:true,args:['--disable-background-networking','--disable-gpu']});
 try{
   const p=await b.newPage({viewport:{width:1400,height:942},serviceWorkers:'block',offline:true});
   const errors=[],requests=[];
   await p.route('**/*',r=>{
      const u=r.request().url();if(u===url||u.startsWith('data:'))return r.continue();
      requests.push(u);return r.abort()
   });
   p.on('pageerror',e=>errors.push(e.message));
   await p.goto(url);
   const ready=()=>p.waitForSelector('#grid[aria-busy="false"]',{state:'attached',timeout:8000});
   await ready();
   const layout=async()=>assert.ok(await p.evaluate(()=>document.documentElement.scrollWidth<=window.innerWidth+1));
   const hash=()=>p.locator('canvas').evaluateAll(list=>list.map(c=>{
     let a=c.getContext('2d').getImageData(0,0,c.width,c.height).data,h=0;
     for(let j=0;j<a.length;j+=16)h=(Math.imul(h,131)+a[j]+a[j+1]+a[j+2])>>>0;
     return h;
   }));
   let count=0,cells=0;
   for(const [group,n]of Object.entries({history:201,main:168,zoom:37})){
     await p.selectOption('#group',group);await ready();
     assert.equal(await p.locator('#sample option').count(),n);
     for(const mode of ['majority','center']){
       await p.selectOption('#mode',mode);await ready();
       const tests=await p.evaluate(({group,mode})=>{
         const d=JSON.parse(document.querySelector('#dataset').textContent),results=[];
         for(const row of document.querySelectorAll('tbody tr[data-tag]')){
           const q=d.expected[row.dataset.tag][group][mode];
           const listed=[...row.querySelectorAll('td')],expected=[[q.different.errors,q.different.n],[q.weak.errors,q.weak.n],[q.same.errors,q.same.n],
                    [q.same.unknown+q.different.unknown,q.same.n+q.different.n],[q.band?.correct||0,q.band?.n||0]];
           if(listed.length!==5)throw Error('missing values');
           for(const [i,v]of listed.entries()){
             const [a,n]=expected[i],t=v.textContent.trim();
             if(t!==(n?a+' / '+n:'—'))throw Error('numbers differ '+t);
             if(i<3&&n>0&&Math.abs(parseFloat(v.querySelector('i').style.width)-100*a/n)>.001)throw Error('length mismatch');
             results.push(t);
           }
         }
         return results.length;
       },{group,mode});
       assert.equal(tests,60);cells+=tests;
     }
     let m=await p.evaluate(async()=>{
       const el=id=>document.getElementById(id),list=el('sample');
       const db=JSON.parse(el('dataset').textContent),items=db.pairs.filter(p=>p.group===el('group').value);
       for(let i=0;i<items.length;i++){
          list.selectedIndex=i;await list.onchange();
          const nodes=el('grid').querySelectorAll('figure'),ref=items[i];
          if(nodes.length!==6||el('position').textContent!==(i+1)+' / '+items.length)throw Error('selection');
          for(const node of nodes){
             const title=node.querySelector('strong').textContent;
             if(title==='원본')continue;
             const tag=Object.keys(db.models).find(k=>db.models[k]===title),v=ref.models[tag];
             if(!node.querySelector('div').textContent.startsWith('① '+v[0]+'　② '+v[1]))throw Error('IDs changed');
          }
       }
       return items.length
     });
     assert.equal(m,n);count+=m;
     for(const f of ['merge','split','win','loss','unresolved','weak','band','all']){
       await p.selectOption('#filter',f);await ready();
       const size=await p.locator('#sample option').count();
       assert.equal(await p.locator('#grid figure').count(),size?6:0);
       assert.equal(await p.locator('#empty').isVisible(),size===0);
     }
     await layout();
   }
   await p.selectOption('#group','history');await ready();
   await p.locator('#totals tr[data-tag="v35"] button').click();await ready();
   assert.equal(await p.inputValue('#methodPick'),'v35');
   for(const id of await p.locator('#methodPick option').evaluateAll(v=>v.map(x=>x.value))){
      await p.selectOption('#methodPick',id);await ready();
      assert.equal(await p.locator('#grid figure.current strong').textContent(),await p.locator('#methodPick option:checked').textContent());
   }
   await p.click('#prev');await ready();await p.click('#next');await ready();
   await p.click('#in');const left=await hash();
   const original=p.locator('canvas').first();
   await original.press('ArrowRight');const shifted=await hash();
   assert.ok(left.every((v,i)=>v!==shifted[i]));
   await original.press('Home');assert.equal(await p.inputValue('#zoom'),'1');
   const rect=await original.boundingBox(),normal=await hash();
   await p.mouse.move(rect.x+35,rect.y+65);await p.mouse.down();await p.mouse.move(rect.x+89,rect.y+74,{steps:4});await p.mouse.up();
   const moved=await hash();assert.ok(normal.every((v,i)=>v!==moved[i]));
   await p.uncheck('#line');let flat=await hash();assert.ok(flat.every(v=>v===flat[0]));
   await p.check('#line');await p.click('#reset');
   await p.locator('details').evaluateAll(v=>v.forEach(d=>d.open=true));
   for(const width of [1180,1030,780,541,411,390,320]){
    await p.setViewportSize({width,height:850});await layout();
   }
   assert.equal(count,406);assert.equal(cells,360);assert.deepEqual(errors,[]);assert.deepEqual(requests,[]);
   fs.mkdirSync(dest,{recursive:true});
   const report={offline:true,sha256:crypto.createHash('sha256').update(fs.readFileSync(file)).digest('hex'),count,cells,images:count*6,errors,requests};
   fs.writeFileSync(path.join(dest,'browser.json'),JSON.stringify(report,null,2));
   console.log(report);
 }finally{await b.close()}
})().catch(e=>{console.error(e);process.exitCode=1});
