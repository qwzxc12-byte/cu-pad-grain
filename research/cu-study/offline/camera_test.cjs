// Verify actual rendered pixels in a local, network-disabled browser.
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
  const ready=()=>p.waitForSelector('#grid[aria-busy="false"] canvas',{state:'attached'});
  await ready();
  const meta=await p.evaluate(async()=>{
    const $=id=>document.getElementById(id),d=JSON.parse($('dataset').textContent),w=1024,h=704;
    const frame=()=>new Promise(done=>requestAnimationFrame(()=>requestAnimationFrame(()=>done(true))));
    const rows=()=>[...document.querySelectorAll('#chart .camera:not(.axis)')];
    const canvases=()=>[...document.querySelectorAll('#grid canvas')];
    const pix=c=>c.getContext('2d').getImageData(0,0,w,h).data;
    async function load(v){
     const im=new Image();im.src='data:image/png;base64,'+v;await im.decode();
     const c=document.createElement('canvas');c.width=w;c.height=h;c.getContext('2d').drawImage(im,0,0);
     return pix(c);
    }
    const raw=await Promise.all(d.pictures.map(p=>load(p.image)));
    const set=(id,v)=>{$(id).value=v;$(id).dispatchEvent(new Event('change'))};
    const num=s=>Number(s.replaceAll(',',''));
    let views=0,points=0,pixels=0,rawPixels=0;
    const verify=async(k,draw)=>{
      for(const [i,c]of canvases().entries()){
        const r=d.pictures[i].models[k],mask=draw?await load(d.rasters[r.map]):null,arr=pix(c);
        if(!c.getAttribute('aria-label').includes(d.models[k]))throw Error('name');
        if(!c.parentElement.querySelector('figcaption').innerText.includes(r.pieces.toLocaleString('ko-KR')+'개 · '+r.path))throw Error('caption');
        let count=0;
        for(let a=0;a<arr.length;a+=4){
          const g=raw[i][a],m=draw&&mask[a];
          if(arr[a]!== (m?41:g)||arr[a+1]!== (m?237:g)||arr[a+2]!== (m?185:g)||arr[a+3]!==255)throw Error('pixel '+[k,i,a,draw]);
          if(draw)pixels++;else rawPixels++;
          const x=(a/4)%w,y=Math.floor(a/4/w);
          if(m&&x>0&&y>0&&x<w-1&&y<h-1)count++;
        }
        if(draw&&Math.abs(count/(w-2)/(h-2)*100-r.edge)>1e-9)throw Error('annotation ratio');
        if(draw)views++;
      }
    };
    for(const k of Object.keys(d.models)){
      set('model',k);await frame();
      while($('grid').getAttribute('aria-busy')==='true')await frame();
      if(canvases().length!==6)throw Error('view count');
      await verify(k,true);
      for(const m of ['pieces','edge','largest','empty']){
        set('metric',m);const max=num(document.querySelector('.ticks span:last-child').innerText);
        if(m!=='pieces'&&max!==100)throw Error('axis');
        for(const [i,row]of rows().entries()){
          const q=d.pictures[i].models[k],value=q[m];
          if(Math.abs(num(row.querySelector('b').innerText)-value)>.00051)throw Error('rounding');
          if(Math.abs(parseFloat(row.querySelector('i').style.width)-value/max*100)>.001)throw Error('bar');
          if(row.children[3].textContent!==q.path)throw Error('path');
          points++;
        }
      }
    }
    $('edge').click();await frame();await verify($('model').value,false);
    $('range').click();await frame();
    const bounds=[[0,251],[0,238],[0,246],[0,247],[0,255],[9,199]];
    // Upper right already spans the full display range at percentiles 1 and 99.
    for(const [i,c]of canvases().entries()){
      const [lo,hi]=bounds[i],a=pix(c),lut=Uint8ClampedArray.from({length:256},(_,n)=>(n-lo)*(255/(hi-lo)));
      for(let j=0;j<a.length;j+=4){
        const g=lut[raw[i][j]];
        if(a[j]!==g||a[j+1]!==g||a[j+2]!==g||a[j+3]!==255)throw Error('stretch '+[i,j]);
      }
    }
    $('range').click();$('edge').click();await frame();
    return {views,points,pixels,rawPixels,rows:document.querySelectorAll('details tbody tr').length};
  });
  assert.equal(meta.views,72);assert.equal(meta.rows,72);assert.equal(meta.points,288);
  assert.equal(meta.pixels,72*1024*704);assert.equal(meta.rawPixels,6*1024*704);
  const first=p.locator('#grid canvas').first();
  const frame=()=>p.evaluate(()=>new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(()=>r(true)))));
  const signature=async()=>{await frame();return p.locator('#grid canvas').evaluateAll(cols=>cols.map(c=>{
    const rgba=c.getContext('2d').getImageData(0,0,c.width,c.height).data;
    let t=0;for(let i=0;i<rgba.length;i+=116)t=(Math.imul(31,t)+rgba[i])|0;return t
  }))};
  const differ=(a,b)=>a.every((x,i)=>x!==b[i]);
  const initial=await signature();
  await first.press('=');await first.press('=');
  const zoomed=await signature();assert.ok(differ(zoomed,initial));
  await first.press('ArrowRight');const shifted=await signature();assert.ok(differ(zoomed,shifted));
  await first.scrollIntoViewIfNeeded();const box=await first.boundingBox();
  await p.mouse.move(box.x+box.width*.5,box.y+box.height*.6);await p.mouse.down();
  await p.mouse.move(box.x+box.width*.4,box.y+box.height*.5,{steps:4});await p.mouse.up();
  assert.ok(differ(await signature(),shifted));
  await first.press('Home');assert.deepEqual(await signature(),initial);
  await p.click('#in');assert.equal(await p.innerText('#ratio'),'1.5×');
  await p.click('#out');assert.deepEqual(await signature(),initial);
  await p.locator('details').evaluateAll(a=>a.forEach(e=>e.open=true));
  const widths=[1400,1100,900,768,661,660,529,412,390,360,320];
  for(const width of widths){
    await p.setViewportSize({width,height:817});await frame();
    const fits=await p.evaluate(()=>({spill:document.documentElement.scrollWidth-innerWidth,
      overlap:[...document.querySelectorAll('#chart .camera>*')].some(e=>e.scrollWidth>e.clientWidth+1)}));
    assert.ok(fits.spill<=1&&!fits.overlap,JSON.stringify([width,fits]));
  }
  assert.deepEqual(requests,[]);assert.deepEqual(errors,[]);
  const qa={...meta,widths,requests,errors,offline:true,sha256:crypto.createHash('sha256').update(fs.readFileSync(process.argv[2])).digest('hex')};
  fs.mkdirSync(dir,{recursive:true});fs.writeFileSync(path.join(dir,'browser.json'),JSON.stringify(qa,null,2));console.log(qa);
 }finally{await b.close()}
})().catch(e=>{console.error(e);process.exitCode=1});
