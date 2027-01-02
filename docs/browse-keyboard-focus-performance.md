# Browse keyboard focus at large loaded-page counts

The modal used to allocate an array of all candidate controls and query layout
rectangles for every eligible control on each Tab or Shift+Tab key event,
including ordinary movement between two adjacent thumbnails.

The new boundary scan preserves the candidate selector, nonnegative tab index
and rendered-rectangle policy, ordinary browser Tab behavior, edge wrapping,
and recovery from outside or missing focus. It checks the direction's edge
and the active control; only a wrap or recovery requires the opposite edge.
It still queries the candidate NodeList and does not cache DOM state across
events. Long hidden edge runs can still require scanning.

## Verification

Node 24.24.0 with the existing Tauri API 2.12.1: 81/81 tests, including the
updated modal-focus cases (4,000 synthetic thumbnails, hidden/negative
tab-index controls, interior, both wrap directions, outside focus, no
focus, one or zero focusable controls).

Chromium 143, synthetic offline HTML and exact TypeScript-stripped production
handler/helper, 4,000 thumbnails: identical prevent-default and focus target
for both edges, both ordinary directions, and both outside recovery
directions. The old handler made 4,004 rectangle measurements per event,
versus 3 for ordinary movement and 4 for recovery/wrap. No photo data or
device APIs were used.

Same-document paired ABBA timing (80 samples per run after 10 warmups,
microseconds P50/P95/P99; excludes synthetic DOM setup and initial focus):

| Controls | Event | Old A | New B | New B | Old A |
|---|---|---:|---:|---:|---:|
| 60 | interior | 300/700/2900 | 0/100/600 | 0/100/300 | 200/1800/3800 |
| 1,000 | interior | 2700/6100/12700 | 100/200/300 | 100/200/300 | 2300/6700/22600 |
| 4,000 | interior | 10300/16000/21100 | 400/500/800 | 200/400/500 | 10500/17200/31900 |
| 4,000 | edge wrap | 9400/12600/20400 | 400/600/1200 | 500/1000/5700 | 10400/26200/112700 |
| 4,000 | outside | 9800/13800/25300 | 400/800/1300 | 400/1000/3400 | 9900/21400/146700 |

One-row timings are at the browser clock floor or noisy and not a speed
claim. These results measure the key handler, not full gallery rendering, real
Tauri WebViews, native devices or idle CPU. No changes to media transfer,
import, deletion, deployment, data or selection behavior.
