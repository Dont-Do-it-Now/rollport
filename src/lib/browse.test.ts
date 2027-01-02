import assert from "node:assert/strict"
import test from "node:test"
import {
    createBrowseLoader,
    type BrowseQuery,
    type BrowseState,
} from "./browse.ts"
import type { BrowseItem, BrowsePage } from "./flow.ts"

const item = (path: string): BrowseItem => ({
    path,
    name: path,
    size: 1,
    mtime: 0,
    isVideo: false,
    isLiveVideo: false,
    favorite: false,
    hidden: false,
    edited: false,
})
function fixture() {
    const pending: {
        query: BrowseQuery
        resolve: (page: BrowsePage) => void
        reject: () => void
    }[] = []
    let state: BrowseState = {
        items: [],
        total: 0,
        nextOffset: 0,
        loading: false,
        error: false,
    }
    const loader = createBrowseLoader(
        (query) =>
            new Promise<BrowsePage>((resolve, reject) =>
                pending.push({
                    query,
                    resolve,
                    reject: () => reject(new Error("synthetic failure")),
                }),
            ),
        (next) => {
            state = next
        },
        2,
    )
    const request = (index: number) => {
        const entry = pending[index]
        assert.ok(entry, `missing request ${index}`)
        return entry
    }
    const reply = (index: number, names: string[], total = names.length) => {
        const { query, resolve } = request(index)
        resolve({
            items: names.map(item),
            total,
            offset: query.offset,
            limit: query.limit,
            albums: [],
        })
    }
    return { loader, pending, request, reply, state: () => state }
}

test("changing filters discards stale responses and hides previous results immediately", async () => {
    const f = fixture()
    const initial = f.loader.load(true, null, false)
    f.reply(0, ["all"])
    await initial
    const old = f.loader.load(true, 1, false)
    assert.deepEqual(f.state().items, [])
    const current = f.loader.load(true, 2, true)
    f.reply(2, ["current"])
    await current
    f.reply(1, ["obsolete"])
    await old
    assert.deepEqual(
        f.state().items.map((item) => item.path),
        ["current"],
    )
    assert.equal(f.state().loading, false)
})

test("a stale load-more cannot append to a new filter or end its loading indicator", async () => {
    const f = fixture()
    const initial = f.loader.load(true, null, false)
    f.reply(0, ["a", "b"], 4)
    await initial
    const append = f.loader.load(false, null, false)
    const reset = f.loader.load(true, 1, true)
    assert.equal(f.request(1).query.offset, 2)
    assert.equal(f.request(2).query.offset, 0)
    f.reply(1, ["c", "d"], 4)
    await append
    assert.deepEqual(f.state().items, [])
    assert.equal(f.state().loading, true)
    f.reply(2, ["favorite"])
    await reset
    assert.deepEqual(
        f.state().items.map((item) => item.path),
        ["favorite"],
    )
})

test("load-more requests are serialized and an append failure can be retried", async () => {
    const f = fixture()
    const initial = f.loader.load(true, null, false)
    f.reply(0, ["a", "b"], 4)
    await initial
    const append = f.loader.load(false, null, false)
    const duplicate = f.loader.load(false, null, false)
    assert.equal(f.pending.length, 2)
    f.request(1).reject()
    await append
    await duplicate
    assert.equal(f.state().error, true)
    assert.deepEqual(
        f.state().items.map((item) => item.path),
        ["a", "b"],
    )
    const retry = f.loader.load(false, null, false)
    assert.equal(f.request(2).query.offset, 2)
    f.reply(2, ["c", "d"], 4)
    await retry
    assert.equal(f.state().error, false)
    assert.deepEqual(
        f.state().items.map((item) => item.path),
        ["a", "b", "c", "d"],
    )
})

test("a failed current first page reports error; stale failures and disposal do not publish", async () => {
    const f = fixture()
    const old = f.loader.load(true, 1, false)
    const current = f.loader.load(true, 2, false)
    f.request(0).reject()
    await old
    assert.equal(f.state().loading, true)
    assert.equal(f.state().error, false)
    f.request(1).reject()
    await current
    assert.equal(f.state().error, true)
    assert.equal(f.state().loading, false)
    const late = f.loader.load(true, 3, false)
    const before = f.state()
    f.loader.dispose()
    f.reply(2, ["late"])
    await late
    assert.equal(f.state(), before)
})

test("overlapping pages are unique while continuing the raw offset", async () => {
    const f = fixture()
    const first = f.loader.load(true, null, false)
    f.reply(0, ["a", "b"], 5)
    await first
    const second = f.loader.load(false, null, false)
    f.reply(1, ["b", "c"], 5)
    await second
    assert.deepEqual(
        f.state().items.map((item) => item.path),
        ["a", "b", "c"],
    )
    assert.equal(f.state().nextOffset, 4)
    const third = f.loader.load(false, null, false)
    assert.equal(f.request(2).query.offset, 4)
    f.reply(2, ["d"], 5)
    await third
    assert.deepEqual(
        f.state().items.map((item) => item.path),
        ["a", "b", "c", "d"],
    )
    assert.equal(f.state().nextOffset, 5)
})

test("unexpected empty page retains prior items and cursor for retry", async () => {
    const f = fixture()
    const first = f.loader.load(true, null, false)
    f.reply(0, ["a", "b"], 4)
    await first
    const second = f.loader.load(false, null, false)
    f.reply(1, [], 4)
    await second
    assert.equal(f.state().error, true)
    assert.deepEqual(
        f.state().items.map((item) => item.path),
        ["a", "b"],
    )
    const retry = f.loader.load(false, null, false)
    assert.equal(f.request(2).query.offset, 2)
    f.reply(2, ["c", "d"], 4)
    await retry
    assert.equal(f.state().error, false)
    assert.equal(f.state().nextOffset, 4)
})

test("duplicate entries in first page and a wrong response offset are handled safely", async () => {
    const f = fixture()
    const first = f.loader.load(true, null, false)
    f.reply(0, ["a", "a"], 3)
    await first
    assert.deepEqual(
        f.state().items.map((item) => item.path),
        ["a"],
    )
    assert.equal(f.state().nextOffset, 2)
    const second = f.loader.load(false, null, false)
    f.request(1).resolve({
        items: [item("b")],
        total: 3,
        offset: 1,
        limit: 2,
        albums: [],
    })
    await second
    assert.equal(f.state().error, true)
    assert.equal(f.state().nextOffset, 2)
    assert.deepEqual(
        f.state().items.map((item) => item.path),
        ["a"],
    )
})

