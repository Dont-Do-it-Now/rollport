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

    async function load(
        reset: boolean,
        albumId: number | null,
        favoritesOnly: boolean,
    ) {
        if (disposed || (!reset && state.loading)) return

        const request = ++generation
        const current = () => !disposed && request === generation
        const offset = reset ? 0 : state.nextOffset
        if (reset) indexByPath.clear()
        update(
            reset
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
                if (
                    page.offset !== offset ||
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
export function dialogFocusTarget(
    activeIndex: number,
    count: number,
    reverse: boolean,
): number | null {
    if (count <= 0) return null
    if (activeIndex < 0) return reverse ? count - 1 : 0
    if (reverse && activeIndex === 0) return count - 1
    if (!reverse && activeIndex === count - 1) return 0
    return null
}
