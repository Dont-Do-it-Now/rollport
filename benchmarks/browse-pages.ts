// node --expose-gc benchmarks/browse-pages.ts /tmp/browse-baseline.ts
// Baseline must be the same project revision before this change.
import assert from "node:assert/strict"
import { pathToFileURL } from "node:url"
import { createBrowseLoader, type BrowseState } from "../src/lib/browse.ts"
import type { BrowseItem } from "../src/lib/flow.ts"

const baselinePath = process.argv[2]
if (!baselinePath) throw new Error("Provide the original browse.ts path")
const before = (await import(pathToFileURL(baselinePath).href))
    .createBrowseLoader as typeof createBrowseLoader
const percentile = (values: number[], frac: number) => {
    const sorted = [...values].sort((a, b) => a - b)
    return sorted[Math.ceil(sorted.length * frac) - 1]!
}
const makeItem = (i: number): BrowseItem => ({
    path: `DCIM/synthetic-${i}`,
    name: `synthetic-${i}`,
    size: i,
    mtime: i,
    isVideo: false,
    isLiveVideo: false,
    favorite: false,
    hidden: false,
    edited: false,
})
async function run(factory: typeof createBrowseLoader, items: BrowseItem[]) {
    let state: BrowseState | undefined
    const loader = factory(
        async (query) => ({
            items: items.slice(query.offset, query.offset + query.limit),
            total: items.length,
            offset: query.offset,
            limit: query.limit,
            albums: [],
        }),
        (value) => {
            state = value
        },
        60,
    )
    const timings: number[] = []
    const start = performance.now()
    for (let i = 0; i < items.length; i += 60) {
        const pageStart = performance.now()
        await loader.load(i === 0, null, false)
        timings.push(performance.now() - pageStart)
    }
    const total = performance.now() - start
    assert.ok(state)
    assert.equal(state.error, false)
    assert.equal(state.nextOffset, items.length)
    assert.deepEqual(state.items, items)
    loader.dispose()
    return { total, timings }
}
for (const size of [12_000, 50_000]) {
    const items = Array.from({ length: size }, (_, i) => makeItem(i))
    const totals: number[][] = [[], []]
    const pages: number[][] = [[], []]
    const pairs = size === 12_000 ? 8 : 4
    for (let rep = 0; rep < pairs; rep++) {
        for (const n of [rep % 2, 1 - (rep % 2)]) {
            global.gc?.()
            const result = await run(n ? createBrowseLoader : before, items)
            if (rep) {
                totals[n]!.push(result.total)
                pages[n]!.push(...result.timings)
            }
        }
    }
    console.log(
        JSON.stringify({
            size,
            pairs: pairs - 1,
            beforeTotalMs: percentile(totals[0]!, 0.5),
            afterTotalMs: percentile(totals[1]!, 0.5),
            beforePageMs: [0.5, 0.95, 0.99].map((p) =>
                percentile(pages[0]!, p),
            ),
            afterPageMs: [0.5, 0.95, 0.99].map((p) => percentile(pages[1]!, p)),
        }),
    )
}
