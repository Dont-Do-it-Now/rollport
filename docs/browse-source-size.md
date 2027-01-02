# Loaded selection source-size summary

The browse dialog formerly reported only selected count and outside-view count. A local source-size subtotal now helps users understand the media they have selected before import. It covers **currently loaded selected items only** and uses reported original source sizes; export/transcoding size may be different. An outside-view selection is still reported separately. If some loaded sizes are invalid/unavailable, the known subtotal is explicitly labelled and the missing count is shown. If no size is known or safely representable, the source size is unavailable rather than misleadingly zero. Size zero itself is valid. During a pending view reset the size summary is hidden; selections are retained as before.

The path-to-size map replaces the previous path-only Set (no duplicate persistent index). Invalid sizes become null once per loaded page; the result uses nonnegative safe integer metadata and validates the aggregate once. All existing selection and scope actions still use only path membership. A large cross-album selection viewed in a small loaded page walks the smaller map against the same current own-enumerable checked record rather than scanning every offscreen selection. No additional file metadata request, media read, import, deletion, or network call is made.

Independent feature comparator: [KDE Dolphin selected-file status bar (DolphinView::requestStatusBarText and emitStatusBarText)](https://github.com/KDE/dolphin/blob/0116e06cd4f620e9a29d1c89bcf5b1061fca8e63/src/views/dolphinview.cpp), pinned 0116e06, [GPL-2.0-or-later](https://github.com/KDE/dolphin/blob/0116e06cd4f620e9a29d1c89bcf5b1061fca8e63/LICENSES/GPL-2.0-or-later.txt). No external implementation code copied.

## Verification

Node 24.24.0 actual source tests 89 existing plus four new = 93/93. New fixtures include exact outside/loaded/unknown counts and subtotal; duplicate loaded path updates; zero, negative, nonfinite, fractional and unsafe values; aggregate overflow and exact safe-integer boundary; 500 seeded selection shapes comparing old Set membership/scopes and new Map; inherited/hidden/false/special paths in the smaller-index branch. Strict TypeScript 5.9.3 check passes; Svelte 5.57.1 compiles without warnings; pinned Prettier 3.9.9 and Svelte plugin 4.1.1 pass.

Actual compiled Browser.svelte in local headless Chromium, with real size formatting and inert synthetic Tauri/thumbnail/icons/button boundaries; all network routes aborted. Baseline had selected count but no source size. Candidate shows 4.2 KB for A/B, suppresses stale size during a pending album reset, reports 3.0 KB loaded source and 1 outside in the B/C album, then correctly labels known subtotal and one unavailable size. Deselect loaded preserves A outside; returning to All restores A's 1.2 KB source size. When only an invalid-size row is selected, size is unavailable, and clearing selection removes the label. The previous actual compiled scope-selection and responsive keyboard fixtures also pass. No real devices, images, account, import or deployment. This is not a native Tauri UI or real transfer size claim.

## Local index and summary cost

Node 24.24, two independent 40-pair alternating runs after ten warmups, synthetic unique paths. Baseline builds Set from item paths and counts outside selection; candidate builds the single validated Map and computes outside count plus bytes/known state. Every comparison verifies the exact old/new outside count. No media or render time, and no measured heap-byte claim. Below P50/P95/P99 milliseconds; summary batch uses 1,000 calls for 20 selected paths, 20 calls for large selections. Index build timing is one call.

| Loaded / selected | Operation | Baseline run 1 | Candidate run 1 | Baseline run 2 | Candidate run 2 |
| --- | --- | --- | --- | --- | --- |
| 60 / 20 | Build | .004/.006/.007 | .009/.017/1.345 | .008/.013/.022 | .017/.035/4.372 |
| 60 / 20 | Summary batch | .242/.344/.418 | .302/.541/.631 | .277/.563/.637 | .444/.950/1.541 |
| 60 / 50,000 | Build | .003/.003/.004 | .003/.003/.004 | .005/.008/.112 | .005/.007/.010 |
| 60 / 50,000 | Summary batch | 20.870/25.039/34.761 | .151/1.862/4.567 | 21.119/33.571/44.315 | .107/.446/.620 |
| 50,000 / 20 | Build | 7.667/45.510/128.458 | 7.604/22.289/46.522 | 7.679/16.744/153.701 | 7.423/23.247/170.279 |
| 50,000 / 20 | Summary batch | .304/.555/.739 | .405/1.495/2.561 | .293/.658/.674 | .437/.801/.987 |
| 50,000 / 25,000 | Build | 6.290/12.945/18.637 | 6.699/12.201/17.254 | 7.183/14.561/15.533 | 7.027/14.662/29.668 |
| 50,000 / 25,000 | Summary batch | 22.107/34.620/87.617 | 27.855/86.080/87.995 | 29.000/61.103/78.150 | 44.555/132.628/181.193 |
| 50,000 / 50,000 | Build | 7.400/13.371/19.961 | 7.209/18.499/37.570 | 6.797/7.042/12.638 | 6.622/12.686/12.930 |
| 50,000 / 50,000 | Summary batch | 67.958/89.490/151.987 | 95.353/156.455/253.420 | 54.707/279.311/401.901 | 78.937/149.965/334.032 |

The feature adds new aggregate work. Large selections in a small loaded view show a strong local summary speedup (20-call median 20.870→.151ms and 21.119→.107ms); that does not include Svelte's selected-path derivation. For large loaded and selected sets the new summary has measurable overhead, e.g. 50k/50k additional median ~1.2–1.4ms per call here, and tails vary. No universal performance improvement is asserted.