test("modal focus cycles at first/last and recovers from outside focus without measuring all thumbnails", async () => {
    const { dialogFocusTarget } = await import("./browse.ts")
    let measurements = 0
    const element = (tabIndex = 0, shown = true, matches = true) => ({
        tabIndex,
        getClientRects() {
            measurements++
            return { length: shown ? 1 : 0 }
        },
        matches: () => matches,
    })
    const hidden = element(0, false)
    const negative = element(-1)
    const first = element()
    const last = element()
    const rows = Array.from({ length: 4000 }, () => element())
    const candidates = [hidden, negative, first, ...rows, last, hidden]
    const dialog = {
        querySelectorAll: () => candidates,
        contains: (candidate: unknown) =>
            candidates.includes(candidate as typeof first),
    } as unknown as HTMLElement
    const target = (active: unknown, reverse: boolean) => {
        measurements = 0
        const result = dialogFocusTarget(dialog, active as Element, reverse)
        assert.ok(measurements <= 5, `Measured ${measurements} rectangles`)
        return result
    }
    assert.deepEqual(target(first, true), { handled: true, target: last })
    assert.deepEqual(target(last, false), { handled: true, target: first })
    assert.deepEqual(target(rows[2000], false), {
        handled: false,
        target: null,
    })
    assert.deepEqual(target(rows[2000], true), { handled: false, target: null })
    assert.deepEqual(target(element(), false), { handled: true, target: first })
    assert.deepEqual(target(element(), true), { handled: true, target: last })
    assert.deepEqual(target(hidden, true), { handled: true, target: last })
    assert.deepEqual(target(negative, false), { handled: true, target: first })
    assert.deepEqual(target(dialog, false), { handled: true, target: first })
    assert.deepEqual(target(null, true), { handled: true, target: last })
    candidates.splice(0, candidates.length, first)
    assert.deepEqual(target(first, false), { handled: true, target: first })
    assert.deepEqual(target(first, true), { handled: true, target: first })
    candidates.splice(0, candidates.length, hidden, negative)
    assert.deepEqual(target(null, false), { handled: true, target: null })
    candidates.splice(0)
    assert.deepEqual(target(null, false), { handled: true, target: null })
})

test("later overlapping page refreshes item metadata without changing path order", async () => {
    const f = fixture()
    const first = f.loader.load(true, null, false)
    f.reply(0, ["a", "b"], 4)
    await first
    const next = f.loader.load(false, null, false)
    f.request(1).resolve({
        items: [
            { ...item("b"), favorite: true, size: 99, mtime: 7 },
            item("c"),
        ],
        total: 4,
        offset: 2,
        limit: 2,
        albums: [],
    })
    await next
    assert.deepEqual(
        f.state().items.map((item) => item.path),
        ["a", "b", "c"],
    )
    const refreshed = f.state().items[1]
    assert.ok(refreshed)
    assert.equal(refreshed.favorite, true)
    assert.equal(refreshed.size, 99)
    assert.equal(refreshed.mtime, 7)
    assert.equal(f.state().nextOffset, 4)
})

test("malformed later page does not leave stale path indices after retry or reset", async () => {
    const f = fixture()
    const first = f.loader.load(true, null, false)
    f.reply(0, ["a", "b"], 4)
    await first
    const next = f.loader.load(false, null, false)
    f.request(1).resolve({
        items: [item("c"), null as unknown as BrowseItem],
        total: 4,
        offset: 2,
        limit: 2,
        albums: [],
    })
    await next
    assert.equal(f.state().error, true)
    assert.equal(f.state().nextOffset, 2)
    assert.deepEqual(
        f.state().items.map((item) => item.path),
        ["a", "b"],
    )
    const retry = f.loader.load(false, null, false)
    f.reply(2, ["c", "d"], 4)
    await retry
    assert.deepEqual(
        f.state().items.map((item) => item.path),
        ["a", "b", "c", "d"],
    )
    const reset = f.loader.load(true, 1, false)
    f.reply(3, ["d", "c"], 2)
    await reset
    assert.deepEqual(
        f.state().items.map((item) => item.path),
        ["d", "c"],
    )
})

test("append pages do not rebuild the index of all previous paths", async () => {
    const f = fixture()
    let writes = 0
    const original = Map.prototype.set
    Map.prototype.set = function (key, value) {
        if (typeof key === "string" && key.startsWith("synthetic-path-"))
            writes++
        return original.call(this, key, value)
    }
    try {
        for (let p = 0; p < 20; p++) {
            const pending = f.loader.load(p === 0, null, false)
            f.reply(
                p,
                ["synthetic-path-" + p * 2, "synthetic-path-" + (p * 2 + 1)],
                40,
            )
            await pending
        }
        assert.equal(f.state().items.length, 40)
        assert.ok(writes <= 80, `index wrote ${writes} entries for 40 paths`)
    } finally {
        Map.prototype.set = original
    }
})

test("Shift selection keeps loaded range anchor and unrelated selections", async () => {
    const { updateBrowseSelection } = await import("./browse.ts")
    const loaded = ["a", "b", "c", "d"].map(item)
    const original = { outside: true }
    let state = updateBrowseSelection(original, loaded, null, "b", false)
    assert.deepEqual(state, {
        selected: { outside: true, b: true },
        anchor: "b",
    })
    state = updateBrowseSelection(
        state.selected,
        loaded,
        state.anchor,
        "d",
        true,
    )
    assert.deepEqual(state.selected, {
        outside: true,
        b: true,
        c: true,
        d: true,
    })
    state = updateBrowseSelection(
        state.selected,
        loaded,
        state.anchor,
        "a",
        true,
    )
    assert.deepEqual(state.selected, {
        outside: true,
        b: true,
        c: true,
        d: true,
        a: true,
    })
    assert.equal(state.anchor, "b")
    assert.deepEqual(original, { outside: true })
    state = updateBrowseSelection(
        state.selected,
        loaded,
        state.anchor,
        "b",
        false,
    )
    assert.equal(state.selected["b"], false)
    assert.equal(state.anchor, null)
})

