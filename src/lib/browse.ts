import type { BrowseItem, BrowsePage } from "./flow.ts"

export type BrowseQuery = {
    albumId: number | null
    favoritesOnly: boolean
    offset: number
    limit: number
}

export type BrowseState = {
    items: BrowseItem[]
    total: number
    nextOffset: number
    loading: boolean
    error: boolean
}

export function createBrowseLoader(
    fetchPage: (query: BrowseQuery) => Promise<BrowsePage>,
    publish: (state: BrowseState) => void,
    limit: number,
) {
    let state: BrowseState = {
        items: [],
        total: 0,
        nextOffset: 0,
        loading: false,
        error: false,
    }
    const indexByPath = new Map<string, number>()
    const update = (change: Partial<BrowseState>) => {
        state = { ...state, ...change }
        publish(state)
    }

    // Every reset supersedes the current request, including a load-more.
    // Older promises can settle later but must not publish or clear loading.
    let generation = 0
    let disposed = false
    let activeQuery: Pick<BrowseQuery, "albumId" | "favoritesOnly"> | null =
        null

    async function load(
        reset: boolean,
        albumId: number | null,
        favoritesOnly: boolean,
        albumAvailable = true,
    ) {
        if (disposed) return
        // The selected album can disappear from the current library while
        // a browse page is pending. Invalidate its cursor and visible rows
        // without silently broadening the explicitly selected album to All.
        if (albumId !== null && !albumAvailable) {
            generation++
            activeQuery = null
            indexByPath.clear()
            update({
                items: [],
                total: 0,
                nextOffset: 0,
                loading: false,
                error: false,
            })
            return
        }
        // A paging cursor belongs to one query. A filter change between the
        // UI's reset and load-more calls must never reuse the old cursor or
        // leave a pending request for the previous query in control.
        const restart =
            reset ||
            activeQuery?.albumId !== albumId ||
            activeQuery?.favoritesOnly !== favoritesOnly
        if (!restart && state.loading) return
        if (restart) activeQuery = { albumId, favoritesOnly }

        const request = ++generation
        const current = () => !disposed && request === generation
        const offset = restart ? 0 : state.nextOffset
        if (restart) indexByPath.clear()
        update(
            restart
                ? {
                      items: [],
                      total: 0,
                      nextOffset: 0,
                      loading: true,
                      error: false,
                  }
                : { loading: true, error: false },
        )
        try {
            const page = await fetchPage({
                albumId,
                favoritesOnly,
                offset,
                limit,
            })
            if (current()) {
                // Rust publishes a bounded page from one library snapshot.
                // Reject impossible counts before touching the cursor or index;
                // a shorter non-empty page and a library shrink remain valid.
                if (
                    page.offset !== offset ||
                    !Number.isSafeInteger(page.total) ||
                    page.total < 0 ||
                    !Number.isSafeInteger(page.limit) ||
                    page.limit <= 0 ||
                    !Array.isArray(page.items) ||
                    page.items.length > page.limit ||
                    (Number.isSafeInteger(limit) &&
                        limit > 0 &&
                        page.items.length > limit) ||
                    page.items.length > Math.max(0, page.total - offset) ||
                    (!page.items.length && offset < page.total)
                )
                    throw new Error("Incomplete browse page")
                // The library can change between pages. Keep unique path keys,
                // but advance the backend cursor by the raw page length.
                const merged = state.items.slice()
                // Stage new indices until the entire page is processed. A malformed
                // later item must not corrupt the index for a retry.
                const newIndices = new Map<string, number>()
                for (const item of page.items) {
                    if (typeof item?.path !== "string" || !item.path.length)
                        throw new Error("Invalid browse item path")
                    const known =
                        indexByPath.get(item.path) ?? newIndices.get(item.path)
                    if (known !== undefined) merged[known] = item
                    else {
                        newIndices.set(item.path, merged.length)
                        merged.push(item)
                    }
                }
                for (const [path, index] of newIndices)
                    indexByPath.set(path, index)
                update({
                    total: page.total,
                    nextOffset: offset + page.items.length,
                    items: merged,
                })
            }
        } catch {
            if (current()) update({ error: true })
        } finally {
            if (current()) update({ loading: false })
        }
    }

    return {
        load,
        dispose() {
            disposed = true
            generation++
            indexByPath.clear()
        },
    }
}

