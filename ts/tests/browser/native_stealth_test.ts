import { NodeCommand, type NodeNetAddress, node_listen, node_make_temp_dir, node_mkdir, node_remove, node_serve, node_write_text_file } from "../support.ts";
import { Browser, BrowserIdentityMode, BrowserInstrumentation, NativeCompatibilityMode } from "../../mod.ts";
import { CdpConnection, delay, isRecord } from "../../src/cdp.ts";
import type { JSONValue } from "../../src/types.ts";
import { Browser as BrowserProtocol, Emulation, Page, Runtime, Target } from "../../src/protocol.generated.ts";

const enabled = process.env.NATIVE_STEALTH_EXECUTABLE !== undefined;
const snapshot = `async function snapshot(){const d=navigator.userAgentData;const descriptor=Object.getOwnPropertyDescriptor(Navigator.prototype,"webdriver");const canvas=document.createElement("canvas");const gl=canvas.getContext("webgl2");const debug=gl?.getExtension("WEBGL_debug_renderer_info");return {navigationId:window.fixtureNavigationId,userAgent:navigator.userAgent,platform:navigator.platform,webdriver:navigator.webdriver,webdriverOwn:Object.hasOwn(navigator,"webdriver"),webdriverDescriptor:descriptor?{enumerable:descriptor.enumerable,configurable:descriptor.configurable,set:typeof descriptor.set,get:String(descriptor.get)}:null,globals:Object.getOwnPropertyNames(window).filter(k=>/^__(grab|shadowdriver)/.test(k)),attachShadow:String(Element.prototype.attachShadow),uaCH:d?{brands:d.brands,mobile:d.mobile,platform:d.platform,high:await d.getHighEntropyValues(["architecture","bitness","model","platformVersion","uaFullVersion","fullVersionList"])}:null,geometry:{innerWidth,innerHeight,outerWidth,outerHeight,screenWidth:screen.width,screenHeight:screen.height,availWidth:screen.availWidth,availHeight:screen.availHeight,dpr:devicePixelRatio,resolution:matchMedia("(resolution: 1dppx)").matches,pointerFine:matchMedia("(pointer:fine)").matches,hover:matchMedia("(hover:hover)").matches},notification:Notification.permission,permission:(await navigator.permissions.query({name:"notifications"})).state,pdf:navigator.pdfViewerEnabled,plugins:Array.from(navigator.plugins,p=>p.name),graphics:{webgl:!!gl,renderer:debug?gl.getParameter(debug.UNMASKED_RENDERER_WEBGL):null,webgpu:!!navigator.gpu,adapter:navigator.gpu?!!(await navigator.gpu.requestAdapter()):false}}}`;
const workerSnapshot = `async function identity(){const d=navigator.userAgentData;await fetch("/worker-request");return {userAgent:navigator.userAgent,hasWebdriver:"webdriver" in navigator,uaCH:d?{brands:d.brands,mobile:d.mobile,platform:d.platform,high:await d.getHighEntropyValues(["architecture","bitness","platformVersion","fullVersionList"])}:null}}`;