test("missing anchor falls back to click and unloaded target is a no-op", async () => {
    const { updateBrowseSelection } = await import("./browse.ts")
    const loaded = ["a", "__proto__", "c"].map(item)
    const result = updateBrowseSelection({}, loaded, "gone", "a", true)
    assert.deepEqual(result, { selected: { a: true }, anchor: "a" })
    const range = updateBrowseSelection(
        result.selected,
        loaded,
        result.anchor,
        "c",
        true,
    )
    assert.equal(Object.hasOwn(range.selected, "__proto__"), true)
    assert.equal(range.selected["__proto__"], true)
    assert.equal(Object.getPrototypeOf(range.selected), Object.prototype)
    const missing = updateBrowseSelection(
        range.selected,
        loaded,
        range.anchor,
        "not-loaded",
        true,
    )
    assert.equal(missing.selected, range.selected)
    assert.equal(missing.anchor, range.anchor)
})

test("outside-loaded count follows filter and pagination without changing selection", async () => {
    const { countOutsideLoaded } = await import("./browse.ts")
    const selected = ["a", "b", "outside"]
    assert.equal(countOutsideLoaded(selected, new Set(["a", "d"])), 2)
    assert.equal(countOutsideLoaded(selected, new Set(["a", "b", "d"])), 1)
    assert.equal(countOutsideLoaded(selected, new Set(selected)), 0)
    assert.equal(countOutsideLoaded(selected, new Set()), 3)
    assert.deepEqual(selected, ["a", "b", "outside"])
})

test("keep-loaded selection removes hidden paths and false entries while preserving selected order", async () => {
    const { keepLoadedSelection } = await import("./browse.ts")
    const selected = { outside: true, b: true, unchecked: false, a: true }
    const result = keepLoadedSelection(
        selected,
        new Set(["a", "b", "unchecked"]),
    )
    assert.deepEqual(result, { b: true, a: true })
    assert.deepEqual(Object.keys(result), ["b", "a"])
    assert.deepEqual(selected, {
        outside: true,
        b: true,
        unchecked: false,
        a: true,
    })
    assert.deepEqual(keepLoadedSelection(selected, new Set()), {})
})

test("load-more for a changed filter starts at zero instead of appending incompatible rows", async () => {
    const f = fixture()
    const first = f.loader.load(true, null, false)
    f.reply(0, ["old-a", "old-b"], 8)
    await first

    const changed = f.loader.load(false, 7, true)
    assert.deepEqual(f.request(1).query, {
        albumId: 7,
        favoritesOnly: true,
        offset: 0,
        limit: 2,
    })
    assert.deepEqual(f.state().items, [])
    f.reply(1, ["favorite-a", "favorite-b"], 3)
    await changed
    assert.deepEqual(
        f.state().items.map((x) => x.path),
        ["favorite-a", "favorite-b"],
    )

    const more = f.loader.load(false, 7, true)
    assert.equal(f.request(2).query.offset, 2)
    f.reply(2, ["favorite-c"], 3)
    await more
    assert.deepEqual(
        f.state().items.map((x) => x.path),
        ["favorite-a", "favorite-b", "favorite-c"],
    )
})

test("changed query supersedes a pending page even when called as load-more", async () => {
    const f = fixture()
    const initial = f.loader.load(true, 1, false)
    f.reply(0, ["first"], 4)
    await initial
    const obsolete = f.loader.load(false, 1, false)
    const current = f.loader.load(false, 1, true)
    assert.equal(f.request(2).query.offset, 0)
    assert.deepEqual(f.state().items, [])
    f.reply(1, ["obsolete"], 4)
    await obsolete
    assert.equal(f.state().loading, true)
    assert.deepEqual(f.state().items, [])
    f.reply(2, ["favorite"], 1)
    await current
    assert.equal(f.state().loading, false)
    assert.deepEqual(
        f.state().items.map((x) => x.path),
        ["favorite"],
    )
})

test("malformed page counts cannot publish partial state or advance the browse cursor", async () => {
    const f = fixture()
    const first = f.loader.load(true, null, false)
    f.reply(0, ["a", "b"], 4)
    await first

    const malformed: Partial<BrowsePage>[] = [
        { total: Number.NaN },
        { total: Infinity },
        { total: -1 },
        { total: 3.5 },
        { total: Number.MAX_SAFE_INTEGER + 1 },
        { total: 3 },
        { limit: 0 },
        { limit: 1 },
        { limit: 2.5 },
        { limit: Number.MAX_SAFE_INTEGER + 1 },
        { items: [item("c"), item("d"), item("e")], total: 5, limit: 3 },
    ]
    for (const change of malformed) {
        const next = f.loader.load(false, null, false)
        const request = f.request(f.pending.length - 1)
        assert.equal(request.query.offset, 2)
        request.resolve({
            items: [item("c"), item("d")],
            total: 4,
            offset: 2,
            limit: 2,
            albums: [],
            ...change,
        })
        await next
        assert.equal(f.state().error, true)
        assert.equal(f.state().loading, false)
        assert.equal(f.state().nextOffset, 2)
        assert.equal(f.state().total, 4)
        assert.deepEqual(
            f.state().items.map((row) => row.path),
            ["a", "b"],
        )
    }
    const retry = f.loader.load(false, null, false)
    f.reply(f.pending.length - 1, ["c", "d"], 4)
    await retry
    assert.equal(f.state().error, false)
    assert.equal(f.state().nextOffset, 4)
    assert.deepEqual(
        f.state().items.map((row) => row.path),
        ["a", "b", "c", "d"],
    )
})