// Return only wrap targets; ordinary Tab movement is left to the browser.
// Independent modal behavior compared with Radix Dialog focus scope (MIT).
// https://github.com/radix-ui/primitives/blob/c86dc05ec93f24ef1a1475d551124abd7335365a/packages/react/dialog/src/dialog.tsx
const dialogFocusable =
    'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])'

export function dialogFocusTarget(
    dialog: HTMLElement,
    active: Element | null,
    reverse: boolean,
): { handled: boolean; target: HTMLElement | null } {
    const candidates = dialog.querySelectorAll<HTMLElement>(dialogFocusable)
    const visible = (element: HTMLElement) =>
        element.tabIndex >= 0 && element.getClientRects().length > 0
    const boundary = (fromEnd: boolean) => {
        for (let i = 0; i < candidates.length; i++) {
            const element = candidates[fromEnd ? candidates.length - 1 - i : i]
            if (element && visible(element)) return element
        }
        return null
    }

    // No need to measure every loaded thumbnail to discover a wrap edge.
    // Check the edge in the direction of travel, then the current element;
    // measure the other edge only when focus needs to be redirected.
    const edge = boundary(!reverse)
    if (!edge) return { handled: true, target: null }
    if (
        active === edge ||
        !active ||
        active === dialog ||
        !dialog.contains(active) ||
        !active.matches(dialogFocusable) ||
        !visible(active as HTMLElement)
    )
        return { handled: true, target: boundary(reverse) }
    return { handled: false, target: null }
}

// Loaded-item range selection as independently compared with Immich's timeline.
// https://github.com/immich-app/immich/blob/9fb8ce76f51f86d7d84e876dc7628e8fc3f00278/web/src/lib/components/timeline/Timeline.svelte
// Only currently loaded rows participate; never fetch or select invisible media.
export function updateBrowseSelection(
    selected: Record<string, boolean>,
    loaded: readonly Pick<BrowseItem, "path">[],
    anchor: string | null,
    target: string,
    extend: boolean,
): { selected: Record<string, boolean>; anchor: string | null } {
    const targetIndex = loaded.findIndex((item) => item.path === target)
    if (targetIndex < 0) return { selected, anchor }
    const start =
        extend && anchor !== null
            ? loaded.findIndex((item) => item.path === anchor)
            : -1
    if (start >= 0) {
        const next = { ...selected }
        for (
            let i = Math.min(start, targetIndex);
            i <= Math.max(start, targetIndex);
            i++
        ) {
            const item = loaded[i]
            if (item)
                Object.defineProperty(next, item.path, {
                    value: true,
                    writable: true,
                    configurable: true,
                    enumerable: true,
                })
        }
        return { selected: next, anchor }
    }
    const checked = selected[target] !== true
    return {
        selected: { ...selected, [target]: checked },
        anchor: checked ? target : null,
    }
}

export const browseSortOptions = [
    { value: "library", label: "Library order" },
    { value: "name-asc", label: "Name A–Z" },
    { value: "name-desc", label: "Name Z–A" },
    { value: "date-desc", label: "Date newest" },
    { value: "date-asc", label: "Date oldest" },
    { value: "size-desc", label: "Size largest" },
    { value: "size-asc", label: "Size smallest" },
] as const

export type BrowseSortMode = (typeof browseSortOptions)[number]["value"]

export function isBrowseSortMode(value: string): value is BrowseSortMode {
    return browseSortOptions.some((option) => option.value === value)
}

function numericOrder(
    keys: Float64Array,
    direction: number,
    tie?: (a: number, b: number) => number,
): Uint32Array {
    const order = new Uint32Array(keys.length)
    for (let i = 0; i < order.length; i++) order[i] = i
    order.sort((a, b) => {
        const x = keys[a]!
        const y = keys[b]!
        if (x < y) return -direction
        if (x > y) return direction
        if (x === y) return tie?.(a, b) || a - b
        // NaN represents unknown metadata; unknowns always sort last.
        return Number.isNaN(x) ? (Number.isNaN(y) ? a - b : 1) : -1
    })
    return order
}

function rowsInOrder<T>(items: readonly T[], order: Uint32Array): readonly T[] {
    const sorted = new Array<T>(order.length)
    for (let i = 0; i < order.length; i++) sorted[i] = items[order[i]!]!
    return sorted
}

function asciiDigit(unit: number): boolean {
    return unit >= 48 && unit <= 57
}

