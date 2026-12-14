// Check the portable homepage in an offline Chromium session. No network or screenshots.
const {chromium}=require('playwright');
const fs=require('node:fs'),path=require('node:path'),crypto=require('node:crypto'),assert=require('node:assert/strict');
const {fileURLToPath,pathToFileURL}=require('node:url');
const file=path.resolve(process.argv[2]),folder=path.resolve(process.argv[3]),url=pathToFileURL(file).href;
const preview=process.argv.includes('--preview');
(async()=>{
 const browser=await chromium.launch({channel:'chrome',headless:true,args:['--disable-background-networking','--disable-gpu']});
 try{
 const p=await browser.newPage({offline:true,serviceWorkers:'block',viewport:{width:1430,height:922}});
 const errors=[],requests=[];
 await p.route('**/*',r=>{const u=r.request().url();if(u.startsWith('file:')||u.startsWith('data:'))return r.continue();requests.push(u);return r.abort()});
 p.on('pageerror',e=>errors.push(e.message));
 await p.goto(url);await p.waitForSelector('#picture[data-ready="1"]');
 const image=p.locator('#picture'),slider=p.locator('#reveal');
 const signature=()=>image.evaluate(c=>{
   const pix=c.getContext('2d').getImageData(0,0,c.width,c.height).data;
   let colored=0,red=0,green=0,yellow=0;
   for(let j=0;j<pix.length;j+=4){
    if(pix[j]!==pix[j+1]){
      colored++;if(pix[j]===48)green++;else if(pix[j+1]===173)yellow++;else if(pix[j+1]===84)red++
    }
   }
   return {colored,green,red,yellow};
 });
 const before=await signature();
 await slider.press('Home');const full=await signature();
 await slider.press('End');const blank=await signature();
 assert.equal(blank.colored,0);assert.ok(full.colored>before.colored&&before.colored>0);
 assert.equal(full.colored,full.green+full.red+full.yellow);
 assert.ok(full.red>=1600&&full.yellow>=1600);
 const box=await slider.boundingBox();
 await p.mouse.move(box.x+box.width*.24,box.y+box.height*.5);
 await p.mouse.down();await p.mouse.move(box.x+box.width*.63,box.y+box.height*.5,{steps:10});await p.mouse.up();
 assert.ok(Math.abs(Number(await slider.inputValue())-63)<=2);
 const checks=await p.evaluate(()=>{
    const $=i=>document.getElementById(i),d=JSON.parse($('dataset').textContent);
    let checked=0;
    for(const btn of $('set').children){
      const s=btn.dataset.scope;btn.click();
      const table=d.sets[s].values;
      for(const k of Object.keys(d.metrics)){
        $('metric').value=k;$('metric').dispatchEvent(new Event('change'));
        const rows=$('metricRows').querySelectorAll('.score');
        if(rows.length!==Object.keys(table).length)throw Error('missing values');
        if($('interpret').textContent!==d.sets[s].title)throw Error('description');
        for(const row of rows){
            const tag=row.dataset.id,x=table[tag][k],diff=x-table.cu33[k];
            if(row.querySelector('b').textContent!==x.toFixed(2))throw Error('number');
            if((tag==='cu33'?'기준':(diff>=0?'+':'')+diff.toFixed(2))!==row.querySelector('.diff').textContent)throw Error('difference');
            if(Math.abs(parseFloat(row.querySelector('i').style.width)-x)>.001)throw Error('bar length');
            checked++;
        }
      }
    }
    return {checked,charts:document.querySelectorAll('.entry').length,
       csv:document.querySelectorAll('.filelist a').length,pages:document.querySelectorAll('#notes li').length};
 });
 assert.equal(checks.checked,preview?30:90);assert.equal(checks.charts,12);
 if(!preview){
   const all=await p.locator('a').evaluateAll(as=>as.map(a=>a.href));
   for(const address of all){
      const target=fileURLToPath(address);
      assert.ok(target.startsWith(path.dirname(file)+path.sep)&&fs.statSync(target).isFile(),target);
   }
   for(const option of await p.locator('#sectionPick option').evaluateAll(ops=>ops.map(o=>o.value))){
      await p.selectOption('#sectionPick',option);
      const visible=await p.locator('#notes details:not([hidden])').count();
      assert.ok(option?visible===1:visible>1);
   }
   await p.selectOption('#sectionPick','');
   await p.fill('#find','SENSITIVITY.md');
   assert.equal(await p.locator('#notes li:visible').count(),1);
   assert.equal(await p.locator('#notes li:visible a').getAttribute('href'),'guide/v37-sensitivity.html');
   await p.fill('#find','존재하지 않는 연구 자료');
   assert.equal(await p.locator('#notes li:visible').count(),0);
   assert.equal(await p.locator('#notes details:visible').count(),0);
   await p.fill('#find','결정립');
   const visible=await p.locator('#notes li:visible').allTextContents();
   assert.ok(visible.length>1&&visible.every(x=>x.includes('결정립')));
   assert.equal(await p.locator('#count').textContent(),visible.length+' / '+checks.pages+'개');
   await p.fill('#find','');
   const orig=await p.locator('.primary').getAttribute('href');
   const where=path.resolve(path.dirname(file),orig);
   assert.ok(fs.existsSync(where));
   await p.locator('details').evaluateAll(items=>items.forEach(i=>i.open=true));
 }
 for(const width of [1430,1150,1024,921,855,841,840,780,618,615,530,425,390,360,320]){
   await p.setViewportSize({width,height:875});
   const info=await p.evaluate(()=>{
     const gain=document.documentElement.scrollWidth-innerWidth;
     const nav=[...document.querySelectorAll('nav a')].every(e=>e.offsetHeight>32);
     const rectangles=[...document.querySelectorAll('.score')].flatMap(row=>[...row.children].map(n=>n.getBoundingClientRect().width));
     const aligned=rectangles.every(n=>n>=24);
     return {gain,nav,aligned};
   });
   assert.ok(info.gain<=1&&info.nav&&info.aligned,JSON.stringify({width,...info}));
 }
 assert.deepEqual(requests,[]);assert.deepEqual(errors,[]);
 const result={...checks,offline:true,errors,requests,sha256:crypto.createHash('sha256').update(fs.readFileSync(file)).digest('hex'),full};
 if(!preview){
  fs.mkdirSync(folder,{recursive:true});fs.writeFileSync(path.join(folder,'index.json'),JSON.stringify(result,null,2));
 }
 console.log(result);
 }finally{await browser.close()}
})().catch(e=>{console.error(e);process.exitCode=1})
