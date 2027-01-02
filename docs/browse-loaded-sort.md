# Sort media already loaded in the browse gallery

The browse dialog now offers Library order (the unchanged default), natural Name A–Z/Z–A, Date newest/oldest and Size largest/smallest. This is explicitly a **loaded-media** sort, not a whole-device or import-order change. Date means the reported timestamp from the existing BrowseItem: the backend's taken date when available, otherwise its source modification time. Size means reported source bytes. Unknown/malformed metadata sorts last in both directions; zero size and signed valid timestamps remain valid. Equal values retain original library order, including natural-name ties.

Sorting reorders an immutable loaded snapshot before the existing filename filter, so all shown range/keyboard/selection/source-size scopes stay consistent, and typing another filter query does not re-sort. Explicit sort changes reset the range anchor but do not change selected paths. Newly explicitly loaded pages join the chosen local order, and Library order restores the original backend order. The selected import paths are unchanged. No new browse request, file read, transfer, deletion, or device operation is added by sorting.

Independent feature comparison: maintained Files Community [natural name, date and size sorting helper](https://github.com/files-community/Files/blob/06e54d861d241c22987d0e07a3a4e145c5d8bd0a/src/Files.App/Utils/Storage/Collection/SortingHelper.cs), pinned 06e54d8 [MIT license](https://github.com/files-community/Files/blob/06e54d861d241c22987d0e07a3a4e145c5d8bd0a/LICENSE-MIT); [SortOption enum](https://github.com/files-community/Files/blob/06e54d861d241c22987d0e07a3a4e145c5d8bd0a/src/Files.App/Data/Enums/SortOption.cs) has [MPL-2.0 license](https://github.com/files-community/Files/blob/06e54d861d241c22987d0e07a3a4e145c5d8bd0a/LICENSE-MPL). No external implementation code copied.

## Resource-aware ordering

Already ordered rows and Library order return the original array with no copy. Small views and near-monotonic large runs use the native stable sort, which avoids regressing the common reversal of backend date order. For large shuffled numeric sorts, normalize each metadata key once and sort a compact Uint32 index against Float64 keys with explicit stable ties. Common camera filenames sharing an identical prefix and a single ASCII number (up to 15 digits, optionally mixed extensions) use numeric indices with locale natural-name tie breaks. **Every adjacent result is checked against the actual Intl.Collator comparator and original tie order, with full native comparator fallback if a check fails.** Mixed-prefix or complex filenames use standard locale natural sort. A quick prefix preflight avoids allocating a large key array for ordinary mixed-prefix fallback.

A 50k-row compact sort uses temporary numeric/index buffers totaling 600,000 bytes before the result array; these are not retained after sorting. No heap, CPU or native app resource measurement is asserted.

## Verification

Node 24.24.0 actual source: 96 existing plus five new tests = 101/101. Includes natural numeric names, case-equivalent stable ties, unknowns, signed timestamps/zero size, already-ordered identity, shown-scope composition, 300 seeded multi-mode reference matrices, 3,500-row fast-path/mixed fallback reference comparisons incl mixed extensions/leading zeros, and large reverse date tie groups. Strict TypeScript 5.9.3 checks, Svelte 5.57.1 compile zero warnings and pinned formatting pass.

Actual compiled Browser.svelte in headless Chromium, all external network routes aborted and inert synthetic Tauri/thumbnail/icon/Button boundaries. Baseline lacked a sort control. Candidate tests all seven modes with exact row order; existing selected paths remain checked; changing sort resets range anchor, arrow focus follows displayed order, filtered Shift-click and size scopes stay exact, newly explicitly loaded page rows join sorted view without automatic selection. No additional browse calls besides the explicit original page request. Actual 1,080-row sorted view test confirms query changes reuse the sorted snapshot and folded filename cache, explicit sort change rebuilds once and clearing/re-entry rebuilds, no additional browse calls. Prior R21 keyboard, R22 selection scope, R23 source size and R24 filter/cache fixtures also pass. No actual user media, native device, import, production deployment or actual app rendering latency claim.

## Local benchmark

The feature did not previously exist. Below compares the direct stable-comparator sort prototype (already has ordered-array identity) with the final compact-index/guarded camera-name implementation. Two independent 20 alternating pairs after three warmups, exact result object identity/order every pair. Synthetic 50,000 rows, including mixed camera extensions and a separate mixed-prefix set. P50/P95/P99 milliseconds for one local sort, not UI rendering.

| Workload | Direct prototype run 1 | Final run 1 | Direct prototype run 2 | Final run 2 |
| --- | --- | --- | --- | --- |
| Already date ordered | 2.769/3.307/6.552 | 2.743/3.252/3.334 | 3.462/3.794/3.845 | 3.541/3.777/4.094 |
| Reverse date order | 4.865/6.266/10.145 | 5.009/9.140/32.900 | 5.386/5.707/6.147 | 5.589/11.433/12.564 |
| Shuffled size | 104.114/161.147/219.035 | 23.067/59.401/92.657 | 124.454/161.624/196.780 | 25.112/35.376/36.434 |
| Shuffled camera names | 419.955/717.961/765.971 | 76.216/437.787/663.672 | 497.569/716.102/921.632 | 82.528/142.328/189.072 |
| Mixed-prefix natural fallback | 332.959/590.653/817.377 | 360.281/610.341/711.262 | 399.469/675.228/747.991 | 405.425/644.410/893.288 |
| Already natural-name ordered | 38.659/64.804/90.447 | 33.626/83.470/299.723 | 37.279/43.411/244.540 | 38.117/44.206/44.251 |

Shuffled size median improves about 4.5–5x and common camera names about 5.5–6x against the prototype. An earlier variant sent reversed date order through compact indices, which was measurably slower; final version retains native stable sort for near-monotonic runs. The mixed-prefix natural fallback remains expensive for very large loaded sets (~360–405ms median here), and some tails regress/noise; no universal performance guarantee. Small 60-row controls use direct native sort with similar medians (100-call batches). The feature adds no idle work.
