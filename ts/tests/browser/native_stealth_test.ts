import { fileURLToPath } from "node:url";
import { release as osRelease } from "node:os";
import { NodeCommand, node_listen, node_make_temp_dir, node_mkdir, node_read_text_file, node_realpath, node_remove, node_serve, node_write_text_file } from "../support.ts";
import { Browser, BrowserIdentityMode, BrowserInstrumentation, NativeCompatibilityMode } from "../../mod.ts";
import { CdpConnection, delay, isRecord } from "../../src/cdp.ts";
import type { JSONValue } from "../../src/types.ts";
import { Browser as BrowserProtocol, Emulation, Page, Runtime, Target } from "../../src/protocol.generated.ts";

const enabled = process.env.NATIVE_STEALTH_EXECUTABLE !== undefined;
const snapshot = `async function snapshot(){const d=navigator.userAgentData;const descriptor=Object.getOwnPropertyDescriptor(Navigator.prototype,"webdriver");const canvas=document.createElement("canvas");const gl=canvas.getContext("webgl2");const debug=gl?.getExtension("WEBGL_debug_renderer_info");return {navigationId:window.fixtureNavigationId,userAgent:navigator.userAgent,platform:navigator.platform,webdriver:navigator.webdriver,webdriverOwn:Object.hasOwn(navigator,"webdriver"),webdriverDescriptor:descriptor?{enumerable:descriptor.enumerable,configurable:descriptor.configurable,set:typeof descriptor.set,get:String(descriptor.get)}:null,globals:Object.getOwnPropertyNames(window).filter(k=>/^__(grab|shadowdriver)/.test(k)),attachShadow:String(Element.prototype.attachShadow),attachShadowDescriptor:(()=>{const d=Object.getOwnPropertyDescriptor(Element.prototype,"attachShadow");return {enumerable:d.enumerable,configurable:d.configurable,writable:d.writable}})(),uaCH:d?{brands:d.brands,mobile:d.mobile,platform:d.platform,high:await d.getHighEntropyValues(["architecture","bitness","model","platformVersion","uaFullVersion","fullVersionList"])}:null,geometry:{innerWidth,innerHeight,outerWidth,outerHeight,screenWidth:screen.width,screenHeight:screen.height,availWidth:screen.availWidth,availHeight:screen.availHeight,dpr:devicePixelRatio,resolution:matchMedia("(resolution: 1dppx)").matches,pointerFine:matchMedia("(pointer:fine)").matches,hover:matchMedia("(hover:hover)").matches},notification:Notification.permission,permission:(await navigator.permissions.query({name:"notifications"})).state,pdf:navigator.pdfViewerEnabled,plugins:Array.from(navigator.plugins,p=>p.name),graphics:{webgl:!!gl,renderer:debug?gl.getParameter(debug.UNMASKED_RENDERER_WEBGL):null,webgpu:!!navigator.gpu,adapter:navigator.gpu?!!(await navigator.gpu.requestAdapter()):false}}}`;
const workerSnapshot = `async function identity(){const d=navigator.userAgentData;await fetch("/worker-request");return {userAgent:navigator.userAgent,hasWebdriver:"webdriver" in navigator,uaCH:d?{brands:d.brands,mobile:d.mobile,platform:d.platform,high:await d.getHighEntropyValues(["architecture","bitness","platformVersion","fullVersionList"])}:null}}`;

