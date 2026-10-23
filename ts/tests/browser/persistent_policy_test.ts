import { BackendError, Browser, BrowserIdentityMode, NativeCompatibilityMode } from "../../mod.ts";
import { assert, equal, rejects } from "../support.ts";

Deno.test({name:"managed persistent browser reuse validates live launch policy and external attachment stays unknown",ignore:Deno.build.os!=="darwin"||Deno.env.get("SHADOWDRIVER_CHROMIUM_BINARY")===undefined,fn:async()=>{
  const binary=Deno.env.get("SHADOWDRIVER_CHROMIUM_BINARY")!;
  const repository=await Deno.realPath(new URL("../../../",import.meta.url));
  for(const identity_mode of [BrowserIdentityMode.EMULATED,BrowserIdentityMode.BROWSER_NATIVE]){
    const profile=await Deno.makeTempDir({dir:`${repository}/.work/tmp`,prefix:"ts-persistent-policy-"});
    const options={binary,profile_dir:profile,persistent:true,identity_mode};
    const browser=await Browser.connect(options);
    const recordPath=`${profile}/.shadowdriver-session.json`;
    const saved=await Deno.readTextFile(recordPath);
    const record=JSON.parse(saved) as {pid:number;port:number};
    try{
      await browser.close(false);
      const same=await Browser.connect(options);
      try{assert((await same.provenance()).launch_policy_verified);equal(JSON.parse(await Deno.readTextFile(recordPath)).pid,record.pid);}finally{await same.close(false);}
      const changed=identity_mode===BrowserIdentityMode.EMULATED?BrowserIdentityMode.BROWSER_NATIVE:BrowserIdentityMode.EMULATED;
      await rejects(()=>Browser.connect({...options,identity_mode:changed}),error=>error instanceof BackendError);
      await Deno.remove(recordPath);
      await rejects(()=>Browser.connect(options),error=>error instanceof BackendError);
      await Deno.writeTextFile(recordPath,JSON.stringify({...record,pid:Deno.pid}));
      await rejects(()=>Browser.connect(options),error=>error instanceof BackendError);
      await Deno.writeTextFile(recordPath,saved);
      const external=await Browser.connect({...options,identity_mode:changed,control_url:`http://127.0.0.1:${record.port}`});
      try{assert(!(await external.provenance()).launch_policy_verified);}finally{await external.close(true);}
      const retained=await Browser.connect(options);
      await retained.close(false);
    }finally{await browser.terminate();await Deno.remove(profile,{recursive:true});}
  }
}});

Deno.test({
  name: "native compatibility changes cannot relabel a warm browser or an unsupported external attachment",
  ignore: Deno.env.get("CHROMIUM_TEST_NATIVE_COMPATIBILITY") !== "enabled",
  fn: async () => {
    const binary = Deno.env.get("SHADOWDRIVER_CHROMIUM_BINARY")!;
    const repository = await Deno.realPath(new URL("../../../", import.meta.url));
    for (const native_compatibility of [NativeCompatibilityMode.DISABLED, NativeCompatibilityMode.ENABLED]) {
      const profile = await Deno.makeTempDir({ dir: `${repository}/.work/tmp`, prefix: "ts-native-reuse-" });
      const options = { binary, profile_dir: profile, persistent: true, identity_mode: BrowserIdentityMode.BROWSER_NATIVE, native_compatibility };
      const browser = await Browser.connect(options);
      try {
        await browser.close(false);
        const same = await Browser.connect(options);
        try { assert((await same.provenance()).launch_policy_verified); } finally { await same.close(false); }
        const changed = native_compatibility === NativeCompatibilityMode.ENABLED ? NativeCompatibilityMode.DISABLED : NativeCompatibilityMode.ENABLED;
        await rejects(() => Browser.connect({ ...options, native_compatibility: changed }), error => error instanceof BackendError);
        const record = JSON.parse(await Deno.readTextFile(`${profile}/.shadowdriver-session.json`)) as { port: number };
        const attached = { ...options, native_compatibility: changed, control_url: `http://127.0.0.1:${record.port}` };
        if (changed === NativeCompatibilityMode.ENABLED) {
          await rejects(() => Browser.connect(attached), error => error instanceof BackendError);
        } else {
          const external = await Browser.connect(attached);
          try { assert(!(await external.provenance()).launch_policy_verified); } finally { await external.close(true); }
        }
        const retained = await Browser.connect(options);
        await retained.close(false);
      } finally {
        await browser.terminate();
        await Deno.remove(profile, { recursive: true });
      }
    }
  },
});