test.skipIf(!enabled)("native macOS automation signal differential acceptance", async () => {
  if (process.platform !== "darwin" || process.arch !== "arm64") throw new Error("native stealth acceptance requires macOS arm64");
  const executable = process.env.NATIVE_STEALTH_EXECUTABLE!;
  if (!executable.includes("/chromium-build/.work/")) throw new Error("acceptance requires the staged chromium-build executable");
  const reportPath = process.env.NATIVE_STEALTH_REPORT;
  if (reportPath === undefined || !reportPath.startsWith(`${process.cwd().replace(/\/ts$/, "")}/.work/`)) throw new Error("report must be under Shadowdriver .work");
  const requests: Array<{ origin: string; path: string; headers: Record<string,string> }> = [];
  const headers = { "content-type": "text/html", "Accept-CH": "Sec-CH-UA-Full-Version-List, Sec-CH-UA-Arch, Sec-CH-UA-Bitness, Sec-CH-UA-Platform-Version", "Permissions-Policy": 'ch-ua=*, ch-ua-full-version-list=*, ch-ua-arch=*, ch-ua-bitness=*, ch-ua-platform-version=*' };
  const frame = await node_serve({ hostname: "::1", port: 0, onListen() {} }, request => {
    requests.push({origin:"frame",path:new URL(request.url).pathname,headers:Object.fromEntries(request.headers)});
    return new Response(`<script>${snapshot};const first=snapshot();first.then(value=>parent.postMessage({kind:"network-frame",value},"*"))</script>`, {headers});
  });
  const frameUrl = `http://localhost:${frame.port}/frame`;
  const main = await node_serve({ hostname: "127.0.0.1", port: 0, onListen() {} }, request => {
    const url = new URL(request.url);
    requests.push({origin:"main",path:url.pathname,headers:Object.fromEntries(request.headers)});
    if (url.pathname === "/dedicated.js") return new Response(`${workerSnapshot};onmessage=async()=>postMessage(await identity())`, {headers:{"content-type":"application/javascript"}});
    if (url.pathname === "/shared.js") return new Response(`${workerSnapshot};onconnect=e=>{const p=e.ports[0];p.onmessage=async()=>p.postMessage(await identity());p.start()}`, {headers:{"content-type":"application/javascript"}});
    if (url.pathname === "/service.js") return new Response(`${workerSnapshot};oninstall=()=>self.skipWaiting();onactivate=e=>e.waitUntil(clients.claim());onmessage=async e=>e.ports[0].postMessage(await identity())`, {headers:{"content-type":"application/javascript"}});
    if (url.pathname !== "/fixture") return new Response("fixture response", {headers});
    return new Response(`<!doctype html><script>${snapshot};
window.fixtureNavigationId=crypto.randomUUID();const first=snapshot();let stackReads=0;const detector=new Error("serialization probe");Object.defineProperty(detector,"stack",{get(){stackReads++;return "probe"}});console.log(detector);
const frameResult=new Promise(resolve=>addEventListener("message",e=>{if(e.origin===new URL(${JSON.stringify(frameUrl)}).origin&&e.data?.kind==="network-frame")resolve(e.data.value)}));
const opaqueResult=new Promise(resolve=>addEventListener("message",e=>{if(e.origin==="null"&&e.data?.kind==="opaque-frame")resolve(e.data.value)}));
const dedicated=new Promise((resolve,reject)=>{const w=new Worker("/dedicated.js");w.onmessage=e=>{w.terminate();resolve(e.data)};w.onerror=reject;w.postMessage(1)});
const shared=new Promise((resolve,reject)=>{const w=new SharedWorker("/shared.js");w.port.onmessage=e=>{w.port.close();resolve(e.data)};w.onerror=reject;w.port.start();w.port.postMessage(1)});
const service=(async()=>{const r=await navigator.serviceWorker.register("/service.js");await navigator.serviceWorker.ready;const c=new MessageChannel();const result=new Promise(resolve=>c.port1.onmessage=e=>{c.port1.close();resolve(e.data)});r.active.postMessage(1,[c.port2]);return result})();
window.fixtureProgress={};const observe=(name,promise)=>promise.then(value=>(fixtureProgress[name]="complete",value),error=>(fixtureProgress[name]=String(error),Promise.reject(error)));window.fixtureResult=Promise.all([observe("main",first),observe("frame",frameResult),observe("opaque",opaqueResult),observe("dedicated",dedicated),observe("shared",shared),observe("service",service)]).then(async ([first,frame,opaque,dedicated,shared,service])=>{await fetch("/negotiated");return {first,frame,opaque,dedicated,shared,service,stackReads}});
</script><style>body{margin:0;background:#123456}#content{width:240px;height:100px;background:#abcdef;color:#123456}</style><div id="content">native fixture content</div><iframe src="${frameUrl}"></iframe><iframe src="data:text/html,${encodeURIComponent('<script>parent.postMessage({kind:"opaque-frame",value:{userAgent:navigator.userAgent,webdriver:navigator.webdriver,uaCH:!!navigator.userAgentData,globals:Object.getOwnPropertyNames(window).filter(k=>/^__(grab|shadowdriver)/.test(k)),attachShadow:String(Element.prototype.attachShadow)}},"*")</script>')}"></iframe>`, {headers});
  });
  const url = `http://127.0.0.1:${main.port}/fixture`;
  const observations: Array<Record<string,unknown>> = [];
  try {
    for (const mode of ["headed-base", "headless-base", "automation-control", "native-automation-control", "native-direct", "native-passive", "native-instrumented"]) {
      const root = await node_make_temp_dir({dir: `${process.cwd().replace(/\/ts$/, "")}/.work/tmp`,prefix:"native-probe-"});
      const listener = await node_listen({hostname:"127.0.0.1",port:0});const port=listener.addr.port;listener.close();
      await node_mkdir(`${root}/Default`);
      await node_write_text_file(`${root}/Default/Preferences`,JSON.stringify({proxy:{mode:"fixed_servers",server:`http://127.0.0.1:${main.port}`,bypass_list:"localhost;127.0.0.1;[::1]"}}));
      const args=[`--user-data-dir=${root}`,`--remote-debugging-port=${port}`,"--no-first-run","--no-default-browser-check","--force-color-profile=srgb","--window-size=1200,800","about:blank"];
      if(mode!=="headed-base")args.unshift("--headless=new");
      if(mode==="native-automation-control"||mode==="automation-control")args.unshift("--enable-automation");
      if(mode.startsWith("native-"))args.unshift("--native-automation-compatibility");
      for (const generation of mode === "native-passive" ? [0,1] : [0]) {
      requests.length=0;
      const child=new NodeCommand(executable,{args,stdout:"null",stderr:"null"}).spawn();
      let conn:CdpConnection|undefined;let browser:Browser|undefined;let debugEvaluate:((source:string)=>Promise<JSONValue>)|undefined;
      const attached:JSONValue[]=[];
      const childCommands:Array<{method:string;session:string|undefined;state:string}>=[];
      try {
        const deadline=performance.now()+15_000;let endpoint="";
        while(performance.now()<deadline){try{const response=await fetch(`http://127.0.0.1:${port}/json/version`);const data=await response.json();endpoint=data.webSocketDebuggerUrl;break}catch{await delay(100)}}
        if(endpoint==="")throw new Error(`${mode}: DevTools startup timed out`);
        conn=await CdpConnection.connect(endpoint);
        const version=await conn!.send(BrowserProtocol.getVersion());
        conn.on("Target.attachedToTarget",p=>{attached.push(p)});
        let evaluate!:(source:string)=>Promise<JSONValue>;let navigate!:()=>Promise<void>;let reload!:()=>Promise<void>;let sessionId!:string;
        let capture!:()=>Promise<{data:string}>;
        let subscribeLoad!:(handler:()=>void)=>()=>void;
        const openTarget=async()=>{
        if(mode==="native-passive"||mode==="native-instrumented"){
          browser=await Browser.connect({control_url:endpoint,identity_mode:BrowserIdentityMode.BROWSER_NATIVE,instrumentation:mode==="native-passive"?BrowserInstrumentation.PASSIVE:BrowserInstrumentation.INSTRUMENTED_CAPTURE,native_compatibility:process.env.NATIVE_STEALTH_EXPECT_COMPATIBILITY==="0"?NativeCompatibilityMode.DISABLED:NativeCompatibilityMode.ENABLED});
          const tab=await browser.new_tab();sessionId=tab.context;
          const transport=tab._connection(),command=transport.command.bind(transport);
          transport.command=(...args:Parameters<CdpConnection["command"]>)=>{
            const record={method:args[0],session:args[2],state:"pending"};childCommands.push(record);
            return command(...args).then(value=>(record.state="complete",value),error=>{record.state=String(error);throw error});
          };
          await tab.send(Emulation.setDeviceMetricsOverride({width:1200,height:667,deviceScaleFactor:1,mobile:false}));
          tab.add_handler("Target.attachedToTarget",p=>{attached.push(p)});
          await tab._trackChildren({pauseOnStart:true,configure:async()=>{}});
          capture=()=>tab.send(Page.captureScreenshot({format:"png"}));
          subscribeLoad=handler=>{tab.add_handler("Page.loadEventFired",handler);return ()=>{}};
          evaluate=source=>tab.evaluate(source);
          reload=async()=>{await tab.send(Page.reload())};
          navigate=async()=>{await tab.send(Page.navigate({url}))};
        }else{
          const target=await conn!.send(Target.createTarget({url:"about:blank"}));
          const attachedTarget=await conn!.send(Target.attachToTarget({targetId:target.targetId,flatten:true}));sessionId=attachedTarget.sessionId;
          await conn!.send(Page.enable(),sessionId);
          await conn!.send(Runtime.enable(),sessionId);
          await conn!.send(Target.setAutoAttach({autoAttach:true,waitForDebuggerOnStart:false,flatten:true}),sessionId);
          await conn!.send(Emulation.setDeviceMetricsOverride({width:1200,height:667,deviceScaleFactor:1,mobile:false}),sessionId);
          capture=()=>conn!.send(Page.captureScreenshot({format:"png"}),sessionId);
          subscribeLoad=handler=>conn!.on("Page.loadEventFired",handler,sessionId);
          evaluate=async source=>{const result=await conn!.send(Runtime.evaluate({expression:source,awaitPromise:true,returnByValue:true}),sessionId);if(result.exceptionDetails)throw new Error(JSON.stringify(result.exceptionDetails));return result.result.value??null};
          navigate=async()=>{await conn!.send(Page.navigate({url}),sessionId)};
          reload=async()=>{await conn!.send(Page.reload(),sessionId)};
        }
        };
        await openTarget();
        debugEvaluate=evaluate;
        const waitLoaded=async(operation:()=>Promise<void>)=>{
          let timer:ReturnType<typeof setTimeout>|undefined;
          let completed=false;
          let unsubscribe=()=>{};
          const loaded=new Promise<void>((resolve,reject)=>{
            unsubscribe=subscribeLoad(()=>{if(!completed){completed=true;resolve()}});
            timer=setTimeout(()=>{if(!completed){completed=true;reject(new Error(`${mode}: load deadline`))}},15_000);
          });
          try { await operation();await loaded; } finally { completed=true;clearTimeout(timer);unsubscribe(); }
        };
        const phases:JSONValue[]=[];
        const captures:Array<{background:number[];content:number[];html:boolean}>=[];
        for(let i=0;i<3;i++){
          if(i===2)await openTarget();
          await waitLoaded(i===1?reload:navigate);
          const result=await evaluate('Promise.race([window.fixtureResult,new Promise((_,reject)=>setTimeout(()=>reject(new Error("fixture deadline")),15000))])');
          if(!isRecord(result)||!isRecord(result.first ?? null))throw new Error(`${mode}: missing first-script observations`);
          phases.push(result);
          const screenshot=await capture();
          const background=await pngPixel(screenshot.data,400,300),content=await pngPixel(screenshot.data,10,90);
          const html=await evaluate("document.documentElement.outerHTML");
          if(JSON.stringify(background)!=="[18,52,86]"||JSON.stringify(content)!=="[171,205,239]"||typeof html!=="string"||!html.includes("native fixture content"))throw new Error(`${mode}: captured fixture pixels or HTML differ: background=${JSON.stringify(background)} content=${JSON.stringify(content)} html=${typeof html}`);
          captures.push({background,content,html:true});
        }
        const targets=await conn!.send(Target.getTargets());
        const oopifTargets=targets.targetInfos.filter(target=>target.type==="iframe"&&target.url===frameUrl);
        if(oopifTargets.length===0)throw new Error(`${mode}: network frame was not observed as an out-of-process target`);
        observations.push({mode:generation===0?mode:`${mode}-restart`,version,args,phases,captures,attached,oopifTargets,requests:[...requests]});requests.length=0;
      }catch(error){let fixtureState:unknown;
        try{fixtureState=await debugEvaluate?.("JSON.stringify({progress:window.fixtureProgress,frameCount:frames.length})")}catch(diagnosticError){fixtureState=String(diagnosticError)}
        observations.push({mode:generation===0?mode:`${mode}-restart`,error:String(error),fixtureState,attached,childCommands,requests:[...requests]});
      }finally{await browser?.close();conn?.close();try{child.kill("SIGTERM")}catch{}await child.status;}
      }
      await node_remove(root,{recursive:true});
    }
  }finally{await main.close();await frame.close();}
  const report={schema:1,executable,observations};
  await node_write_text_file(reportPath,JSON.stringify(report,null,2));
  for(const observation of observations){if(observation.error)throw new Error(JSON.stringify(observation));}
  for(const observation of observations){
    const phases=observation.phases as Array<{first:{userAgent:string;navigationId:string;uaCH:{brands:Array<{brand:string;version:string}>;high:{fullVersionList:Array<{brand:string;version:string}>}}}}>;
    if(new Set(phases.map(phase=>phase.first.navigationId)).size!==3)throw new Error(`${observation.mode}: lifecycle reused old observations`);
    const first=phases[0]!.first;
    const expectedBrands=JSON.stringify([...first.uaCH.brands].sort((a,b)=>a.brand.localeCompare(b.brand)));
    const expectedFull=JSON.stringify([...first.uaCH.high.fullVersionList].sort((a,b)=>a.brand.localeCompare(b.brand)));
    const requests=observation.requests as Array<{origin:string;path:string;headers:Record<string,string>}>;
    for(const request of requests.filter(request=>["/fixture","/frame","/worker-request","/dedicated.js","/shared.js","/service.js","/negotiated"].includes(request.path))){
      if(request.headers["user-agent"]!==first.userAgent)throw new Error(`${observation.mode}: request UA differs for ${request.path}`);
      const brands=request.headers["sec-ch-ua"];
      if(brands!==undefined&&JSON.stringify(parseBrands(brands))!==expectedBrands)throw new Error(`${observation.mode}: request brands differ for ${request.path}`);
      if(["/fixture","/frame","/negotiated"].includes(request.path)&&brands===undefined)throw new Error(`${observation.mode}: secure document request omitted low entropy hints`);
    }
    const negotiated=requests.filter(request=>request.path==="/negotiated");
    if(negotiated.length!==3||negotiated.some(request=>JSON.stringify(parseBrands(request.headers["sec-ch-ua-full-version-list"]??""))!==expectedFull))throw new Error(`${observation.mode}: negotiated full-version hints differ`);
  }
  const expectCompatible=process.env.NATIVE_STEALTH_EXPECT_COMPATIBILITY!=="0";
  for(const observation of observations){
    const phases=observation.phases as Array<Record<string,{userAgent:string;webdriver?:boolean;hasWebdriver?:boolean;globals?:string[];attachShadow?:string;webdriverOwn?:boolean;webdriverDescriptor?:unknown}>>;
    for(const phase of phases){
      const headed=observations.find(observation=>observation.mode==="headed-base")!.phases as Array<Record<string,unknown>>;
      const reference=headed[0]!.first as {webdriverDescriptor:unknown};
      if(JSON.stringify(phase.first!.webdriverDescriptor)!==JSON.stringify(reference.webdriverDescriptor)||phase.first!.webdriverOwn!==false)throw new Error(`${observation.mode}: native webdriver property shape changed`);
      if(String(observation.mode).startsWith("native-passive"))for(const name of ["first","frame","opaque"]){
        if(phase[name]?.globals?.length!==0||phase[name]?.attachShadow!=="function attachShadow() { [native code] }")throw new Error(`${observation.mode}/${name}: passive page-world footprint`);
      }
      const native=String(observation.mode).startsWith("native-")&&expectCompatible;
      for(const name of ["first","frame","opaque"]){const value=phase[name];if(!value)throw new Error(`${observation.mode}: missing ${name}`);if(native&&(value.webdriver!==false||value.userAgent.includes("Headless")))throw new Error(`${observation.mode}/${name}: native automation markers remain`);}
      if(String(observation.mode).startsWith("native-passive")&&(phase.first!.globals?.length!==0||!phase.first!.attachShadow?.includes("[native code]")))throw new Error("passive instrumentation footprint");
      for(const name of ["dedicated","shared","service"]){if(phase[name]?.hasWebdriver!==false)throw new Error(`invented worker webdriver: ${name}`);if(native&&phase[name]!.userAgent.includes("Headless"))throw new Error(`headless worker UA: ${name}`);}
    }
  }
});