test("missing or non-string path keys cannot pollute selection rows or staged path indices", async () => {
    const f = fixture()
    const first = f.loader.load(true, null, false)
    f.reply(0, ["a", "b"], 4)
    await first
    for (const path of ["", undefined, null, 7]) {
        const next = f.loader.load(false, null, false)
        const request = f.request(f.pending.length - 1)
        assert.equal(request.query.offset, 2)
        request.resolve({
            items: [
                item("c"),
                { ...item("wrong"), path } as unknown as BrowseItem,
            ],
            total: 4,
            offset: 2,
            limit: 2,
            albums: [],
        })
        await next
        assert.equal(f.state().error, true)
        assert.equal(f.state().nextOffset, 2)
        assert.deepEqual(
            f.state().items.map((row) => row.path),
            ["a", "b"],
        )
    }
    const retry = f.loader.load(false, null, false)
    f.reply(f.pending.length - 1, ["c", "d"], 4)
    await retry
    assert.equal(f.state().error, false)
    assert.deepEqual(
        f.state().items.map((row) => row.path),
        ["a", "b", "c", "d"],
    )
})

test("a library that shrinks before load-more may return an empty page past its new total", async () => {
    const f = fixture()
    const first = f.loader.load(true, null, false)
    f.reply(0, ["a", "b"], 4)
    await first
    const next = f.loader.load(false, null, false)
    f.reply(1, [], 1)
    await next
    assert.equal(f.state().error, false)
    assert.equal(f.state().nextOffset, 2)
    assert.equal(f.state().total, 1)
    assert.deepEqual(
        f.state().items.map((row) => row.path),
        ["a", "b"],
    )
})

test("an unavailable selected album clears loaded rows and invalidates its pending append", async () => {
    const f = fixture()
    const initial = f.loader.load(true, 7, false)
    f.reply(0, ["old-a", "old-b"], 4)
    await initial
    const append = f.loader.load(false, 7, false)
    assert.equal(f.request(1).query.offset, 2)
    const unavailable = f.loader.load(true, 7, false, false)
    assert.equal(
        f.pending.length,
        2,
        "missing albums do not request or broaden to All",
    )
    assert.deepEqual(f.state(), {
        items: [],
        total: 0,
        nextOffset: 0,
        loading: false,
        error: false,
    })
    await unavailable
    f.reply(1, ["late-a", "late-b"], 4)
    await append
    assert.deepEqual(f.state().items, [])
    assert.equal(f.state().loading, false)

    // A reappearing album starts its own cursor; no stale path indices.
    const recovered = f.loader.load(false, 7, false, true)
    assert.equal(f.request(2).query.offset, 0)
    f.reply(2, ["old-b"])
    await recovered
    assert.deepEqual(
        f.state().items.map((item) => item.path),
        ["old-b"],
    )
})

test("a stale album failure cannot replace a new All page", async () => {
    const f = fixture()
    const missing = f.loader.load(true, 7, true)
    const unavailable = f.loader.load(true, 7, false, false)
    assert.equal(f.pending.length, 1)
    await unavailable
    assert.equal(f.state().error, false)
    const all = f.loader.load(true, null, false, true)
    assert.deepEqual(f.request(1).query, {
        albumId: null,
        favoritesOnly: false,
        offset: 0,
        limit: 2,
    })
    f.request(0).reject()
    await missing
    assert.equal(f.state().loading, true)
    assert.equal(f.state().error, false)
    f.reply(1, ["current-all"])
    await all
    assert.deepEqual(
        f.state().items.map((item) => item.path),
        ["current-all"],
    )
})

test("keep-loaded preserves own enumerable property semantics and numeric key order", async () => {
    const { keepLoadedSelection } = await import("./browse.ts")
    const selected = Object.create({ inherited: true }) as Record<
        string,
        boolean
    >
    for (const path of [
        "z",
        "10",
        "2",
        "__proto__",
        "constructor",
        "toString",
        "outside",
    ])
        Object.defineProperty(selected, path, { value: true, enumerable: true })
    Object.defineProperty(selected, "hidden", {
        value: true,
        enumerable: false,
    })
    Object.defineProperty(selected, "false", { value: false, enumerable: true })
    for (let i = 0; i < 1024; i++)
        Object.defineProperty(selected, `outside/${i}`, {
            value: true,
            enumerable: true,
        })
    const loaded = new Set([
        "z",
        "10",
        "2",
        "__proto__",
        "constructor",
        "toString",
        "inherited",
        "hidden",
        "false",
    ])
    const expected = Object.fromEntries(
        Object.entries(selected).filter(
            ([path, value]) => value === true && loaded.has(path),
        ),
    )
    const actual = keepLoadedSelection(
        selected,
        loaded,
        Object.keys(selected).filter((path) => selected[path]),
    )
    assert.deepEqual(Object.keys(actual), [
        "2",
        "10",
        "z",
        "__proto__",
        "constructor",
        "toString",
    ])
    assert.deepEqual(actual, expected)
    assert.equal(Object.getPrototypeOf(actual), Object.prototype)
    assert.deepEqual(Object.getOwnPropertyDescriptor(actual, "__proto__"), {
        value: true,
        writable: true,
        configurable: true,
        enumerable: true,
    })
    assert.equal(Object.hasOwn(actual, "inherited"), false)
    assert.equal(Object.hasOwn(actual, "hidden"), false)
})

test("keep-loaded exact output for many synthetic selection shapes", async () => {
    const { keepLoadedSelection } = await import("./browse.ts")
    let seed = 27
    const random = (max: number) => {
        seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0
        return seed % max
    }
    for (let trial = 0; trial < 500; trial++) {
        const length = trial < 400 ? random(200) : 1800 + random(700)
        const entries = Array.from(
            { length },
            (_, i) =>
                [
                    i % 7 === 0 ? `synthetic/${i}` : String(i),
                    random(3) !== 0,
                ] as const,
        )
        const selected = Object.fromEntries(entries)
        const loaded = new Set(
            entries.filter(() => random(2) === 0).map(([path]) => path),
        )
        const expected = Object.fromEntries(
            Object.entries(selected).filter(
                ([path, value]) => value === true && loaded.has(path),
            ),
        )
        const actual = keepLoadedSelection(
            selected,
            loaded,
            Object.keys(selected).filter((path) => selected[path]),
        )
        assert.deepEqual(keepLoadedSelection(selected, loaded), expected)
        assert.deepEqual(Object.keys(actual), Object.keys(expected))
        assert.deepEqual(actual, expected)
    }
})

