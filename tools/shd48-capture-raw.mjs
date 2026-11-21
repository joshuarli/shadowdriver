import fs from 'node:fs';
const base = process.argv[2];
const ver = await (await fetch(base+'/json/version')).json();
const ws = new WebSocket(ver.webSocketDebuggerUrl);
await new Promise((resolve,reject)=>{ws.onopen=resolve;ws.onerror=reject});
let id=0; const pending=new Map();
ws.onmessage=({data})=>{const m=JSON.parse(data); if(m.id && pending.has(m.id)){const [ok,fail]=pending.get(m.id);pending.delete(m.id);m.error?fail(Error(JSON.stringify(m.error))):ok(m.result)}};
function call(method, params={}, sessionId){return new Promise((ok,fail)=>{const n=++id;pending.set(n,[ok,fail]);ws.send(JSON.stringify({id:n,method,params,...(sessionId?{sessionId}:{})}))})}
const {targetId}=await call('Target.createTarget',{url:'about:blank'});
const {sessionId}=await call('Target.attachToTarget',{targetId,flatten:true});
await call('Page.enable',{},sessionId);
await call('Page.navigate',{url:'http://127.0.0.1:18764/'},sessionId);
await new Promise(r=>setTimeout(r,2000));
const result=await call('Runtime.evaluate',{expression:fs.readFileSync('ig/src/instagram/js/fingerprint.js','utf8'),awaitPromise:true,returnByValue:true},sessionId);
if(result.exceptionDetails) throw Error(JSON.stringify(result.exceptionDetails));
fs.writeFileSync('.work/after-bare.json',JSON.stringify(result.result.value,null,2)+'\n');
console.log(JSON.stringify({url: (await call('Runtime.evaluate',{expression:'location.href',returnByValue:true},sessionId)).result.value, result:result.result.value},null,2));
await call('Target.closeTarget',{targetId});ws.close(); process.exit(0);
