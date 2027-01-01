# Browse page merging

The loader keeps a path-to-index map for each active browsing session. It copies
the previous ordered array, only indexes new entries, and updates duplicate
paths in place in the new array. New index entries are staged until the entire
page succeeds. The map is cleared on reset/disposal. This trades an additional
O(N) retained index during browsing for much less repeated dictionary work;
published arrays remain distinct snapshots.

Reproduce with Node 24 in an isolated checkout:

```sh
git show 578146907889c5ffe97bb1210af47ace06a201c7:src/lib/browse.ts >/tmp/browse-baseline.ts
node --expose-gc benchmarks/browse-pages.ts /tmp/browse-baseline.ts
```

60 entries/page, fake local Promise fetch, identical 12,000/50,000 generated
entries, alternating paired runs (discard first pair, collect 7 and 3 pairs
respectively, GC before each run). Every full ordered result and raw offset
verified. Milliseconds, same process, this Linux run:

| Items | Total median before/after | Page P50 before/after | Page P95 before/after | Page P99 before/after |
|---:|---:|---:|---:|---:|
| 12,000 | 133.285 / 10.340 | .585 / .039 | 1.860 / .121 | 7.080 / .287 |
| 50,000 | 3118.796 / 236.101 | 2.915 / .255 | 9.640 / .487 | 14.097 / .719 |

The append regression counts Map writes: baseline 420 for 40 distinct paths,
optimized at most 80 (staging + persistent index). A malformed page retry and
reset preserve path order. This is **synthetic merge performance**, not
phone, transport, native Tauri, render latency, peak RSS or idle CPU.