test("prefiltered selection snapshot never promotes false, stale or inherited paths", async () => {
    const { keepLoadedSelection } = await import("./browse.ts")
    const selected = Object.assign(Object.create({ inherited: true }), {
        keep: true,
        unchecked: false,
    }) as Record<string, boolean>
    Object.defineProperty(selected, "hidden", {
        value: true,
        enumerable: false,
    })
    const loaded = new Set([
        "keep",
        "unchecked",
        "inherited",
        "stale",
        "hidden",
    ])
    assert.deepEqual(
        keepLoadedSelection(selected, loaded, [
            "keep",
            "unchecked",
            "inherited",
            "hidden",
            "stale",
            "keep",
            ...Array.from({ length: 1024 }, (_, i) => `stale/${i}`),
        ]),
        { keep: true },
    )
})

test("loaded thumbnail keyboard navigation follows the current row width", async () => {
    const { browseGridIndex } = await import("./browse.ts")
    for (const columns of [4, 5]) {
        assert.equal(browseGridIndex(0, 11, columns, "ArrowDown"), columns)
        assert.equal(browseGridIndex(columns, 11, columns, "ArrowUp"), 0)
        assert.equal(
            browseGridIndex(columns - 1, 11, columns, "ArrowRight"),
            columns,
        )
        assert.equal(
            browseGridIndex(columns, 11, columns, "ArrowLeft"),
            columns - 1,
        )
        assert.equal(browseGridIndex(columns + 1, 11, columns, "Home"), columns)
        assert.equal(
            browseGridIndex(columns + 1, 11, columns, "End"),
            Math.min(10, columns * 2 - 1),
        )
        assert.equal(browseGridIndex(7, 11, columns, "Home", true), 0)
        assert.equal(browseGridIndex(7, 11, columns, "End", true), 10)
    }
    assert.equal(browseGridIndex(7, 11, 4, "ArrowDown"), 7)
    assert.equal(browseGridIndex(6, 11, 4, "ArrowDown"), 10)
    assert.equal(browseGridIndex(0, 11, 4, "ArrowUp"), 0)
    assert.equal(browseGridIndex(10, 11, 4, "ArrowRight"), 10)
    assert.equal(browseGridIndex(10, 11, 4, "Home"), 8)
    assert.equal(browseGridIndex(10, 11, 4, "End"), 10)
    assert.equal(browseGridIndex(5, 11, 4, "ArrowLeft", false, true), 6)
    assert.equal(browseGridIndex(6, 11, 4, "ArrowRight", false, true), 5)
})

test("keyboard grid targets stay on loaded rows and preserve unrelated shortcuts", async () => {
    const { browseGridIndex } = await import("./browse.ts")
    for (const key of ["Tab", "Enter", " ", "Escape", "a"])
        assert.equal(browseGridIndex(1, 3, 4, key), null)
    assert.equal(browseGridIndex(1, 3, 4, "ArrowDown", true), null)
    assert.equal(browseGridIndex(1, 3, 4, "ArrowDown"), 1)
    assert.equal(browseGridIndex(1, 3, 4, "End"), 2)
    for (const [index, count, columns] of [
        [-1, 4, 4],
        [4, 4, 4],
        [0, 0, 4],
        [0, 1, 0],
        [0, 1, 1.5],
        [NaN, 1, 4],
    ] as const)
        assert.equal(browseGridIndex(index, count, columns, "ArrowRight"), null)
    // A cursor at any loaded edge never returns an unloaded index.
    for (let count = 1; count <= 100; count++)
        for (const columns of [4, 5])
            for (let index = 0; index < count; index++)
                for (const key of [
                    "ArrowLeft",
                    "ArrowRight",
                    "ArrowUp",
                    "ArrowDown",
                    "Home",
                    "End",
                ]) {
                    const target = browseGridIndex(index, count, columns, key)
                    assert.ok(target !== null && target >= 0 && target < count)
                }
})

test("remove-loaded selection preserves only checked outside paths and their order", async () => {
    const { removeLoadedSelection } = await import("./browse.ts")
    const selected = JSON.parse(
        '{"outside/b":true,"inside":true,"unchecked":false,"__proto__":true,"constructor":true,"outside/a":true}',
    )
    const loaded = new Set(["inside", "constructor", "unchecked"])
    const result = removeLoadedSelection(selected, loaded)
    assert.deepEqual(Object.keys(result), [
        "outside/b",
        "__proto__",
        "outside/a",
    ])
    assert.equal(result["__proto__"], true)
    assert.equal(Object.getPrototypeOf(result), Object.prototype)
    assert.deepEqual(Object.keys(selected), [
        "outside/b",
        "inside",
        "unchecked",
        "__proto__",
        "constructor",
        "outside/a",
    ])
    assert.deepEqual(
        removeLoadedSelection(selected, new Set(Object.keys(selected))),
        {},
    )
})

test("remove-loaded is the complement of keep-loaded for exact own checked paths", async () => {
    const { removeLoadedSelection, keepLoadedSelection } =
        await import("./browse.ts")
    for (const count of [0, 1, 50, 1024, 10000]) {
        const selected = Object.fromEntries(
            Array.from({ length: count }, (_, i) => ["path/" + i, i % 3 !== 0]),
        )
        const loaded = new Set(
            Array.from({ length: count }, (_, i) => "path/" + i * 2),
        )
        const checked = Object.keys(selected).filter((path) => selected[path])
        assert.deepEqual(
            Object.keys(removeLoadedSelection(selected, loaded, checked)),
            checked.filter((path) => !loaded.has(path)),
        )
        assert.deepEqual(
            Object.keys(keepLoadedSelection(selected, loaded, checked)),
            checked.filter((path) => loaded.has(path)),
        )
    }
})

test("remove-loaded snapshot ignores false, inherited and non-enumerable values", async () => {
    const { removeLoadedSelection } = await import("./browse.ts")
    const selected = Object.assign(Object.create({ inherited: true }), {
        loaded: true,
        outside: true,
        unchecked: false,
    })
    Object.defineProperty(selected, "hidden", { value: true })
    const snapshot = [
        "loaded",
        "inherited",
        "unchecked",
        "hidden",
        "outside",
        ...Array.from({ length: 1024 }, (_, i) => "missing/" + i),
    ]
    assert.deepEqual(
        removeLoadedSelection(selected, new Set(["loaded"]), snapshot),
        { outside: true },
    )
})

