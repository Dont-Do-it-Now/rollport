# Filter filenames already loaded in the gallery

The browse dialog previously offered albums and Favorites, but selecting media from already loaded thumbnails required manually locating filenames. The local filename filter is literal, case-insensitive and canonically Unicode-aware (NFC); it searches the displayed filename, not a device path, and explicitly reports shown vs loaded count. It is not a whole-device search. Punctuation is literal rather than a wildcard or regular expression.

The filter preserves selection across changes. While active, Select shown / Deselect shown, Shift-click range, keyboard thumbnail navigation, shown-source-size subtotal and Deselect outside shown results all use the same shown-item snapshot. Hidden or unloaded selections are retained and counted outside shown results until explicitly removed or cleared. Selection for import remains the complete existing selected-path set. Clearing the filter restores loaded scope; changing the filter resets the range anchor. Ctrl/Cmd+F focuses the filter; Escape in the focused nonempty filter clears it, while the ordinary empty-filter/dialog Escape remains. Clearing selection or deselecting outside the view moves focus to a usable toolbar control.

If there are no matching loaded filenames, the dialog says so without implying absence from the device. The existing explicit Load more control remains available with a library-items label when the filter is active. Filtering itself does not make a browse request, invoke an import or add new device operations. Existing thumbnail rendering and explicitly requested paging remain part of the original application.

An empty filter returns the original loaded array. For normal small pages, direct Unicode folding avoids a persistent cache. At 1,024 or more loaded rows with an active filter, fold names once per exact loaded snapshot; subsequent queries reuse the same normalized-name array. A changed loaded snapshot cannot use a stale index, and clearing releases the active index reference. No paths, images or external metadata are added to the cache.

Independent comparison: KDE Dolphin's [FilterBar plain-text control, filter clearing and Escape behavior](https://github.com/KDE/dolphin/blob/0116e06cd4f620e9a29d1c89bcf5b1061fca8e63/src/filterbar/filterbar.cpp) and [case-insensitive plain-text item matching](https://github.com/KDE/dolphin/blob/0116e06cd4f620e9a29d1c89bcf5b1061fca8e63/src/kitemviews/private/kfileitemmodelfilter.cpp), pinned 0116e06, [GPL-2.0-or-later](https://github.com/KDE/dolphin/blob/0116e06cd4f620e9a29d1c89bcf5b1061fca8e63/LICENSES/GPL-2.0-or-later.txt). No external implementation code copied.

## Verification

Node 24.24.0 actual source: 93 existing + three new tests = 96/96. New tests cover empty identity, literal brackets and regex metacharacters, Unicode composed/decomposed accents and Hangul, case folding, invalid name metadata, only displayed filenames matching, exact view range/selection/size scopes, and large active cache identity vs stale same-length snapshot. Strict TypeScript 5.9.3 checks pass, Svelte 5.57.1 compile zero warnings, pinned Prettier 3.9.9/Svelte plugin 4.1.1 checks pass.

Actual compiled Browser.svelte in local headless Chromium with inert thumbnail, Tauri, icon and Button boundaries; all network routes aborted. The predecessor has no filename filter. The candidate verifies Ctrl+F, two shown of four loaded, hidden selected-count retention, arrow focus among shown thumbnails, Shift-click skipping the hidden intervening row, shown-only source size, shown-only deselect, empty results and no automatic browse request. Explicit existing Load more adds two rows, filter remains applied, new result stays unselected. Decomposed accented filename matches composed input, Escape first clears and then closes, scope actions preserve exact selection and focus. The prior R21 keyboard, R22 selection scopes and R23 source-size browser checks pass. With 1,080 synthetic loaded rows, actual compiled UI folds zero filenames while inactive, exactly 1,080 on first activation, zero additional folds on another query, and rebuilds 1,080 after clear/re-entry; browse call count remains 18 (only explicit initial/paging calls).

No actual photos, media reads, native device, account, import, deployment or real-app rendering latency claim.

## Cache benchmark

The feature did not previously exist, so this compares the straightforward direct-filter prototype (normalizing each already loaded filename per query) against the finalized active-cache version. Two independent 20-pair alternating runs after five warmups, exact result object identity/order every pair, 50,000 synthetic mixed ASCII, decomposed accent, Hangul, CJK and video filenames. P50/P95/P99 milliseconds for one query (not browser rendering). Index build is one operation and measured separately, 18.401/37.903/48.933 and 23.152/41.792/42.255ms. Small 60-row pages use direct filtering, not a cache.

| Query | Direct prototype 1 | Cache 1 | Direct prototype 2 | Cache 2 | Cache + shown-size index 1 / 2 |
| --- | --- | --- | --- | --- | --- |
| ASCII IMG_ | 16.058/25.692/171.064 | 2.838/3.550/8.493 | 15.754/18.423/24.442 | 2.810/3.790/5.562 | 4.495/6.212/61.218 / 4.445/6.766/7.173 |
| café | 14.976/17.800/17.995 | 2.699/2.933/2.992 | 13.978/17.234/26.742 | 2.705/3.021/3.845 | 4.206/5.398/5.590 / 4.097/4.789/5.290 |
| 한글 | 15.342/17.062/18.106 | 2.555/3.473/4.076 | 15.237/23.028/27.488 | 2.489/5.933/10.833 | 3.945/5.795/6.078 / 4.077/18.149/38.124 |
| absent | 14.533/21.668/27.100 | 2.346/2.984/3.013 | 10.460/17.430/17.508 | 1.762/2.784/2.889 | 2.377/2.866/2.940 / 1.768/2.827/3.606 |

The one-time cache build can be slower than a single direct scan; repeated active queries show roughly 5–6x median filter-only gain compared with the prototype. The 60-item direct control (300-call batches) median ranges about 3.5–6.2ms candidate vs 3.6–6.7ms prototype, with noisy tails and no universal speed claim. A slower ASCII-regex preprobe prototype was discarded. No measured heap-byte, CPU, native media or full UI latency claim.