// Camera filenames often share a prefix followed by one ASCII number,
// with possibly different extensions. Recognize this narrow case, using
// the locale comparator only for equal numbers and to verify final order.
function cameraNameKeys<T extends Pick<BrowseItem, "name">>(
    items: readonly T[],
): Float64Array | null {
    // Most mixed-prefix collections fail quickly; do that check before
    // allocating any large temporary key array.
    let prefix: string | null = null
    for (let i = 0; i < Math.min(items.length, 32); i++) {
        const name = items[i]!.name
        if (typeof name !== "string" || !name.length) continue
        if (prefix === null) {
            let start = 0
            while (start < name.length && !asciiDigit(name.charCodeAt(start)))
                start++
            if (start === name.length) return null
            prefix = name.slice(0, start)
        }
        if (
            !name.startsWith(prefix) ||
            !asciiDigit(name.charCodeAt(prefix.length))
        )
            return null
    }
    if (prefix === null) return null
    const keys = new Float64Array(items.length)
    for (let i = 0; i < items.length; i++) {
        const name = items[i]!.name
        if (typeof name !== "string" || !name.length) {
            keys[i] = NaN
            continue
        }
        if (!name.startsWith(prefix)) return null
        const start = prefix.length
        let end = start
        let number = 0
        while (end < name.length && asciiDigit(name.charCodeAt(end))) {
            // Up to 15 ASCII digits are always exactly representable.
            if (end - start === 15) return null
            number = number * 10 + name.charCodeAt(end) - 48
            end++
        }
        if (end === start) return null
        for (let j = end; j < name.length; j++)
            if (asciiDigit(name.charCodeAt(j))) return null
        keys[i] = number
    }
    return keys
}

// Only reorder rows already loaded by the browse view. Stable ties retain
// library order; unknown metadata sorts last in either direction.
export function sortLoadedMedia<
    T extends Pick<BrowseItem, "name" | "size" | "mtime">,
>(items: readonly T[], mode: BrowseSortMode): readonly T[] {
    if (mode === "library" || items.length < 2) return items
    const direction = mode.endsWith("-asc") ? 1 : -1
    let compare: (a: T, b: T) => number
    let numericKey: "size" | "mtime" | null = null
    if (mode === "name-asc" || mode === "name-desc") {
        const collator = new Intl.Collator(undefined, {
            numeric: true,
            sensitivity: "base",
        })
        compare = (a, b) => {
            const aKnown = typeof a.name === "string" && a.name.length > 0
            const bKnown = typeof b.name === "string" && b.name.length > 0
            if (!aKnown || !bKnown) return aKnown ? -1 : bKnown ? 1 : 0
            return direction * collator.compare(a.name, b.name)
        }
    } else {
        const bySize = mode === "size-asc" || mode === "size-desc"
        const key = bySize ? "size" : "mtime"
        numericKey = key
        const known = (value: number) =>
            Number.isSafeInteger(value) && (!bySize || value >= 0)
        compare = (a, b) => {
            const x = a[key]
            const y = b[key]
            const xKnown = known(x)
            const yKnown = known(y)
            if (!xKnown || !yKnown) return xKnown ? -1 : yKnown ? 1 : 0
            return x === y ? 0 : x < y ? -direction : direction
        }
    }

    // The backend already returns date-sorted rows in many views. Avoid
    // even allocating a new array if the requested order is already true.
    let ordered = true
    for (let i = 1; i < items.length; i++) {
        if (compare(items[i - 1]!, items[i]!) > 0) {
            ordered = false
            break
        }
    }
    if (ordered) return items

    // Small pages are already cheap to sort with the ordinary comparator.
    // On a large unsorted page, validate numeric metadata just once, then
    // sort compact indices rather than repeatedly loading object properties.
    if (items.length >= 2048) {
        // Native stable sort is efficient on nearly monotonic runs (notably
        // reversing backend date order). Sample adjacent comparisons before
        // paying for a temporary index intended for shuffled data.
        let ascending = 0
        let descending = 0
        const stride = Math.max(1, Math.floor((items.length - 1) / 64))
        for (let i = 1; i < items.length; i += stride) {
            const relation = compare(items[i - 1]!, items[i]!)
            if (relation < 0) ascending++
            else if (relation > 0) descending++
        }
        if (ascending < 4 || descending < 4) return items.slice().sort(compare)

        if (numericKey !== null) {
            const keys = new Float64Array(items.length)
            for (let i = 0; i < items.length; i++) {
                const value = items[i]![numericKey]
                keys[i] =
                    Number.isSafeInteger(value) &&
                    (numericKey !== "size" || value >= 0)
                        ? value
                        : NaN
            }
            return rowsInOrder(items, numericOrder(keys, direction))
        }

        const keys = cameraNameKeys(items)
        if (keys !== null) {
            const order = numericOrder(keys, direction, (a, b) =>
                compare(items[a]!, items[b]!),
            )
            let matches = true
            for (let i = 1; i < order.length; i++) {
                const before = order[i - 1]!
                const after = order[i]!
                const relation = compare(items[before]!, items[after]!)
                if (relation > 0 || (relation === 0 && before > after)) {
                    matches = false
                    break
                }
            }
            if (matches) return rowsInOrder(items, order)
        }
    }
    return items.slice().sort(compare)
}