test("loaded source size summary keeps outside selection separate from known bytes", async () => {
    const { loadedBrowseSizes, summarizeLoadedSelection } =
        await import("./browse.ts")
    const sizes = loadedBrowseSizes([
        { path: "a", size: 1200 },
        { path: "b", size: 3000 },
        { path: "c", size: 0 },
        { path: "a", size: 1500 },
        { path: "__proto__", size: 1 },
    ])
    assert.deepEqual(
        summarizeLoadedSelection(["a", "c", "__proto__", "outside"], sizes),
        {
            outsideCount: 1,
            loadedCount: 3,
            unknownCount: 0,
            knownBytes: 1501,
        },
    )
    assert.deepEqual(summarizeLoadedSelection(["outside"], sizes), {
        outsideCount: 1,
        loadedCount: 0,
        unknownCount: 0,
        knownBytes: 0,
    })
    assert.deepEqual(summarizeLoadedSelection([], sizes), {
        outsideCount: 0,
        loadedCount: 0,
        unknownCount: 0,
        knownBytes: 0,
    })
})

test("loaded source size summary never treats invalid or overflow sizes as exact", async () => {
    const { loadedBrowseSizes, summarizeLoadedSelection } =
        await import("./browse.ts")
    const sizes = loadedBrowseSizes([
        { path: "known", size: 2500 },
        { path: "nan", size: NaN },
        { path: "negative", size: -1 },
        { path: "fraction", size: 1.5 },
        { path: "infinite", size: Infinity },
        { path: "unsafe", size: Number.MAX_SAFE_INTEGER + 1 },
        { path: "huge", size: Number.MAX_SAFE_INTEGER },
    ])
    assert.deepEqual(
        summarizeLoadedSelection(
            [
                "known",
                "nan",
                "negative",
                "fraction",
                "infinite",
                "unsafe",
                "outside",
            ],
            sizes,
        ),
        {
            outsideCount: 1,
            loadedCount: 6,
            unknownCount: 5,
            knownBytes: 2500,
        },
    )
    assert.deepEqual(
        summarizeLoadedSelection(["known", "huge", "nan"], sizes),
        {
            outsideCount: 0,
            loadedCount: 3,
            unknownCount: 1,
            knownBytes: null,
        },
    )
})

test("loaded size index preserves existing outside and scope selection behavior", async () => {
    const {
        loadedBrowseSizes,
        summarizeLoadedSelection,
        countOutsideLoaded,
        keepLoadedSelection,
        removeLoadedSelection,
    } = await import("./browse.ts")
    let seed = 2301
    const rnd = (n: number) => {
        seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0
        return seed % n
    }
    for (let i = 0; i < 500; i++) {
        const items = Array.from({ length: rnd(100) }, () => ({
            path: "item/" + rnd(75),
            size: rnd(100000),
        }))
        const sizes = loadedBrowseSizes(items)
        const paths = new Set(items.map((item) => item.path))
        const selected = Object.fromEntries(
            Array.from({ length: rnd(100) }, () => [
                "item/" + rnd(120),
                rnd(3) > 0,
            ]),
        )
        const checked = Object.keys(selected).filter((path) => selected[path])
        const expected = checked.filter((path) => paths.has(path))
        const summary = summarizeLoadedSelection(checked, sizes)
        assert.deepEqual(
            summarizeLoadedSelection(checked, sizes, selected),
            summary,
        )
        assert.equal(summary.outsideCount, countOutsideLoaded(checked, paths))
        assert.equal(summary.loadedCount, expected.length)
        assert.equal(summary.unknownCount, 0)
        assert.equal(
            summary.knownBytes,
            expected.reduce((total, path) => total + (sizes.get(path) ?? 0), 0),
        )
        assert.deepEqual(
            keepLoadedSelection(selected, sizes, checked),
            keepLoadedSelection(selected, paths, checked),
        )
        assert.deepEqual(
            removeLoadedSelection(selected, sizes, checked),
            removeLoadedSelection(selected, paths, checked),
        )
    }
})

test("small loaded index uses only own enumerable checked paths from the same large selection", async () => {
    const { loadedBrowseSizes, summarizeLoadedSelection } =
        await import("./browse.ts")
    const selected = Object.assign(Object.create({ inherited: true }), {
        checked: true,
        unchecked: false,
        ...Object.fromEntries(
            Array.from({ length: 100 }, (_, i) => ["outside/" + i, true]),
        ),
    })
    Object.defineProperty(selected, "hidden", { value: true })
    Object.defineProperty(selected, "__proto__", {
        value: true,
        enumerable: true,
    })
    const sizes = loadedBrowseSizes([
        { path: "inherited", size: 1000 },
        { path: "unchecked", size: 1000 },
        { path: "hidden", size: 1000 },
        { path: "checked", size: Number.MAX_SAFE_INTEGER },
        { path: "__proto__", size: 0 },
    ])
    const checked = Object.keys(selected).filter((path) => selected[path])
    assert.deepEqual(summarizeLoadedSelection(checked, sizes, selected), {
        outsideCount: 100,
        loadedCount: 2,
        unknownCount: 0,
        knownBytes: Number.MAX_SAFE_INTEGER,
    })
})

test("loaded filename filter is literal, case-insensitive and canonical Unicode, never path search", async () => {
    const { filterLoadedFilenames } = await import("./browse.ts")
    const items = [
        { path: "hidden/holiday", name: "IMG_001.JPG" },
        { path: "p2", name: "holiday [1].jpg" },
        { path: "p3", name: "Cafe\u0301.PNG" },
        { path: "p4", name: "한글.MOV" },
        { path: "p5", name: "HOLIDAY.mov" },
        { path: "p6", name: undefined as unknown as string },
    ]
    assert.equal(filterLoadedFilenames(items, " \t"), items)
    assert.deepEqual(
        filterLoadedFilenames(items, "  HOLIDAY ").map((i) => i.path),
        ["p2", "p5"],
    )
    assert.deepEqual(
        filterLoadedFilenames(items, "[1]").map((i) => i.path),
        ["p2"],
    )
    assert.deepEqual(
        filterLoadedFilenames(items, "café").map((i) => i.path),
        ["p3"],
    )
    assert.deepEqual(
        filterLoadedFilenames(items, "한글").map((i) => i.path),
        ["p4"],
    )
    assert.deepEqual(filterLoadedFilenames(items, ".*"), [])
    assert.deepEqual(
        items.map((i) => i.path),
        ["hidden/holiday", "p2", "p3", "p4", "p5", "p6"],
    )
})

