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
        loading: false,
        error: false,
    }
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
        const offset = reset ? 0 : state.items.length
        update(
            reset
                ? { items: [], total: 0, loading: true, error: false }
                : { loading: true, error: false },
        )
        try {
            const page = await fetchPage({
                albumId,
                favoritesOnly,
                offset,
                limit,
            })
            if (current())
                update({
                    total: page.total,
                    items: reset ? page.items : [...state.items, ...page.items],
                })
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
        },
    }
}
