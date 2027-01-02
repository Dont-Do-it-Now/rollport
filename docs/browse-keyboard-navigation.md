# Browse keyboard navigation for loaded thumbnails

The photo browser previously supported Tab, native button activation, and Shift-click range selection, but directional keys did not move thumbnail focus. Keyboard navigation now lets a user move among loaded items without changing the selection or loading more media.

- Left/right move to the prior/next loaded item, wrapping between rows; horizontal direction follows RTL layout.
- Up/down move in the same column, staying put when no loaded item exists in that position.
- Home/end move to the beginning/end of the current row; Ctrl+Home/Ctrl+End move to the first/last loaded item.
- Native Enter/Space and Tab, existing Shift-click, dialog Escape, and unrelated modified shortcuts are unchanged.
- The responsive layout's computed track count is read on an applicable key event, and the adjacent loaded button is addressed directly by index. No thumbnail enumeration, fetch, media or import action is performed by the navigation helper.
- The native button roles, existing visible focus style and dialog focus trap remain unchanged. This is a supplemental keyboard shortcut, not a full ARIA grid or roving-tabindex role change.

Independent comparison: [Radix roving focus, pinned c86dc05](https://github.com/radix-ui/primitives/blob/c86dc05ec93f24ef1a1475d551124abd7335365a/packages/react/roving-focus/src/roving-focus-group.tsx), [MIT license](https://github.com/radix-ui/primitives/blob/c86dc05ec93f24ef1a1475d551124abd7335365a/LICENSE), and the [W3C APG layout grid keyboard guidance](https://www.w3.org/WAI/ARIA/apg/patterns/grid/). No external implementation code was copied.

## Verification

Node 24.24.0 pure source tests: existing 84/84 to 86/86, including 60,600 valid loaded-index combinations, responsive 4/5 columns, partial last row, RTL, modifier and key boundaries. Real local headless Chromium on a synthetic DOM with all network routes blocked: original source failed ArrowDown from the first thumbnail (focus remained there), candidate passed all focus checks at 480px and 800px, directional/row/grid boundaries, RTL, Shift/Ctrl shortcut handling, native Space/Enter clicks and Tab movement. No real pictures, native device, external page, account, import or deployment. The local Chromium fixture loads the production helper with synthetic buttons rather than claiming a full Tauri/native gallery run.

Full window/site and Rust build checks are delegated to the existing review-only CI; at preparation time they had not yet run for this candidate.

## Reproduce the synthetic browser fixture

Copy production `src/lib/browse.ts` into a disposable directory as `browse.ts`. With Python Playwright and a local Chromium executable available, save this script as `keyboard-dom.py` and run with `CHROMIUM_PATH` pointing to that executable. The page is generated entirely in memory and network requests are aborted.

```python
import pathlib,subprocess
from playwright.sync_api import sync_playwright
root=pathlib.Path.cwd()
js=subprocess.check_output(['node','--input-type=module','-e', 'import {stripTypeScriptTypes} from "node:module";import {readFileSync} from "node:fs";process.stdout.write(stripTypeScriptTypes(readFileSync("browse.ts","utf8")).replace(/^export /gm,""));'],cwd=root,text=True)
html='<style>#grid {display:grid;grid-template-columns:repeat(4,minmax(0,1fr));gap:4px} @media(min-width:640px){#grid{grid-template-columns:repeat(5,minmax(0,1fr))}} button{height:60px}</style><button id="before">Before</button><div id="grid">'+''.join(f'<button id="item{i}">Synthetic {i}</button>' for i in range(11))+'</div><button id="after">After</button>'
with sync_playwright() as p:
 browser=p.chromium.launch(executable_path=__import__('os').environ.get('CHROMIUM_PATH','/tmp/chromium'),headless=True,args=['--no-sandbox','--disable-dev-shm-usage'])
 context=browser.new_context(viewport={'width':480,'height':400},offline=True)
 context.route('**/*',lambda route:route.abort())
 page=context.new_page()
 page.set_content(html)
 page.add_script_tag(content=js+'\nwindow.testHandler=typeof handleBrowseGridKey==="function"?handleBrowseGridKey:null;')
 page.evaluate('''() => {window.clicks=0;for(const [i,el] of Array.from(document.querySelectorAll("#grid button")).entries()){el.addEventListener("keydown",e=>window.testHandler?.(e,i));el.addEventListener("click",()=>window.clicks++);}}''')
 def focused():return page.evaluate('document.activeElement.id')
 def key(index,key,expected):
  page.locator(f'#item{index}').focus();page.keyboard.press(key)
  assert focused()==f'item{expected}',f'{key} from {index}: expected {expected}, got {focused()}'
 key(0,'ArrowDown',4)
 key(3,'ArrowRight',4)
 key(4,'ArrowLeft',3)
 key(6,'ArrowDown',10)
 key(7,'ArrowDown',7)
 key(5,'Home',4)
 key(5,'End',7)
 key(5,'Control+Home',0)
 key(5,'Control+End',10)
 key(0,'ArrowUp',0)
 key(10,'ArrowRight',10)
 key(4,'Shift+ArrowDown',4)
 key(4,'Control+ArrowDown',4)
 assert page.evaluate('window.clicks')==0
 page.locator('#item4').focus();page.keyboard.press('Space');assert page.evaluate('window.clicks')==1
 page.keyboard.press('Enter');assert page.evaluate('window.clicks')==2
 page.locator('#item4').focus();page.keyboard.press('Tab');assert focused()=='item5'
 page.set_viewport_size({'width':800,'height':400})
 key(0,'ArrowDown',5)
 key(7,'Home',5)
 key(7,'End',9)
 key(9,'ArrowDown',9)
 page.locator('#grid').evaluate('(el)=>el.style.direction="rtl"')
 key(5,'ArrowLeft',6)
 key(6,'ArrowRight',5)
 assert page.evaluate('window.clicks')==2
 print('Synthetic Chromium responsive keyboard fixture passed; no native media or network.')
 browser.close()
```