function foldFilename(name: string): string | null {
    if (typeof name !== "string") return null
    return name.normalize("NFC").toLowerCase()
}

type LoadedFilenameIndex<T> = {
    readonly source: readonly T[]
    readonly names: readonly (string | null)[]
}

// Large active filters reuse folded metadata, not images or additional paths.
// Small pages need no retained cache; clearing the filter releases the index.
export function createLoadedFilenameIndex<T extends Pick<BrowseItem, "name">>(
    items: readonly T[],
): LoadedFilenameIndex<T> | undefined {
    if (items.length < 1024) return undefined
    return {
        source: items,
        names: items.map((item) => foldFilename(item.name)),
    }
}

// Local, literal filter of metadata already loaded by the browse view.
export function filterLoadedFilenames<T extends Pick<BrowseItem, "name">>(
    items: readonly T[],
    query: string,
    index?: LoadedFilenameIndex<T>,
): readonly T[] {
    const needle = query.trim().normalize("NFC").toLowerCase()
    if (!needle) return items
    // Never use folded names from a different page snapshot.
    if (index?.source === items)
        return items.filter((_, i) => index.names[i]?.includes(needle))
    return items.filter((item) => foldFilename(item.name)?.includes(needle))
}

// One path index replaces the browser's previous path-only set. Sizes
// are source metadata for loaded items, never a promise of export size.
export function loadedBrowseSizes(
    items: readonly Pick<BrowseItem, "path" | "size">[],
): Map<string, number | null> {
    const sizes = new Map<string, number | null>()
    for (const item of items) {
        const bytes = item.size
        sizes.set(
            item.path,
            Number.isSafeInteger(bytes) && bytes >= 0 ? bytes : null,
        )
    }
    return sizes
}

export function summarizeLoadedSelection(
    selectedPaths: readonly string[],
    loadedSizes: ReadonlyMap<string, number | null>,
    selected?: Readonly<Record<string, boolean>>,
): {
    outsideCount: number
    loadedCount: number
    unknownCount: number
    knownBytes: number | null
} {
    let loadedCount = 0
    let unknownCount = 0
    let totalBytes = 0
    function include(bytes: number | null) {
        loadedCount++
        if (bytes === null) unknownCount++
        else totalBytes += bytes
    }
    // When a large cross-album selection is shown in a small loaded view,
    // the caller's selected record and paths are the same current snapshot.
    // Walk the smaller index rather than every offscreen selected path.
    if (selected !== undefined && loadedSizes.size < selectedPaths.length) {
        for (const [path, bytes] of loadedSizes)
            if (
                selected[path] === true &&
                Object.prototype.propertyIsEnumerable.call(selected, path)
            )
                include(bytes)
    } else {
        for (const path of selectedPaths) {
            // Invalid sizes are stored as null, so undefined means absent.
            const bytes = loadedSizes.get(path)
            if (bytes !== undefined) include(bytes)
        }
    }
    return {
        outsideCount: selectedPaths.length - loadedCount,
        loadedCount,
        unknownCount,
        // All included sizes are nonnegative safe integers. Once the running
        // sum exceeds the safe range it cannot become safe again, so only
        // validate the aggregate once instead of on every selected item.
        knownBytes: Number.isSafeInteger(totalBytes) ? totalBytes : null,
    }
}

export function countOutsideLoaded(
    selectedPaths: readonly string[],
    loadedPaths: Pick<ReadonlySet<string>, "has">,
): number {
    let outside = 0
    for (const path of selectedPaths) if (!loadedPaths.has(path)) outside++
    return outside
}

export function keepLoadedSelection(
    selected: Record<string, boolean>,
    loadedPaths: Pick<ReadonlySet<string>, "has">,
    selectedPaths?: readonly string[],
): Record<string, boolean> {
    return filterLoadedSelection(selected, loadedPaths, true, selectedPaths)
}

