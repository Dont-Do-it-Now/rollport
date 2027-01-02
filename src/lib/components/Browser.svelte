<script lang="ts">
    import { convertFileSrc, invoke } from "@tauri-apps/api/core"
    import { onDestroy, onMount } from "svelte"
    import {
        createBrowseLoader,
        dialogFocusTarget,
        handleBrowseGridKey,
        updateBrowseSelection,
        loadedBrowseSizes,
        summarizeLoadedSelection,
        keepLoadedSelection,
        removeLoadedSelection,
        type BrowseState,
    } from "$lib/browse"
    import { cubicOut } from "svelte/easing"
    import { prefersReducedMotion } from "svelte/motion"
    import { fade, fly } from "svelte/transition"
    import ArrowDownToLine from "@lucide/svelte/icons/arrow-down-to-line"
    import Check from "@lucide/svelte/icons/check"
    import Heart from "@lucide/svelte/icons/heart"
    import LoaderCircle from "@lucide/svelte/icons/loader-circle"
    import Video from "@lucide/svelte/icons/video"
    import X from "@lucide/svelte/icons/x"
    import Button from "$lib/components/Button.svelte"
    import {
        count,
        size,
        tell,
        type AlbumInfo,
        type BrowsePage,
    } from "$lib/flow"

    let {
        udid,
        albums = [],
        onclose,
    }: {
        udid: string
        albums: AlbumInfo[]
        onclose: () => void
    } = $props()

    const PAGE_SIZE = 60
    const still = $derived(prefersReducedMotion.current)

    let activeAlbum = $state<number | null>(null)
    let favoritesOnly = $state(false)
    const albumAvailable = $derived(
        activeAlbum === null ||
            albums.some((album) => album.id === activeAlbum),
    )
    let browse = $state<BrowseState>({
        items: [],
        total: 0,
        nextOffset: 0,
        loading: false,
        error: false,
    })
    const items = $derived(browse.items)
    const total = $derived(browse.total)
    const remaining = $derived(Math.max(0, total - browse.nextOffset))
    const loading = $derived(browse.loading)
    let selected = $state<Record<string, boolean>>({})
    let selectionAnchor = $state<string | null>(null)

    const selectedPaths = $derived(
        Object.keys(selected).filter((path) => selected[path]),
    )
    const loadedPaths = $derived(loadedBrowseSizes(items))
    const selectionSummary = $derived(
        summarizeLoadedSelection(selectedPaths, loadedPaths, selected),
    )
    const outsideSelected = $derived(selectionSummary.outsideCount)
    const thumb = (path: string) => convertFileSrc(`${udid}${path}`, "thumb")

    const loader = createBrowseLoader(
        (query) => invoke<BrowsePage>("browse_media", query),
        (snapshot) => (browse = snapshot),
        PAGE_SIZE,
    )
    let dialog: HTMLDivElement
    let closeButton: HTMLButtonElement
    let selectLoadedButton: HTMLButtonElement
    let opener: HTMLElement | null = null
    onMount(() => {
        opener =
            document.activeElement instanceof HTMLElement
                ? document.activeElement
                : null
        closeButton?.focus()
    })
    onDestroy(() => {
        loader.dispose()
        if (opener?.isConnected) opener.focus({ preventScroll: true })
    })

    function handleDialogKey(event: KeyboardEvent) {
        if (event.defaultPrevented) return
        if (event.key === "Escape") {
            event.preventDefault()
            onclose()
            return
        }
        if (event.key !== "Tab") return
        const { handled, target } = dialogFocusTarget(
            dialog,
            document.activeElement,
            event.shiftKey,
        )
        if (handled) {
            event.preventDefault()
            target?.focus()
        }
    }

    const load = (reset: boolean) => {
        if (reset) selectionAnchor = null
        return loader.load(reset, activeAlbum, favoritesOnly, albumAvailable)
    }

    $effect(() => {
        void activeAlbum
        void favoritesOnly
        void albumAvailable
        void load(true)
    })

    function toggle(path: string, extend = false) {
        const result = updateBrowseSelection(
            selected,
            items,
            selectionAnchor,
            path,
            extend,
        )
        selected = result.selected
        selectionAnchor = result.anchor
    }

    function selectLoaded() {
        const next: Record<string, boolean> = { ...selected }
        for (const item of items)
            Object.defineProperty(next, item.path, {
                value: true,
                writable: true,
                configurable: true,
                enumerable: true,
            })
        selected = next
        selectionAnchor = null
    }

    function deselectLoaded() {
        if (loading || selectedPaths.length === outsideSelected) return
        selected = removeLoadedSelection(selected, loadedPaths, selectedPaths)
        selectionAnchor = null
        // The deselect button becomes disabled; keep keyboard focus in the
        // selection toolbar instead of leaving it on an unavailable control.
        selectLoadedButton?.focus({ preventScroll: true })
    }

    function clearSelection() {
        selected = {}
        selectionAnchor = null
    }

    function deselectOutsideLoaded() {
        if (loading || outsideSelected === 0) return
        selected = keepLoadedSelection(selected, loadedPaths, selectedPaths)
        selectionAnchor = null
    }

    function importSelected() {
        if (selectedPaths.length === 0) return
        tell("start_selected_import", { paths: selectedPaths })
        onclose()
    }
