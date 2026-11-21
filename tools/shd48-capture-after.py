import asyncio, json, pathlib
from instagram import bctl, browser as ig
root=pathlib.Path(__file__).resolve().parent.parent
url=(root/'.work/url').read_text().strip()
script=(root/'ig/src/instagram/js/fingerprint.js').read_text()
probe='({grab: window.__grabDocumentStart === true, fetch: Function.prototype.toString.call(window.fetch).includes("[native code]"), timer: Function.prototype.toString.call(window.setTimeout).includes("[native code]"), shadow: Function.prototype.toString.call(Element.prototype.attachShadow).includes("[native code]")})'
async def start(*, live): return url
async def revoke(url): pass
bctl.start=start
bctl.revoke=revoke
async def capture(tab, name):
    await tab.navigate('http://127.0.0.1:18764/',wait='load')
    for suffix, expr in [('',script),('-probe',probe)]:
        value=await tab.evaluate(expr)
        (root/'.work'/f'after-{name}{suffix}.json').write_text(json.dumps(value,indent=2)+'\n')
async def main():
    browser,tab=await ig.ensure_browser(backend=bctl.Backend.BCTL)
    await capture(tab,'attached')
    second=await ig.new_tab(browser)
    await capture(second,'new-tab')
    await second.close(); await tab.close(); await browser.close()
    browser,tab=await ig.ensure_browser(backend=bctl.Backend.BCTL)
    await capture(tab,'reconnect')
    await tab.close(); await browser.close()
asyncio.run(main())