// Remove only the loaded selection and retain the checked paths collected
// across other albums/filters/pages. Do not alter or load media.
export function removeLoadedSelection(
    selected: Record<string, boolean>,
    loadedPaths: Pick<ReadonlySet<string>, "has">,
    selectedPaths?: readonly string[],
): Record<string, boolean> {
    return filterLoadedSelection(selected, loadedPaths, false, selectedPaths)
}

function filterLoadedSelection(
    selected: Record<string, boolean>,
    loadedPaths: Pick<ReadonlySet<string>, "has">,
    keepLoaded: boolean,
    selectedPaths?: readonly string[],
): Record<string, boolean> {
    // The browser already derives an ordered list of selected own paths
    // for its count and outside-view status. Reuse that snapshot rather
    // than allocate entries for every previous toggle (including false).
    // Small selections are already cheap in V8's native entries path.
    // Keep that path below the measured large-selection crossover.
    if (selectedPaths !== undefined && selectedPaths.length >= 1024) {
        const kept: [string, boolean][] = []
        for (const path of selectedPaths)
            if (
                Object.prototype.propertyIsEnumerable.call(selected, path) &&
                selected[path] === true &&
                loadedPaths.has(path) === keepLoaded
            )
                kept.push([path, true])
        return Object.fromEntries(kept)
    }
    return Object.fromEntries(
        Object.entries(selected).filter(
            ([path, checked]) =>
                checked === true && loadedPaths.has(path) === keepLoaded,
        ),
    )
}

// Supplemental keyboard navigation for the loaded thumbnail layout. Keep
// native button focus/activation and the dialog's existing Tab behavior.
// Independently compared with Radix roving focus (MIT) and W3C layout grids:
// https://github.com/radix-ui/primitives/blob/c86dc05ec93f24ef1a1475d551124abd7335365a/packages/react/roving-focus/src/roving-focus-group.tsx
// https://www.w3.org/WAI/ARIA/apg/patterns/grid/
export function browseGridIndex(
    index: number,
    count: number,
    columns: number,
    key: string,
    wholeGrid = false,
    rtl = false,
): number | null {
    if (
        !Number.isSafeInteger(index) ||
        !Number.isSafeInteger(count) ||
        !Number.isSafeInteger(columns) ||
        columns < 1 ||
        index < 0 ||
        index >= count
    )
        return null
    if (wholeGrid && key !== "Home" && key !== "End") return null
    const rowStart = index - (index % columns)
    switch (key) {
        case "ArrowLeft":
            return Math.max(0, Math.min(count - 1, index + (rtl ? 1 : -1)))
        case "ArrowRight":
            return Math.max(0, Math.min(count - 1, index + (rtl ? -1 : 1)))
        case "ArrowUp":
            return index >= columns ? index - columns : index
        case "ArrowDown":
            return index + columns < count ? index + columns : index
        case "Home":
            return wholeGrid ? 0 : rowStart
        case "End":
            return wholeGrid
                ? count - 1
                : Math.min(count - 1, rowStart + columns - 1)
        default:
            return null
    }
}

export function handleBrowseGridKey(event: KeyboardEvent, index: number): void {
    if (
        event.defaultPrevented ||
        event.altKey ||
        event.metaKey ||
        event.shiftKey ||
        ![
            "ArrowLeft",
            "ArrowRight",
            "ArrowUp",
            "ArrowDown",
            "Home",
            "End",
        ].includes(event.key) ||
        (event.ctrlKey && event.key !== "Home" && event.key !== "End")
    )
        return

    const button = event.currentTarget as HTMLButtonElement | null
    const grid = button?.parentElement
    if (!grid || grid.children.item(index) !== button) return

    // The CSS grid has four or five simple tracks. Read its resolved track
    // sizes at key time so resizing never leaves a stale column count.
    // Don't scan or measure thousands of individual thumbnails.
    const style = getComputedStyle(grid)
    const tracks = style.gridTemplateColumns.trim().split(/\s+/)
    if (!tracks.every((track) => /^\d+(?:\.\d+)?px$/.test(track))) return

    const next = browseGridIndex(
        index,
        grid.children.length,
        tracks.length,
        event.key,
        event.ctrlKey,
        style.direction === "rtl",
    )
    if (next === null) return
    const target = grid.children.item(next)
    if (!(target instanceof HTMLElement)) return
    event.preventDefault()
    if (target !== button) target.focus()
}
