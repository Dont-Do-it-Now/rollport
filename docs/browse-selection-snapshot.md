# Reuse loaded-selection count snapshot

The browser already derives the ordered list of selected own paths to display the count and outside-view count. Deselect outside view formerly rebuilt every record entry, including unchecked historical paths. Reuse the derived path list for larger selections, validate that each still names an own enumerable true value, then construct only the retained entry pairs. Explicitly preserve the normal object prototype and own data property for names such as `__proto__`, numeric key order, and first selected order.

The original two-argument helper and small-selection code path remain unchanged. Candidate prototypes using per-property definition or scanning every key were discarded because they regressed small controls. The new path is used only when the existing selection snapshot contains at least 1024 paths. The one Browser call passes its already-derived array; import commands, selection toggles, media reads and native operations are unchanged.

## Synthetic verification

Node 24.24.0, exact production pure TypeScript source, existing cached Tauri API import (not invoked). Baseline existing Node tests 81/81; candidate 84/84 including 500 deterministic selection shapes, special names/prototype/order, and a stale/unchecked/inherited/non-enumerable path control that exercises the optimized branch. TypeScript files formatted with cached Prettier. Local Svelte compiler dependency was not available; no full native or Svelte compile claim before review CI. No real media, library or device.

## Performance

24 alternating paired invocations for each 50,000-path synthetic record with a previously derived selection snapshot, two repeat runs. Every result checked exactly, including own-key order. P50/P95/P99 milliseconds (nearest rank), heap-used delta measured immediately before/after the call after explicit GC; this is **not** a total allocation counter or peak RSS measurement. The common cost of the already-derived snapshot is not included in either path. Tail values can be noisy in this shared environment.

| Loaded view fixture    | Original run 1         | Candidate run 1      | Original run 2        | Candidate run 2      | Median observed heap-used delta B, run 1 |
| ---------------------- | ---------------------- | -------------------- | --------------------- | -------------------- | ---------------------------------------- |
| Every 10th path loaded | 31.629/101.384/511.620 | 11.476/14.791/21.236 | 25.982/36.542/264.064 | 8.552/12.105/20.760  | 7,282,968→1,608,560                      |
| Every 2nd path loaded  | 51.524/71.881/124.479  | 26.298/49.016/52.988 | 46.140/70.858/288.295 | 23.566/36.533/49.486 | 10,756,288→6,723,896                     |
| All loaded             | 44.796/62.067/274.862  | 28.281/41.803/49.119 | 60.343/82.070/119.771 | 35.871/66.265/97.259 | 13,007,224→10,137,104                    |

Small-selection threshold control (unchanged native entries path), P50/P95/P99 microseconds per call, 45 alternating batch measurements:

| Paths | Original run 1         | Candidate run 1        | Original run 2         | Candidate run 2         |
| ----- | ---------------------- | ---------------------- | ---------------------- | ----------------------- |
| 20    | 1.227/1.805/4.364      | 1.090/1.698/2.721      | 1.255/1.647/1.746      | 1.037/1.532/1.667       |
| 60    | 4.763/7.283/71.259     | 3.778/5.460/7.763      | 3.766/6.395/24.162     | 3.579/5.178/90.384      |
| 200   | 13.032/17.838/39.384   | 12.983/18.200/20.489   | 14.310/24.783/136.232  | 12.420/21.738/139.697   |
| 1000  | 87.260/111.062/300.719 | 87.683/128.363/311.478 | 94.551/120.413/166.733 | 88.266/135.456/1890.126 |

The small-control implementation is the same original algorithm with one branch; its medians remain comparable, and some tails are variable. No claim about actual reactive-proxy timings, thumbnail rendering, overall idle CPU, native memory or import speed.

### Reproduce the large-source benchmark

In a temporary directory copy the baseline `src/lib/browse.ts` from commit `195e16335b5c435329cd3029f3ff83138711f2e3` as `browse-old.ts`, and copy the candidate as `browse.ts`. Place the following script as `bench.ts` and execute `node --expose-gc bench.ts` twice:

```typescript
import assert from "node:assert/strict"
import { keepLoadedSelection as old } from "./browse-old.ts"
import { keepLoadedSelection as candidate } from "./browse.ts"
const n = 50000
const selected = Object.fromEntries(
    Array.from({ length: n }, (_, i) => [
        String(i) + "/synthetic",
        i % 5 !== 0,
    ]),
)
const cases = [
    ["10%", 10],
    ["50%", 2],
    ["all", 1],
]
function stats(a: number[]) {
    a.sort((x, y) => x - y)
    return [0.5, 0.95, 0.99]
        .map((p) => a[Math.ceil(p * a.length) - 1].toFixed(3))
        .join("/")
}
for (const [name, step] of cases) {
    const loaded = new Set(
        Object.keys(selected).filter((_, i) => i % Number(step) === 0),
    )
    const expected = old(selected, loaded)
    const preselected = Object.keys(selected).filter((p) => selected[p])
    const A = () => old(selected, loaded),
        B = () => candidate(selected, loaded, preselected)
    for (let i = 0; i < 5; i++) {
        assert.deepEqual(B(), expected)
    }
    const times: [number[], number[]] = [[], []]
    const heap: [number[], number[]] = [[], []]
    for (let i = 0; i < 24; i++) {
        for (const j of i % 2 ? [1, 0] : [0, 1]) {
            global.gc?.()
            const before = process.memoryUsage().heapUsed
            const start = performance.now()
            const out = [A, B][j]()
            times[j].push(performance.now() - start)
            heap[j].push(process.memoryUsage().heapUsed - before)
            assert.deepEqual(Object.keys(out), Object.keys(expected))
            assert.deepEqual(out, expected)
        }
    }
    console.log(
        name,
        stats(times[0]),
        "->",
        stats(times[1]),
        "heap delta bytes",
        stats(heap[0]),
        "->",
        stats(heap[1]),
    )
}
```