function parseBrands(header: string): Array<{brand:string;version:string}> {
  const entry=/"((?:[^"\\]|\\.)*)"\s*;\s*v="((?:[^"\\]|\\.)*)"/g;
  const brands=Array.from(header.matchAll(entry),match=>({brand:JSON.parse(`"${match[1]}"`) as string,version:JSON.parse(`"${match[2]}"`) as string}));
  if(brands.length===0||header.replace(entry,"").replace(/[,\s]/g,"")!=="")throw new Error(`invalid client-hint brand structure: ${header}`);
  return brands.sort((a,b)=>a.brand.localeCompare(b.brand));
}

async function pngPixel(encoded: string, x: number, y: number): Promise<number[]> {
  const bytes=Uint8Array.from(atob(encoded),character=>character.charCodeAt(0));
  const view=new DataView(bytes.buffer);
  if(view.getUint32(0)!==0x89504e47)throw new Error("capture is not PNG");
  const width=view.getUint32(16),height=view.getUint32(20),depth=bytes[24],type=bytes[25];
  if(x>=width||y>=height||depth!==8||(type!==2&&type!==6))throw new Error("unsupported screenshot pixel layout");
  const chunks:Uint8Array[]=[];
  for(let offset=8;offset<bytes.length;){const length=view.getUint32(offset);if(view.getUint32(offset+4)===0x49444154)chunks.push(bytes.slice(offset+8,offset+8+length));offset+=length+12;}
  const compressed=new Uint8Array(chunks.reduce((sum,chunk)=>sum+chunk.length,0));let offset=0;
  for(const chunk of chunks){compressed.set(chunk,offset);offset+=chunk.length;}
  const raw=new Uint8Array(await new Response(new Blob([compressed.buffer]).stream().pipeThrough(new DecompressionStream("deflate"))).arrayBuffer());
  const channels=type===6?4:3,stride=width*channels;let previous=new Uint8Array(stride);
  for(let row=0;row<=y;row++){
    const filter=raw[row*(stride+1)]!;const current=raw.slice(row*(stride+1)+1,(row+1)*(stride+1));
    for(let i=0;i<stride;i++){
      const left=i>=channels?current[i-channels]!:0,above=previous[i]!,upperLeft=i>=channels?previous[i-channels]!:0;
      let predictor=0;
      if(filter===1)predictor=left;
      else if(filter===2)predictor=above;
      else if(filter===3)predictor=Math.floor((left+above)/2);
      else if(filter===4){const p=left+above-upperLeft,a=Math.abs(p-left),b=Math.abs(p-above),c=Math.abs(p-upperLeft);predictor=a<=b&&a<=c?left:b<=c?above:upperLeft;}
      else if(filter!==0)throw new Error(`unsupported PNG row filter ${filter}`);
      current[i]=(current[i]!+predictor)&255;
    }
    previous=current;
  }
  return Array.from(previous.slice(x*channels,x*channels+3));
}
