// Browser QA for a self-contained report. Refuse every network request, including loopback.
const {chromium}=require('playwright');
const path=require('node:path'), assert=require('node:assert/strict'), fs=require('node:fs');
const url=require('node:url').pathToFileURL(path.resolve(process.argv[2])).href;
const output=process.argv[3];
fs.mkdirSync(output,{recursive:true});
(async()=>{
 const browser=await chromium.launch({headless:true,channel:'chrome',args:['--disable-background-networking','--disable-gpu']});
 try{
 const page=await browser.newPage({viewport:{width:1440,height:950},serviceWorkers:'block'});
 const errors=[];
 page.on('pageerror',e=>errors.push(e.message));
 await page.route('**/*',r=>{
   const request=r.request().url();
   if(request===url||request.startsWith('data:'))return r.continue();
   errors.push('unexpected request');return r.abort()
 });
 await page.context().setOffline(true);
 await page.goto(url);
 const ready=()=>page.waitForSelector('#grid[aria-busy="false"] canvas',{state:'attached'});
 await ready();
 const num=await page.locator('#sample option').count();
 assert.ok(num>=25);
 const panels=await page.locator('canvas').count();
 assert.ok(panels>=4);
 const bbox=async()=>page.evaluate(()=>document.documentElement.scrollWidth-innerWidth);
 const picture=async name=>page.screenshot({path:path.join(output,name+'.png')});
 assert.equal(await bbox(),0);
 await picture('desktop');
 await page.locator('#compare').scrollIntoViewIfNeeded();
 await picture('tiles');
 const plus=page.locator('#zoom');
 await plus.focus();await page.keyboard.press('ArrowRight');
 assert.equal(await plus.inputValue(),'1.5');
 const first=page.locator('canvas').first();
 const pixels=async()=>page.evaluate(()=>Array.from(document.querySelectorAll('canvas'),c=>c.toDataURL().slice(0,1500)));
 const a=await pixels();
 await first.focus();await first.press('ArrowRight');
 const b=await pixels();
 assert.ok(b.every((v,i)=>v!==a[i]));
 const box=await first.boundingBox();
 await page.mouse.move(box.x+25,box.y+22);await page.mouse.down();
 await page.mouse.move(box.x+110,box.y+32,{steps:4});await page.mouse.up();
 assert.notDeepEqual(await pixels(),b);
 await first.press('Home');
 assert.equal(await plus.inputValue(),'1');
 await page.click('#prev');await ready();assert.equal(await page.inputValue('#sample'),String(num-1));
 await page.click('#next');await ready();assert.equal(await page.inputValue('#sample'),'0');
 for (const mode of ['miss','extra','edges','errors']) {await page.selectOption('#layer',mode);await ready()}
 for(let i=0;i<num;i++){
   await page.selectOption('#sample',String(i));await ready();
   const cs=await page.locator('canvas').count();
   assert.ok(cs>=4);assert.equal(cs,await page.locator('figcaption').count());
 }
 await page.setViewportSize({width:390,height:844});
 await page.evaluate(()=>scrollTo(0,0));
 await picture('mobile');assert.equal(await bbox(),0);
 await page.locator('#compare').evaluate(el=>el.scrollIntoView());
 await picture('mobile-tiles');
 const report={items:num,panels,errors,overflow:await bbox(),offline:true};
 console.log(report);assert.deepEqual(errors,[]);
 fs.writeFileSync(path.join(output,'qa.json'),JSON.stringify(report));
 }finally{await browser.close()}
})().catch(e=>{console.error(e);process.exitCode=1})
