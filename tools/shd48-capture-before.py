import asyncio, json, pathlib
import shadowdriver
from instagram.browser import _setup_tab
root=pathlib.Path(__file__).resolve().parent.parent
url=(root/'.work/url').read_text().strip()
script=(root/'ig/src/instagram/js/fingerprint.js').read_text()
async def capture(tab, name):
    await tab.navigate('http://127.0.0.1:18764/', wait='load')
    result=await tab.evaluate(script)
    (root/'.work'/f'{name}.json').write_text(json.dumps(result,indent=2)+'\n')
async def main():
    browser,tab=await shadowdriver.connect_browser(url,stealth=True)
    await _setup_tab(tab)
    await capture(tab,'attached')
    tab2=await browser.new_tab()
    await _setup_tab(tab2)
    await capture(tab2,'new-tab')
    await tab2.close()
    await tab.close()
    await browser.close(terminate=False)
    browser,tab=await shadowdriver.connect_browser(url,stealth=True)
    await _setup_tab(tab)
    await capture(tab,'reconnect')
    await tab.close()
    await browser.close(terminate=False)
asyncio.run(main())
