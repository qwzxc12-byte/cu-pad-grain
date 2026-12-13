// Loopback only. Uses an isolated app-data folder and temporary copies for missing-file checks.
const fs=require('node:fs'),path=require('node:path'),assert=require('node:assert/strict');
const {spawn}=require('node:child_process'), readline=require('node:readline');
const {chromium}=require('playwright');
const root=process.cwd(),dist=path.join(root,'dist'), exe='cu-pad-grain-0.4.33.exe';
const final='cu-grain-0.4.33-final.pt';
const dest=fs.mkdtempSync(path.join(root,'target/runtime/study33/ui-'));
async function verify(browser,installed) {
  const user=path.join(dest,installed?'complete':'missing');
  fs.mkdirSync(user,{recursive:true});
  const where=installed?dist:user;
  if(!installed){
    fs.copyFileSync(path.join(dist,exe),path.join(where,exe));
    const folder=path.join(where,'cu-ds-model/checkpoints');
    fs.mkdirSync(folder,{recursive:true});
    fs.writeFileSync(path.join(folder,'r3-ds384.pt'),'catalog only');
  }
  const child=spawn(path.join(where,exe),['--training','--port','0','--threads','2','--no-browser'],
      {env:{...process.env,LOCALAPPDATA:user},windowsHide:true,stdio:['ignore','pipe','inherit']});
  const page=await browser.newPage({viewport:{width:1370,height:890},serviceWorkers:'block'});
  const errors=[];
  try {
    const lines=readline.createInterface({input:child.stdout});
    const url=await new Promise((ok,fail)=>{lines.once('line',ok); child.once('error',fail);child.once('exit',code=>fail(new Error('exit '+code)))});
    assert.match(url,/^http:\/\/127\.0\.0\.1:\d+\/training.html$/);
    await page.route('**/*',r=>new URL(r.request().url()).origin===new URL(url).origin?r.continue():r.abort());
    page.on('pageerror',e=>errors.push(e.message));
    await page.goto(url);
    await page.waitForFunction(()=>document.querySelector('#w-model option[value="checkpoint:r3-ds384.pt"]'));
    const initial=await page.locator('#w-model').inputValue();
    if(installed) assert.equal(initial,'checkpoint:'+final);
    else {
      assert.notEqual(initial,'checkpoint:r3-ds384.pt');
      assert.match(await page.locator('#checkpoint-status').textContent(),/찾지 못했습니다/);
    }
    await page.focus('#evaluation-link'); await page.keyboard.press('Enter');
    await page.waitForSelector('#eval-after');
    assert.equal(await page.inputValue('#eval-before'),'catalog:r3-ds384.pt');
    const after=await page.inputValue('#eval-after');
    if(installed) assert.equal(after,'catalog:'+final);
    else assert.notEqual(after,'catalog:r3-ds384.pt');
    const check=async (width)=>{
      await page.setViewportSize({width,height:900});
      await page.screenshot({path:path.join(user,'evaluation-'+width+'.png')});
      return page.evaluate(()=>document.documentElement.scrollWidth-innerWidth);
    };
    console.log({installed,initial,after,desktop:await check(1370),mobile:await check(390),errors});
    await page.selectOption('#eval-mode','s5');
    assert.equal(await page.locator('#eval-after option[value="catalog:'+final+'"]').count(),0);
    await page.selectOption('#eval-mode','pair');
    if(installed) assert.equal(await page.inputValue('#eval-after'),'catalog:'+final);
    await page.goto(new URL('/',url).href);
    await page.waitForSelector('.in-final');
    assert.match(await page.locator('.in-final').textContent(),/0.4.33/);
    await page.screenshot({path:path.join(user,'start-390.png')});
    assert.deepEqual(errors,[]);
  } finally {
    await page.close();
    if (child.exitCode===null) child.kill();
  }
}
(async()=>{
  console.log(dest);
  const browser=await chromium.launch({channel:'chrome',headless:true,args:['--disable-background-networking','--disable-gpu','--no-first-run']});
  try {for (const setup of [true,false]) await verify(browser,setup);}
  finally {await browser.close();}
})().catch(e=>{console.error(e);process.exitCode=1});
