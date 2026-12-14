// Offline HTML readability, navigation, and link resolution. No screenshots.
const fs=require('node:fs'),path=require('node:path'),assert=require('node:assert/strict'),crypto=require('node:crypto');
const {pathToFileURL,fileURLToPath}=require('node:url');
const {chromium}=require('playwright');
const reportRoot=path.resolve('target/cu-study/reports'),scratch=path.resolve('target/cu-study/v37');
const pages=JSON.parse(fs.readFileSync(path.join(scratch,'pages.json'),'utf8'));
(async()=>{
 const browser=await chromium.launch({channel:'chrome',headless:true,args:['--disable-background-networking','--disable-gpu']});
 const requests=[],errors=[],summary={};
 try{
  const page=await browser.newPage({offline:true,serviceWorkers:'block'});
  await page.route('**/*',r=>{
    const u=r.request().url();if(u.startsWith('file:')||u.startsWith('data:'))return r.continue();
    requests.push(u);return r.abort()
  });
  page.on('pageerror',e=>errors.push(e.message));
  for(const entry of pages){
   const file=path.resolve(reportRoot,entry.url);
   await page.goto(pathToFileURL(file).href);
   const v=await page.evaluate(()=>{
    document.querySelectorAll('details').forEach(d=>d.open=true);
    const items=[...document.querySelectorAll('a')];
    return {title:document.querySelector('h1')?.innerText,count:document.querySelectorAll('h1').length,
     refs:items.filter(a=>a.protocol==='file:').map(a=>a.href),
     fragments:items.filter(a=>a.hash&&a.pathname===location.pathname&&!document.getElementById(a.hash.slice(1))).map(a=>a.hash),
     total:document.querySelectorAll('table').length,
     ragged:[...document.querySelectorAll('table')].some(t=>[...t.rows].some(r=>r.cells.length!==t.rows[0].cells.length)),
     remote:items.filter(a=>a.protocol!=='file:'&&!a.rel.includes('noreferrer')).map(a=>a.href)};
   });
   assert.ok(v.title&&v.count===1,entry.id+' heading '+v.count);
   assert.deepEqual(v.fragments,[],entry.id);assert.equal(v.ragged,false,entry.id);assert.deepEqual(v.remote,[]);
   for(const url of v.refs){
     const f=fileURLToPath(url);
     assert.ok(f.startsWith(reportRoot+path.sep)&&fs.statSync(f).isFile(),entry.id+' '+f);
   }
   for(const width of [1240,390,320]){
      await page.setViewportSize({width,height:840});
      const wrong=await page.evaluate(()=>{
        const over=document.documentElement.scrollWidth-innerWidth;
        return {over,unreadable:[...document.querySelectorAll('article pre,article table')].filter(el=>el.clientWidth<=0).length}
      });
      assert.ok(wrong.over<=1&&!wrong.unreadable,entry.url+' '+width+' '+JSON.stringify(wrong));
   }
   summary[entry.url]={links:v.refs.length,tables:v.total,hash:crypto.createHash('sha256').update(fs.readFileSync(file)).digest('hex')};
  }
  assert.deepEqual(requests,[]);assert.deepEqual(errors,[]);
  fs.writeFileSync(path.join(scratch,'qa/reader.json'),JSON.stringify({summary,requests,errors},null,2));
  console.log('Offline notes',pages.length,'tables',Object.values(summary).reduce((s,x)=>s+x.tables,0),'validated');
 }finally{await browser.close()}
})().catch(e=>{console.error(e);process.exitCode=1})