test.skipIf(!enabled)("native macOS automation signal differential acceptance", async () => {
  if (process.platform !== "darwin" || process.arch !== "arm64") throw new Error("native stealth acceptance requires macOS arm64");
  const executable = process.env.NATIVE_STEALTH_EXECUTABLE!;
  const expectCompatible=process.env.NATIVE_STEALTH_EXPECT_COMPATIBILITY!=="0";
  const repository=await node_realpath(fileURLToPath(new URL("../../../",import.meta.url)));
  const browserWork=await node_realpath(fileURLToPath(new URL("../../../../chromium-build/.work/",import.meta.url)));
  if (!(await node_realpath(executable)).startsWith(`${browserWork}/`)) throw new Error("acceptance requires the staged chromium-build executable");
  const reportPath = process.env.NATIVE_STEALTH_REPORT;
  if (reportPath === undefined || !reportPath.startsWith(`${repository}/.work/`)) throw new Error("report must be under Shadowdriver .work");
  const referencePath = process.env.NATIVE_STEALTH_HEADED_REFERENCE;
  const reference = referencePath === undefined ? undefined : JSON.parse(await node_read_text_file(referencePath)) as {status:string;executable:string;host:unknown;fixture:unknown;observations:Array<Record<string,unknown>>};
  if (reference !== undefined && !["baseline-observed","passed"].includes(reference.status)) throw new Error("headed reference must contain completed observations");
  const headedReference = reference?.observations.find(observation => observation.mode === "headed-base");
  if (reference !== undefined && (headedReference === undefined || headedReference.error !== undefined)) throw new Error("headed reference omitted a completed headed control");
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
    if (url.pathname === "/popup") return new Response(`<script>${snapshot};const first=snapshot();first.then(value=>opener.postMessage({kind:"popup",value},location.origin))</script>`, {headers});
    if (url.pathname !== "/fixture") return new Response("fixture response", {headers});
    return new Response(`<!doctype html><script>${snapshot};
window.fixtureNavigationId=crypto.randomUUID();const first=snapshot();let stackReads=0;const detector=new Error("serialization probe");Object.defineProperty(detector,"stack",{get(){stackReads++;return "probe"}});console.log(detector);
const frameResult=new Promise(resolve=>addEventListener("message",e=>{if(e.origin===new URL(${JSON.stringify(frameUrl)}).origin&&e.data?.kind==="network-frame")resolve(e.data.value)}));
const opaqueResult=new Promise(resolve=>addEventListener("message",e=>{if(e.origin==="null"&&e.data?.kind==="opaque-frame")resolve(e.data.value)}));
const dedicated=new Promise((resolve,reject)=>{const w=new Worker("/dedicated.js");w.onmessage=e=>{w.terminate();resolve(e.data)};w.onerror=reject;w.postMessage(1)});
const shared=new Promise((resolve,reject)=>{const w=new SharedWorker("/shared.js");w.port.onmessage=e=>{w.port.close();resolve(e.data)};w.onerror=reject;w.port.start();w.port.postMessage(1)});
const service=(async()=>{const r=await navigator.serviceWorker.register("/service.js");await navigator.serviceWorker.ready;const c=new MessageChannel();const result=new Promise(resolve=>c.port1.onmessage=e=>{c.port1.close();resolve(e.data)});r.active.postMessage(1,[c.port2]);return result})();
window.fixtureProgress={};const observe=(name,promise)=>promise.then(value=>(fixtureProgress[name]="complete",value),error=>(fixtureProgress[name]=String(error),Promise.reject(error)));window.fixtureResult=Promise.all([observe("main",first),observe("frame",frameResult),observe("opaque",opaqueResult),observe("dedicated",dedicated),observe("shared",shared),observe("service",service)]).then(async ([first,frame,opaque,dedicated,shared,service])=>{await fetch("/negotiated");return {first,frame,opaque,dedicated,shared,service,stackReads}});
</script><style>body{margin:0;background:#123456}#content{width:240px;height:100px;background:#abcdef;color:#123456}</style><div id="content">native fixture content</div><iframe src="${frameUrl}"></iframe><iframe src="data:text/html,${encodeURIComponent('<script>parent.postMessage({kind:"opaque-frame",value:{userAgent:navigator.userAgent,webdriver:navigator.webdriver,uaCH:!!navigator.userAgentData,globals:Object.getOwnPropertyNames(window).filter(k=>/^__(grab|shadowdriver)/.test(k)),attachShadow:String(Element.prototype.attachShadow),attachShadowDescriptor:(()=>{const d=Object.getOwnPropertyDescriptor(Element.prototype,"attachShadow");return {enumerable:d.enumerable,configurable:d.configurable,writable:d.writable}})()}},"*")</script>')}"></iframe>`, {headers});
  });
  const url = `http://127.0.0.1:${main.port}/fixture`;
  const observations: Array<Record<string,unknown>> = [];
  if (headedReference !== undefined) observations.push({...headedReference,reused:true,sourceExecutable:reference!.executable});
  try {
    for (const mode of ["headed-base", "headless-base", "automation-control", "native-automation-control", "native-direct", "native-passive", "native-instrumented"]) {
      if (mode === "headed-base" && reference !== undefined) continue;
      const root = await node_make_temp_dir({dir: `${repository}/.work/tmp`,prefix:"native-probe-"});
      const listener = await node_listen({hostname:"127.0.0.1",port:0});const port=listener.addr.port;listener.close();
      await node_mkdir(`${root}/Default`);
      await node_write_text_file(`${root}/Default/Preferences`,JSON.stringify({proxy:{mode:"fixed_servers",server:`http://127.0.0.1:${main.port}`,bypass_list:"localhost;127.0.0.1;[::1]"}}));
      const args=[`--user-data-dir=${root}`,`--remote-debugging-port=${port}`,"--no-first-run","--no-default-browser-check","--force-color-profile=srgb","--window-size=1200,800","--no-sandbox","--use-mock-keychain","about:blank"];
      if(mode!=="headed-base")args.unshift("--headless=new");
      if(mode==="native-automation-control"||mode==="automation-control")args.unshift("--enable-automation");
      if(mode.startsWith("native-"))args.unshift("--native-automation-compatibility");
      for (const generation of mode === "native-passive" ? [0,1] : [0]) {
      requests.length=0;
      const child=new NodeCommand(executable,{args,stdout:"null",stderr:"piped"}).spawn();
      const stderrChunks:Buffer[]=[];
      child.child.stderr?.on("data",(chunk:Buffer)=>stderrChunks.push(chunk));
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
          evaluate=async source=>{const result=await conn!.send(Runtime.evaluate({expression:source,awaitPromise:true,returnByValue:true,userGesture:true}),sessionId);if(result.exceptionDetails)throw new Error(JSON.stringify(result.exceptionDetails));return result.result.value??null};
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
        const popup=await evaluate(`new Promise((resolve,reject)=>{
          const timer=setTimeout(()=>{removeEventListener("message",receive);reject(new Error("popup observation deadline"))},15000);
          function receive(event){if(event.origin===location.origin&&event.data?.kind==="popup"){clearTimeout(timer);removeEventListener("message",receive);resolve(event.data.value)}}
          addEventListener("message",receive);
          if(!window.open("/popup","_blank")){clearTimeout(timer);removeEventListener("message",receive);reject(new Error("popup was blocked"))}
        })`);
        if(!isRecord(popup)||typeof popup.userAgent!=="string")throw new Error(`${mode}: missing popup first-script observations`);
        const targets=await conn!.send(Target.getTargets());
        const popupTargets=targets.targetInfos.filter(target=>target.type==="page"&&target.url===new URL("/popup",url).href);
        if(popupTargets.length!==1)throw new Error(`${mode}: popup target lifecycle was not observed`);
        const oopifTargets=targets.targetInfos.filter(target=>target.type==="iframe"&&target.url===frameUrl);
        if(oopifTargets.length===0)throw new Error(`${mode}: network frame was not observed as an out-of-process target`);
        observations.push({mode:generation===0?mode:`${mode}-restart`,version,args,phases,popup,popupTargets,captures,attached,oopifTargets,requests:[...requests]});requests.length=0;
      }catch(error){let fixtureState:unknown;
        try{fixtureState=await debugEvaluate?.("JSON.stringify({progress:window.fixtureProgress,frameCount:frames.length})")}catch(diagnosticError){fixtureState=String(diagnosticError)}
        observations.push({mode:generation===0?mode:`${mode}-restart`,error:String(error),fixtureState,attached,childCommands,requests:[...requests]});
      }finally{await browser?.close();conn?.close();try{child.kill("SIGTERM")}catch{}
        const killDeadline=setTimeout(()=>{try{child.kill("SIGKILL")}catch{}},3000);
        await child.status;clearTimeout(killDeadline);
        const diagnosticLog=Buffer.concat(stderrChunks).toString("utf8");
        const observation=observations.at(-1);
        if(observation?.error)observation.browserLog=diagnosticLog;
      }
      }
      await node_remove(root,{recursive:true});
    }
  }finally{await main.close();await frame.close();}
  const report={schema:1,status:"observed",compatibility_required:expectCompatible,executable,headedReference:referencePath??null,host:{os:process.platform,arch:process.arch,release:osRelease()},fixture:{viewport:{width:1200,height:667,dpr:1},window:{width:1200,height:800},colorProfile:"srgb"},dispositions:{} as Record<string,unknown>,observations};
  await node_write_text_file(reportPath,JSON.stringify(report,null,2));
  if(reference!==undefined){
    if(JSON.stringify(reference.fixture)!==JSON.stringify(report.fixture))throw new Error("headed reference fixture policy differs");
    if(JSON.stringify(reference.host)!==JSON.stringify(report.host))throw new Error("headed reference host differs");
    const referenceVersion=headedReference!.version as Record<string,unknown>;
    for(const observation of observations){
      const version=observation.version as Record<string,unknown>;
      if(["product","revision","jsVersion","protocolVersion"].some(field=>version[field]!==referenceVersion[field]))throw new Error("headed reference browser source version differs");
    }
  }
  for(const observation of observations){if(observation.error)throw new Error(JSON.stringify(observation));}
  for(const observation of observations){
    const phases=observation.phases as Array<{first:{userAgent:string;navigationId:string;uaCH:{brands:Array<{brand:string;version:string}>;high:{fullVersionList:Array<{brand:string;version:string}>}}}}>;
    if(new Set(phases.map(phase=>phase.first.navigationId)).size!==3)throw new Error(`${observation.mode}: lifecycle reused old observations`);
    const first=phases[0]!.first;
    const expectedBrands=JSON.stringify([...first.uaCH.brands].sort((a,b)=>a.brand.localeCompare(b.brand)));
    const expectedFull=JSON.stringify([...first.uaCH.high.fullVersionList].sort((a,b)=>a.brand.localeCompare(b.brand)));
    const requests=observation.requests as Array<{origin:string;path:string;headers:Record<string,string>}>;
    for(const request of requests.filter(request=>["/fixture","/frame","/popup","/worker-request","/dedicated.js","/shared.js","/service.js","/negotiated"].includes(request.path))){
      if(request.headers["user-agent"]!==first.userAgent)throw new Error(`${observation.mode}: request UA differs for ${request.path}`);
      const brands=request.headers["sec-ch-ua"];
      if(brands!==undefined&&JSON.stringify(parseBrands(brands))!==expectedBrands)throw new Error(`${observation.mode}: request brands differ for ${request.path}`);
      if(["/fixture","/frame","/negotiated"].includes(request.path)&&brands===undefined)throw new Error(`${observation.mode}: secure document request omitted low entropy hints`);
    }
    const negotiated=requests.filter(request=>request.path==="/negotiated");
    if(negotiated.length!==3||negotiated.some(request=>JSON.stringify(parseBrands(request.headers["sec-ch-ua-full-version-list"]??""))!==expectedFull))throw new Error(`${observation.mode}: negotiated full-version hints differ`);
  }
  const headed=observations.find(observation=>observation.mode==="headed-base")!;
  const headedPhase=(headed.phases as Array<Record<string,JSONValue>>)[0]!;
  const headlessPhase=(observations.find(observation=>observation.mode==="headless-base")!.phases as Array<Record<string,JSONValue>>)[0]!;
  const nativeAttachShadowDescriptor=(headlessPhase.first as Record<string,JSONValue>).attachShadowDescriptor;
  const headedFirst=headedPhase.first;
  if(!isRecord(headedFirst??null))throw new Error("headed control omitted first-script surfaces");
  for(const observation of observations){
    for(const phase of observation.phases as Array<Record<string,JSONValue>>){
      const first=phase.first;
      if(!isRecord(first??null))throw new Error(`${observation.mode}: missing document identity`);
      const value=first as Record<string,JSONValue>;
      const reference=headedFirst as Record<string,JSONValue>;
      for(const surface of ["notification","permission","pdf","plugins","graphics"]){
        if(value[surface]===undefined||JSON.stringify(value[surface])!==JSON.stringify(reference[surface]))throw new Error(`${observation.mode}: ${surface} differs from headed control`);
      }
      if(phase.stackReads!==headedPhase.stackReads)throw new Error(`${observation.mode}: inspector serialization side effect differs`);
      const geometry=value.geometry;
      if(!isRecord(geometry??null))throw new Error("missing geometry observation");
      const dimensions=geometry as Record<string,JSONValue>;
      if(expectCompatible&&String(observation.mode).startsWith("native-")){
        if(Number(dimensions.innerWidth)>Number(dimensions.outerWidth)||Number(dimensions.innerHeight)>Number(dimensions.outerHeight))throw new Error(`${observation.mode}: viewport exceeds controlled window bounds`);
        const control=reference.geometry as Record<string,JSONValue>;
        for(const surface of ["screenWidth","screenHeight","availWidth","availHeight","dpr","resolution","pointerFine","hover"]){
          if(dimensions[surface]===undefined||dimensions[surface]!==control[surface])throw new Error(`${observation.mode}: native display ${surface} differs from headed control`);
        }
      }
      const metadata=value.uaCH;
      if(!isRecord(metadata??null))throw new Error("missing native client hint metadata");
      const hints=metadata as Record<string,JSONValue>,high=hints.high as Record<string,JSONValue>;
      if(hints.platform!=="macOS"||hints.mobile!==false||high.architecture!=="arm"||high.bitness!=="64"||typeof high.platformVersion!=="string"||high.platformVersion.length===0)throw new Error("native macOS arm64 metadata was lost");
      for(const name of ["frame","dedicated","shared","service"]){
        const context=phase[name];
        if(!isRecord(context??null))throw new Error(`missing ${name} identity`);
        const contextMetadata=(context as Record<string,JSONValue>).uaCH;
        if(!isRecord(contextMetadata??null))throw new Error(`${name} omitted applicable native client hints`);
        const contextHints=contextMetadata as Record<string,JSONValue>;
        for(const field of ["brands","mobile","platform"]){if(JSON.stringify(contextHints[field])!==JSON.stringify(hints[field]))throw new Error(`${name} changed low-entropy ${field}`);}
        const contextHigh=contextHints.high as Record<string,JSONValue>;
        for(const field of ["architecture","bitness","platformVersion","fullVersionList"]){if(JSON.stringify(contextHigh[field])!==JSON.stringify(high[field]))throw new Error(`${name} changed high-entropy ${field}`);}
      }
      const opaque=phase.opaque as Record<string,JSONValue>;
      if(opaque.uaCH!==false)throw new Error("opaque frame unexpectedly exposed client hints");
      const ua=value.userAgent;
      if(typeof ua!=="string")throw new Error("missing user agent");
      if(observation.mode==="headless-base"&&!ua.includes("Headless"))throw new Error("disabled compatibility changed ordinary headless UA");
      if(observation.mode==="automation-control"&&value.webdriver!==true)throw new Error("disabled compatibility changed ordinary explicit automation marker");
      if(!expectCompatible&&String(observation.mode).startsWith("native-")&&!ua.includes("Headless"))throw new Error("baseline unexpectedly contains native UA normalization");
    }
  }
  for(const observation of observations){
    const popup=observation.popup as {userAgent:string;webdriver:boolean;globals:string[];attachShadow:string;attachShadowDescriptor:unknown;webdriverDescriptor:unknown;geometry:Record<string,unknown>};
    if(JSON.stringify(popup.webdriverDescriptor)!==JSON.stringify((headedFirst as Record<string,JSONValue>).webdriverDescriptor))throw new Error(`${observation.mode}: popup native webdriver property shape changed`);
    if(String(observation.mode).startsWith("native-")&&expectCompatible&&(popup.webdriver!==false||popup.userAgent.includes("Headless")))throw new Error(`${observation.mode}: popup native automation markers remain`);
    if(String(observation.mode).startsWith("native-")&&expectCompatible){
      const control=(headed.popup as {geometry:Record<string,unknown>}).geometry;
      for(const field of ["screenWidth","screenHeight","availWidth","availHeight","dpr","resolution","pointerFine","hover"]){if(popup.geometry[field]!==control[field])throw new Error(`${observation.mode}: popup native display ${field} differs from headed control`);}
    }
    if(String(observation.mode).startsWith("native-passive")&&(popup.globals.length!==0||popup.attachShadow!=="function attachShadow() { [native code] }"))throw new Error(`${observation.mode}: passive popup instrumentation footprint`);
    if(String(observation.mode).startsWith("native-passive")&&JSON.stringify(popup.attachShadowDescriptor)!==JSON.stringify(nativeAttachShadowDescriptor))throw new Error(`${observation.mode}: passive popup changed attachShadow descriptor`);
    const phases=observation.phases as Array<Record<string,{userAgent:string;webdriver?:boolean;hasWebdriver?:boolean;globals?:string[];attachShadow?:string;attachShadowDescriptor?:unknown;webdriverOwn?:boolean;webdriverDescriptor?:unknown}>>;
    for(const phase of phases){
      const headed=observations.find(observation=>observation.mode==="headed-base")!.phases as Array<Record<string,unknown>>;
      const reference=headed[0]!.first as {webdriverDescriptor:unknown};
      if(JSON.stringify(phase.first!.webdriverDescriptor)!==JSON.stringify(reference.webdriverDescriptor)||phase.first!.webdriverOwn!==false)throw new Error(`${observation.mode}: native webdriver property shape changed`);
      if(String(observation.mode).startsWith("native-passive"))for(const name of ["first","frame","opaque"]){
        if(phase[name]?.globals?.length!==0||phase[name]?.attachShadow!=="function attachShadow() { [native code] }")throw new Error(`${observation.mode}/${name}: passive page-world footprint`);
        if(JSON.stringify(phase[name]?.attachShadowDescriptor)!==JSON.stringify(nativeAttachShadowDescriptor))throw new Error(`${observation.mode}/${name}: passive attachShadow descriptor changed`);
      }
      const native=String(observation.mode).startsWith("native-")&&expectCompatible;
      for(const name of ["first","frame","opaque"]){const value=phase[name];if(!value)throw new Error(`${observation.mode}: missing ${name}`);if(native&&(value.webdriver!==false||value.userAgent.includes("Headless")))throw new Error(`${observation.mode}/${name}: native automation markers remain`);}
      if(String(observation.mode).startsWith("native-passive")&&(phase.first!.globals?.length!==0||!phase.first!.attachShadow?.includes("[native code]")))throw new Error("passive instrumentation footprint");
      for(const name of ["dedicated","shared","service"]){if(phase[name]?.hasWebdriver!==false)throw new Error(`invented worker webdriver: ${name}`);if(native&&phase[name]!.userAgent.includes("Headless"))throw new Error(`headless worker UA: ${name}`);}
    }
  }
  report.status=expectCompatible?"passed":"baseline-observed";
  report.dispositions={userAgent:expectCompatible?"normalized by native desktop overlay":"baseline retains headless token",webdriver:expectCompatible?"native false getter under explicit automation; ordinary headless already false":"baseline explicit automation marker is true",display:expectCompatible?"native NSScreen snapshot under controlled viewport policy":"baseline virtual headless display differs from headed",permissions:"matches headed control without permission overrides",pdfPlugins:"matches headed control",graphics:"native Metal renderer and WebGPU adapter match headed control",inspector:"tested Error.stack console probe matches headed control; no V8 patch",instrumentation:"passive documents retain native attachShadow and omit capture globals; instrumented capture reported separately",limitations:["display hot-plug is not covered","caller main-world scripts remain observable","no universal detection resistance claim"]};
  report.dispositions.windowInitialization = "unresolved: an earlier base reload exposed zero outerWidth/outerHeight in its first script; no causal window-initialization fix is established";
  await node_write_text_file(reportPath,JSON.stringify(report,null,2));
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