</script>

<svelte:window onkeydown={handleDialogKey} />

<button
    type="button"
    aria-label="Close browser"
    tabindex="-1"
    onclick={onclose}
    transition:fade={{ duration: still ? 0 : 200, easing: cubicOut }}
    class="fixed inset-0 z-40 cursor-default bg-canvas/70 backdrop-blur-[2px]"
></button>

<div
    bind:this={dialog}
    role="dialog"
    aria-modal="true"
    aria-label="Browse iPhone library"
    transition:fly={{ y: 12, duration: still ? 0 : 240, easing: cubicOut }}
    class="fixed inset-3 z-50 flex flex-col overflow-hidden rounded-2xl border border-line bg-canvas shadow-2xl"
>
    <div class="flex items-center gap-2 border-b border-line px-4 py-3">
        <p class="text-sm font-semibold">Browse library</p>
        <span class="text-xs text-muted tabular-nums">
            {count(total)} items
        </span>
        <div class="ml-auto flex items-center gap-1.5">
            <button
                type="button"
                aria-pressed={favoritesOnly}
                onclick={() => (favoritesOnly = !favoritesOnly)}
                class="flex h-7 items-center gap-1.5 rounded-full border px-2.5 text-xs transition-colors {favoritesOnly
                    ? 'border-ink bg-ink text-canvas'
                    : 'border-line text-muted hover:bg-element'}"
            >
                <Heart size={12} aria-hidden="true" />
                Favorites
            </button>
            <button
                type="button"
                bind:this={closeButton}
                onclick={onclose}
                aria-label="Close"
                class="grid size-7 place-items-center rounded-full text-muted transition-colors hover:bg-element hover:text-ink"
            >
                <X size={15} aria-hidden="true" />
            </button>
        </div>
    </div>

    {#if albums.length > 0 || activeAlbum !== null}
        <div
            class="flex gap-1.5 overflow-x-auto border-b border-line px-4 py-2"
        >
            <button
                type="button"
                aria-pressed={activeAlbum === null}
                onclick={() => (activeAlbum = null)}
                class="shrink-0 rounded-full px-3 py-1 text-xs font-medium transition-colors {activeAlbum ===
                null
                    ? 'bg-ink text-canvas'
                    : 'bg-subtle text-muted hover:bg-element'}"
            >
                All
            </button>
            {#each albums as album (album.id)}
                <button
                    type="button"
                    aria-pressed={activeAlbum === album.id}
                    onclick={() => (activeAlbum = album.id)}
                    class="shrink-0 rounded-full px-3 py-1 text-xs font-medium transition-colors {activeAlbum ===
                    album.id
                        ? 'bg-ink text-canvas'
                        : 'bg-subtle text-muted hover:bg-element'}"
                >
                    {album.name} ({album.count})
                </button>
            {/each}
        </div>
    {/if}

    <div class="min-h-0 flex-1 overflow-y-auto p-3">
        {#if !albumAvailable}
            <div
                class="grid h-full place-items-center text-xs text-muted"
                role="status"
            >
                This album is no longer available. Choose All or another album.
            </div>
        {:else if items.length === 0 && loading}
            <div class="grid h-full place-items-center text-muted">
                <LoaderCircle
                    size={22}
                    class="animate-spin motion-reduce:animate-none"
                    aria-hidden="true"
                />
            </div>
        {:else if items.length === 0 && browse.error}
            <div
                class="flex h-full flex-col items-center justify-center gap-3 text-xs text-muted"
            >
                Could not load the library.
                <Button variant="secondary" onclick={() => load(true)}
                    >Try again</Button
                >
            </div>
        {:else if items.length === 0}
            <div class="grid h-full place-items-center text-xs text-muted">
                No matching media found.
            </div>
        {:else}
            <div class="grid grid-cols-4 gap-2 sm:grid-cols-5">
                {#each items as item, itemIndex (item.path)}
                    {@const checked = selected[item.path] === true}
                    <button
                        type="button"
                        aria-pressed={checked}
                        aria-keyshortcuts="ArrowLeft ArrowRight ArrowUp ArrowDown Home End Control+Home Control+End"
                        onkeydown={(event) =>
                            handleBrowseGridKey(event, itemIndex)}
                        onclick={(event) => toggle(item.path, event.shiftKey)}
                        title={`${item.name} · ${size(item.size)}`}
                        class="group relative aspect-square overflow-hidden rounded-lg border bg-subtle transition-all {checked
                            ? 'border-ink ring-2 ring-ink/30'
                            : 'border-line hover:border-edge'}"
                    >
                        <img
                            src={thumb(item.path)}
                            alt={item.name}
                            loading="lazy"
                            class="h-full w-full object-cover transition-transform duration-200 group-hover:scale-[1.03]"
                        />
                        <span
                            class="absolute top-1.5 right-1.5 grid size-5 place-items-center rounded-full border transition-colors {checked
                                ? 'border-ink bg-ink text-canvas'
                                : 'border-white/70 bg-black/35 text-transparent'}"
                        >
                            <Check
                                size={11}
                                strokeWidth={3}
                                aria-hidden="true"
                            />
                        </span>
                        <div
                            class="pointer-events-none absolute right-1.5 bottom-1.5 left-1.5 flex items-center gap-1"
                        >
                            {#if item.favorite}
                                <span
                                    class="grid size-4 place-items-center rounded-full bg-black/55 text-white"
                                >
                                    <Heart
                                        size={9}
                                        fill="currentColor"
                                        aria-hidden="true"
                                    />
                                </span>
                            {/if}
                            {#if item.isVideo}
                                <span
                                    class="grid size-4 place-items-center rounded-full bg-black/55 text-white"
                                >
                                    <Video size={9} aria-hidden="true" />
                                </span>
                            {/if}
                        </div>
                    </button>
                {/each}
            </div>

            {#if remaining > 0}
                <div class="mt-3 flex justify-center">
                    <Button
                        variant="secondary"
                        disabled={loading}
                        onclick={() => load(false)}
                    >
                        {loading
                            ? "Loading…"
                            : browse.error
                              ? "Could not load more · Try again"
                              : `Load more (${count(remaining)})`}
                    </Button>
                </div>
            {/if}
        {/if}
    </div>

    <div
        class="flex flex-wrap items-center gap-2 border-t border-line px-4 py-3"
    >
        <button
            type="button"
            bind:this={selectLoadedButton}
            onclick={selectLoaded}
            disabled={items.length === 0}
            class="text-xs font-medium text-muted hover:text-ink disabled:opacity-50"
        >
            Select loaded
        </button>
        <button
            type="button"
            onclick={deselectLoaded}
            disabled={loading || selectedPaths.length === outsideSelected}
            class="text-xs font-medium text-muted hover:text-ink disabled:opacity-50"
        >
            Deselect loaded
        </button>
        {#if selectedPaths.length > 0}
            <button
                type="button"
                onclick={clearSelection}
                class="text-xs font-medium text-muted hover:text-ink"
            >
                Clear
            </button>
        {/if}
        {#if outsideSelected > 0 && outsideSelected < selectedPaths.length}
            <button
                type="button"
                onclick={deselectOutsideLoaded}
                disabled={loading}
                class="text-xs font-medium text-muted hover:text-ink disabled:opacity-50"
            >
                Deselect outside view
            </button>
        {/if}
        <span class="text-xs text-muted"
            >Arrow keys to move. Shift-click to select a loaded range.</span
        >
        <div class="ml-auto flex items-center gap-2">
            <div
                aria-live="polite"
                aria-atomic="true"
                class="text-xs text-muted tabular-nums"
            >
                <span>{count(selectedPaths.length)} selected</span>
                {#if !loading && selectionSummary.loadedCount > 0}
                    <span
                        title="Reported source sizes of loaded selected items; export size may differ."
                    >
                        · {#if selectionSummary.knownBytes === null || selectionSummary.unknownCount === selectionSummary.loadedCount}
                            Loaded source size unavailable
                        {:else if selectionSummary.unknownCount > 0}
                            {size(selectionSummary.knownBytes)} known loaded source
                            size · {count(selectionSummary.unknownCount)}
                            {selectionSummary.unknownCount === 1
                                ? "size"
                                : "sizes"} unavailable
                        {:else}
                            {size(selectionSummary.knownBytes)} loaded source size
                        {/if}
                    </span>
                {/if}
                {#if outsideSelected > 0}
                    {#if loading}<span>
                            · view loading; selection retained</span
                        >
                    {:else}<span>
                            · {count(outsideSelected)} outside loaded view</span
                        >{/if}
                {/if}
            </div>
            <Button
                variant="main"
                disabled={selectedPaths.length === 0}
                onclick={importSelected}
            >
                <ArrowDownToLine size={14} aria-hidden="true" />
                Import selected
            </Button>
        </div>
    </div>
</div>