test("range and scope actions use only filtered shown rows without losing outside selections", async () => {
    const {
        filterLoadedFilenames,
        updateBrowseSelection,
        loadedBrowseSizes,
        summarizeLoadedSelection,
        keepLoadedSelection,
        removeLoadedSelection,
    } = await import("./browse.ts")
    const items = [
        { path: "a", name: "matching A", size: 10 },
        { path: "hidden", name: "unrelated", size: 20 },
        { path: "b", name: "matching B", size: 30 },
    ]
    const shown = filterLoadedFilenames(items, "matching")
    const initial = { outside: true }
    const first = updateBrowseSelection(initial, shown, null, "a", false)
    const range = updateBrowseSelection(
        first.selected,
        shown,
        first.anchor,
        "b",
        true,
    )
    assert.deepEqual(range.selected, { outside: true, a: true, b: true })
    const sizes = loadedBrowseSizes(shown)
    const chosen = Object.keys(range.selected).filter(
        (path) => range.selected[path],
    )
    assert.deepEqual(summarizeLoadedSelection(chosen, sizes, range.selected), {
        outsideCount: 1,
        loadedCount: 2,
        unknownCount: 0,
        knownBytes: 40,
    })
    assert.deepEqual(keepLoadedSelection(range.selected, sizes, chosen), {
        a: true,
        b: true,
    })
    assert.deepEqual(removeLoadedSelection(range.selected, sizes, chosen), {
        outside: true,
    })
})

test("large active filename index is exact and never reused across another snapshot", async () => {
    const { createLoadedFilenameIndex, filterLoadedFilenames } =
        await import("./browse.ts")
    const items = Array.from({ length: 1200 }, (_, i) => ({
        name: (["IMG_", "Cafe\u0301_", "한글_", "[1]_"][i % 4] ?? "") + i,
        path: "asset/" + i,
    }))
    assert.equal(createLoadedFilenameIndex(items.slice(0, 60)), undefined)
    const index = createLoadedFilenameIndex(items)
    assert.ok(index)
    for (const query of ["IMG", "café", "한글", "[1]", "missing", ""]) {
        assert.deepEqual(
            filterLoadedFilenames(items, query, index),
            filterLoadedFilenames(items, query),
        )
    }
    const changed = items.map((item, i) =>
        i === 0 ? { ...item, name: "unique replacement" } : item,
    )
    assert.deepEqual(
        filterLoadedFilenames(changed, "unique replacement", index),
        [changed[0]],
    )
    assert.equal(filterLoadedFilenames(items, "", index), items)
})

test("loaded sorting preserves natural names, stable numeric ties and unknown metadata last", async () => {
    const { sortLoadedMedia, isBrowseSortMode } = await import("./browse.ts")
    const items = [
        { path: "ten", name: "IMG_10.JPG", size: 20, mtime: 30 },
        { path: "unknown", name: "", size: NaN, mtime: Infinity },
        { path: "two", name: "img_2.jpg", size: 10, mtime: 20 },
        { path: "tie", name: "IMG_2.JPG", size: 10, mtime: 20 },
        { path: "zero", name: "IMG_1.JPG", size: 0, mtime: -10 },
        {
            path: "bad",
            name: undefined as unknown as string,
            size: -1,
            mtime: 1.5,
        },
    ]
    const sorted = (mode: Parameters<typeof sortLoadedMedia>[1]) =>
        sortLoadedMedia(items, mode).map((i) => i.path)
    assert.equal(sortLoadedMedia(items, "library"), items)
    assert.deepEqual(sorted("name-asc"), [
        "zero",
        "two",
        "tie",
        "ten",
        "unknown",
        "bad",
    ])
    assert.deepEqual(sorted("name-desc"), [
        "ten",
        "two",
        "tie",
        "zero",
        "unknown",
        "bad",
    ])
    assert.deepEqual(sorted("size-asc"), [
        "zero",
        "two",
        "tie",
        "ten",
        "unknown",
        "bad",
    ])
    assert.deepEqual(sorted("size-desc"), [
        "ten",
        "two",
        "tie",
        "zero",
        "unknown",
        "bad",
    ])
    assert.deepEqual(sorted("date-asc"), [
        "zero",
        "two",
        "tie",
        "ten",
        "unknown",
        "bad",
    ])
    assert.deepEqual(sorted("date-desc"), [
        "ten",
        "two",
        "tie",
        "zero",
        "unknown",
        "bad",
    ])
    assert.deepEqual(
        items.map((i) => i.path),
        ["ten", "unknown", "two", "tie", "zero", "bad"],
    )
    assert.equal(isBrowseSortMode("size-desc"), true)
    assert.equal(isBrowseSortMode("not-a-sort"), false)
})

test("sorted loaded snapshots keep exact stable identity when already ordered and compose with filename scopes", async () => {
    const {
        sortLoadedMedia,
        filterLoadedFilenames,
        updateBrowseSelection,
        loadedBrowseSizes,
        summarizeLoadedSelection,
    } = await import("./browse.ts")
    const items = [
        { path: "a", name: "match 10", size: 30, mtime: 100 },
        { path: "hidden", name: "other", size: 20, mtime: 200 },
        { path: "b", name: "match 2", size: 10, mtime: 300 },
    ]
    assert.equal(sortLoadedMedia(items, "size-desc"), items)
    const ordered = sortLoadedMedia(items, "name-asc")
    const shown = filterLoadedFilenames(ordered, "match")
    assert.deepEqual(
        shown.map((i) => i.path),
        ["b", "a"],
    )
    assert.equal(shown[0], items[2])
    const first = updateBrowseSelection(
        { outside: true },
        shown,
        null,
        "b",
        false,
    )
    const range = updateBrowseSelection(
        first.selected,
        shown,
        first.anchor,
        "a",
        true,
    )
    assert.deepEqual(Object.keys(range.selected), ["outside", "b", "a"])
    const summary = summarizeLoadedSelection(
        Object.keys(range.selected),
        loadedBrowseSizes(shown),
        range.selected,
    )
    assert.deepEqual(summary, {
        outsideCount: 1,
        loadedCount: 2,
        unknownCount: 0,
        knownBytes: 40,
    })
})

