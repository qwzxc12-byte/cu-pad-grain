// Exercise the packaged UI's unchanged sample/ZIP reader using only generated examples.
import {readFile,writeFile} from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const modulePath=path.resolve('crates/pg_app/ui/js/screens/results/reviewed-sample.js');
const content=await readFile(modulePath);
const {readReviewedSamples,conflict,validateSamples}=await import('data:text/javascript;base64,'+content.toString('base64'));
const home=process.argv[2];
const data=await readFile(path.join(home,'dataset.zip'));
const sample=await readReviewedSamples(new File([data],'dataset.zip'));
assert.equal(sample.length,4);validateSamples(sample);
assert.deepEqual(sample.map(x=>x.split),['train','tune','tune','test']);
for(const [i,s]of sample.entries()){
 const file=await readFile(path.join(home,'input-'+i+'.zip'));
 const part=await readReviewedSamples(new File([file],'input-'+i+'.zip'));
 assert.equal(part.length,1);
 for(const k of ['id','key','name','original','split','die','source','area'])assert.equal(s[k],part[0][k]);
 assert.ok(conflict(sample,part[0]));assert.equal(s.source,'synthetic');
 const sub=Buffer.from(await s.file.arrayBuffer());
 await writeFile(path.join(home,'separated-'+i+'.zip'),sub,{flag:'wx'});
}
assert.throws(()=>validateSamples([...sample,sample[0]]));
assert.ok(conflict([sample[0]],{...sample[1],die:sample[0].die}));
await assert.rejects(readReviewedSamples(new File([data.subarray(0,128)],'short.zip')));
console.log(JSON.stringify({imported:sample.length,individual:sample.length,split:sample.map(s=>s.split),duplicate:true,leak:true,truncated:true}));
