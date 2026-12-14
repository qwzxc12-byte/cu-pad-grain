const {chromium}=require('playwright');
const fs=require('node:fs'),assert=require('node:assert/strict'),path=require('node:path'),crypto=require('node:crypto');
const url=require('node:url').pathToFileURL(path.resolve(process.argv[2])).href;
const folder=process.argv[3];fs.mkdirSync(folder,{recursive:true});
(async()=>{
 const b=await chromium.launch({channel:'chrome',headless:true,args:['--disable-background-networking','--disable-gpu']});
 try{
  const p=await b.newPage({viewport:{width:1400,height:960},serviceWorkers:'block'});
  const errors=[],requests=[];
  await p.context().setOffline(true);
  await p.route('**/*',r=>{
    let u=r.request().url();
    if(u===url||u.startsWith('data:'))return r.continue();
    requests.push(u);return r.abort();
  });
  p.on('pageerror',e=>errors.push(e.message));
  await p.goto(url);
  const ready=()=>p.waitForSelector('#grid[aria-busy="false"] canvas',{state:'attached',timeout:10000});
  const wait=()=>p.evaluate(()=>new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(()=>r(true)))));
  const screen=async(name)=>{
    if(process.argv.includes('--write-screens'))return p.screenshot({path:path.join(folder,name+'.png')});
    const layout=await p.evaluate(()=>[innerWidth,innerHeight,document.querySelector('main').getBoundingClientRect().width]);
    assert.ok(layout[2]>0&&layout[2]<=layout[0],'main span '+name);
  };
  const check=async()=>{
    const over=await p.evaluate(()=>document.documentElement.scrollWidth-window.innerWidth);
    assert.ok(over<=1,String(over));
  };
  const hash=async()=>p.locator('canvas').evaluateAll(cs=>cs.map(el=>{
    let a=el.getContext('2d').getImageData(0,0,el.width,el.height).data;
    let h=0;for(let n=0;n<a.length;n+=16)h=(Math.imul(h,131)+a[n]+a[n+1])>>>0;
    return h;
  }));
  await ready();await wait();await check();
  const metadata=await p.evaluate(()=>{
    const d=JSON.parse(document.querySelector('#dataset').textContent);
    return {samples:d.items.length,panels:d.items.map(v=>v.panels.length+2),metrics:Object.keys(d.metrics),
      chart:d.scores.length,ids:d.items.findIndex(v=>v.hasIds)};
  });
  assert.ok(metadata.samples>0);
  const home=p.locator('canvas').first();
  await screen('large');
  for(let k of metadata.metrics){
    await p.selectOption('#metric',k);
    assert.equal(await p.locator('#bars .bar').count(),metadata.chart);
    const discrepancy=await p.evaluate(key=>{
      const data=JSON.parse(document.querySelector('#dataset').textContent), m=data.metrics[key];
      const fmt=(v,d)=>(v==null?'—':v.toLocaleString('ko-KR',{minimumFractionDigits:d,maximumFractionDigits:d}));
      const ids=new Set();
      for(const elem of document.querySelectorAll('#bars .bar')){
        const name=elem.querySelector('span').textContent;
        if(ids.has(name))return 'duplicate '+name;
        ids.add(name);
        const vals=data.scores.find(t=>t.label===name)?.values[key];
        if(!vals)return 'missing '+name;
        const s=elem.querySelector('b'),b=s.firstChild.textContent,sd=s.querySelector('small');
        if(fmt(vals[0],m.digits??2)!==b)return 'numeric '+name+' '+b;
        if((sd?.textContent??'')!==(vals[1]==null?'':'± '+fmt(vals[1],m.digits??2)))return 'sd '+name;
        if(vals[0]!=null && m.max && Math.abs(parseFloat(elem.querySelector('i').style.width)-100*Math.min(1,Math.max(0,vals[0]/m.max)))>.001)return 'width '+name;
      }
      return '';
    },k);
    assert.equal(discrepancy,'');
    assert.equal(await p.locator('#bars').evaluate(e=>/NaN|undefined|Infinity/.test(e.innerText)),false);
    await check();
  }
  await p.selectOption('#metric',metadata.metrics[0]);
  await p.locator('#compare').evaluate(e=>e.scrollIntoView());
  await wait();await screen('compare');
  await p.focus('#zoom');await p.keyboard.press('ArrowRight');
  assert.equal(await p.inputValue('#zoom'),'1.5');
  await home.focus();await wait();
  const left=await hash();
  await home.press('ArrowRight');await wait();
  const right=await hash();
  assert.ok(left.every((v,i)=>v!==right[i]),"linked keyboard pan failed");
  const box=await home.boundingBox();
  await p.mouse.move(box.x+box.width/2,box.y+box.height/2);
  await p.mouse.down();await p.mouse.move(box.x+box.width*.68,box.y+box.height*.35,{steps:5});
  await p.mouse.up();await p.mouse.move(5,5);await wait();
  const moved=await hash();
  assert.ok(moved.every((v,i)=>v!==right[i]),"linked pointer pan failed");
  await home.press('Home');await wait();assert.equal(await p.inputValue('#zoom'),'1');
  await p.click('#prev');await ready();assert.equal(await p.inputValue('#sample'),String(metadata.samples-1));
  await p.click('#next');await ready();assert.equal(await p.inputValue('#sample'),'0');
  let modes=new Set();
  for(let i=0;i<metadata.samples;i++){
    await p.selectOption('#sample',String(i));await ready();await wait();
    assert.equal(await p.locator('canvas').count(),metadata.panels[i]);
    assert.equal(await p.locator('#position').textContent(),(i+1)+' / '+metadata.samples);
    const opts=await p.locator('#layer option').evaluateAll(o=>o.map(s=>s.value));
    if(i===metadata.ids)assert.ok(['tiny','merge','split'].every(k=>opts.includes(k)));
    for(let m of opts)if(!modes.has(m)){await p.selectOption('#layer',m);await wait();modes.add(m)}
    await p.selectOption('#layer','errors');await check();
  }
  await p.selectOption('#sample','0');await ready();
  await p.locator('details').evaluateAll(v=>v.forEach(d=>d.open=true));
  for(let width of [1120,1030,768,541,425,390,320]){
    await p.setViewportSize({width,height:850});await wait();await check();
    if(width<521)assert.equal(await p.locator('table tr>:first-child').evaluateAll(nodes=>nodes.some(e=>e.clientWidth>0&&e.clientWidth<94)),false,'narrow labels');
    if(width===390){
      await p.evaluate(()=>scrollTo(0,0));await wait();await screen('phone');
      await p.locator('#compare').evaluate(e=>e.scrollIntoView());await wait();await screen('phone-compare');
      await p.click('#in');await wait();assert.equal(await p.inputValue('#zoom'),'1.5');
      await p.click('#reset');await wait();assert.equal(await p.inputValue('#zoom'),'1');
    }
  }
  assert.deepEqual(errors,[]);assert.deepEqual(requests,[]);
  const report={...metadata,images:metadata.panels.reduce((x,y)=>x+y,0),offline:true,requests,errors,modes:[...modes],
    sha256:crypto.createHash('sha256').update(fs.readFileSync(process.argv[2])).digest('hex')};
  fs.writeFileSync(path.join(folder,'browser.json'),JSON.stringify(report,null,2));
  console.log(report.samples,report.images,report.metrics.length,report.modes,"verified");
 }finally{await b.close()}
})().catch(e=>{console.error(e);process.exitCode=1});