test("all loaded order modes match a stable independent reference for seeded missing and duplicate keys", async () => {
    const { sortLoadedMedia } = await import("./browse.ts")
    const collator = new Intl.Collator(undefined, {
        numeric: true,
        sensitivity: "base",
    })
    let seed = 2501
    const rnd = (n: number) => {
        seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0
        return seed % n
    }
    for (let trial = 0; trial < 300; trial++) {
        const items = Array.from({ length: rnd(120) }, (_, i) => ({
            path: "asset/" + i,
            name:
                ["IMG_2", "img_2", "IMG_10", "Cafe\u0301", "café", "한글", ""][
                    rnd(7)
                ] ?? "",
            size:
                [0, 1, 10, 100, NaN, -1, 1.5, Number.MAX_SAFE_INTEGER][
                    rnd(8)
                ] ?? 0,
            mtime:
                [
                    -100,
                    0,
                    100,
                    200,
                    NaN,
                    1.5,
                    Infinity,
                    Number.MAX_SAFE_INTEGER,
                ][rnd(8)] ?? 0,
        }))
        for (const mode of [
            "name-asc",
            "name-desc",
            "date-asc",
            "date-desc",
            "size-asc",
            "size-desc",
        ] as const) {
            const direction = mode.endsWith("-asc") ? 1 : -1
            const value = (item: (typeof items)[number]) => {
                if (mode.startsWith("name"))
                    return item.name.length ? item.name : null
                const n = mode.startsWith("size") ? item.size : item.mtime
                return Number.isSafeInteger(n) &&
                    (!mode.startsWith("size") || n >= 0)
                    ? n
                    : null
            }
            const expected = items
                .map((item, index) => ({ item, index, key: value(item) }))
                .sort((a, b) => {
                    if (a.key === null || b.key === null)
                        return a.key === null
                            ? b.key === null
                                ? a.index - b.index
                                : 1
                            : -1
                    const order =
                        typeof a.key === "string" && typeof b.key === "string"
                            ? collator.compare(a.key, b.key)
                            : Number(a.key) < Number(b.key)
                              ? -1
                              : Number(a.key) > Number(b.key)
                                ? 1
                                : 0
                    return order === 0 ? a.index - b.index : order * direction
                })
                .map((x) => x.item)
            const actual = sortLoadedMedia(items, mode)
            assert.deepEqual(actual, expected)
            assert.equal(
                actual.every((item, i) => item === expected[i]),
                true,
            )
            assert.equal(
                items.every((item, i) => item.path === "asset/" + i),
                true,
            )
        }
    }
})

test("large numeric and homogeneous camera-name sort fast paths exactly preserve stable reference order", async () => {
    const { sortLoadedMedia } = await import("./browse.ts")
    const collator = new Intl.Collator(undefined, {
        numeric: true,
        sensitivity: "base",
    })
    const camera = Array.from({ length: 3500 }, (_, i) => ({
        path: "camera/" + i,
        name:
            i % 113 === 0
                ? ""
                : "IMG_" +
                  String((i * 7919) % 1300).padStart(i % 3 === 0 ? 4 : 1, "0") +
                  ([".JPG", ".HEIC", ".MOV", ""][i % 4] ?? ""),
        size: i % 101 === 0 ? NaN : (i * 7919) % 2000,
        mtime: i % 103 === 0 ? Infinity : ((i * 9871) % 1000) - 500,
    }))
    const mixed = camera.map((item, i) =>
        i === 1
            ? { ...item, name: "VID_9999999999999999.MOV" }
            : i === 2
              ? { ...item, name: "한글_2.JPG" }
              : item,
    )
    for (const items of [camera, mixed]) {
        for (const mode of [
            "name-asc",
            "name-desc",
            "date-asc",
            "date-desc",
            "size-asc",
            "size-desc",
        ] as const) {
            const direction = mode.endsWith("-asc") ? 1 : -1
            const key = (item: (typeof camera)[number]) =>
                mode.startsWith("name")
                    ? item.name || null
                    : mode.startsWith("size")
                      ? Number.isSafeInteger(item.size) && item.size >= 0
                          ? item.size
                          : null
                      : Number.isSafeInteger(item.mtime)
                        ? item.mtime
                        : null
            const expected = items
                .map((item, index) => ({ item, index, key: key(item) }))
                .sort((a, b) => {
                    if (a.key === null || b.key === null)
                        return a.key === null
                            ? b.key === null
                                ? a.index - b.index
                                : 1
                            : -1
                    const order =
                        typeof a.key === "string" && typeof b.key === "string"
                            ? collator.compare(a.key, b.key)
                            : Number(a.key) < Number(b.key)
                              ? -1
                              : Number(a.key) > Number(b.key)
                                ? 1
                                : 0
                    return order === 0 ? a.index - b.index : order * direction
                })
                .map((x) => x.item)
            const actual = sortLoadedMedia(items, mode)
            assert.equal(actual.length, expected.length)
            assert.equal(
                actual.every((item, i) => item === expected[i]),
                true,
                mode,
            )
        }
    }
})

test("large reverse date runs retain original order within equal-date groups", async () => {
    const { sortLoadedMedia } = await import("./browse.ts")
    const items = Array.from({ length: 4096 }, (_, i) => ({
        path: "row/" + i,
        name: "IMG_" + i,
        size: i,
        mtime: Math.floor(i / 4),
    }))
    assert.equal(sortLoadedMedia(items, "date-asc"), items)
    const expected = Array.from({ length: 1024 }, (_, group) =>
        items.slice((1023 - group) * 4, (1024 - group) * 4),
    ).flat()
    const actual = sortLoadedMedia(items, "date-desc")
    assert.equal(
        actual.every((item, i) => item === expected[i]),
        true,
    )
    assert.equal(items[0]?.path, "row/0")
})
