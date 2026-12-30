<script lang="ts">
    import { invoke } from "@tauri-apps/api/core"
    import Check from "@lucide/svelte/icons/check"
    import FolderPlus from "@lucide/svelte/icons/folder-plus"
    import LoaderCircle from "@lucide/svelte/icons/loader-circle"
    import Trash2 from "@lucide/svelte/icons/trash-2"
    import Upload from "@lucide/svelte/icons/upload"
    import Button from "$lib/components/Button.svelte"
    import { size } from "$lib/flow"

    type UploadReport = {
        uploaded: number
        failed: number
        bytes: number
        remoteDir: string
        firstError: string | null
    }

    let {
        connected,
        phoneName,
    }: {
        connected: boolean
        phoneName: string
    } = $props()

    let paths = $state<string[]>([])
    let remoteDir = $state("/Rollport")
    let sending = $state(false)
    let error = $state("")
    let report = $state<UploadReport | null>(null)

    const fileName = (full: string) => full.split(/[\\/]/).pop() ?? full

    async function pickFiles() {
        error = ""
        report = null
        try {
            const picked = await invoke<string[]>("pick_files_to_send")
            if (picked.length === 0) return
            const seen = new Set(paths)
            paths = [...paths, ...picked.filter((p) => !seen.has(p))]
        } catch (err) {
            error = String(err)
        }
    }

    function removeAt(index: number) {
        paths = paths.filter((_, i) => i !== index)
    }

    async function send() {
        if (!connected || paths.length === 0 || sending) return
        sending = true
        error = ""
        report = null
        try {
            const result = await invoke<UploadReport>("send_files_to_phone", {
                paths,
                remoteDir,
            })
            report = result
            if (result.failed === 0) {
                paths = []
            }
        } catch (err) {
            error = String(err)
        } finally {
            sending = false
        }
    }
</script>

<div class="flex w-full max-w-md flex-col items-stretch gap-3 text-left">
    <div class="text-center">
        <p class="text-xl font-semibold">Send to {phoneName}</p>
        <p class="mt-1 text-xs leading-relaxed text-muted">
            Transfers files over AFC into iPhone media storage. Files placed via
            AFC are not auto-indexed into Apple Photos.
        </p>
    </div>

    <div class="space-y-2.5 rounded-xl border border-line bg-subtle/40 p-3">
        <div class="flex items-center gap-2">
            <label for="remote-dir" class="shrink-0 text-xs text-muted">
                Target folder
            </label>
            <input
                id="remote-dir"
                type="text"
                bind:value={remoteDir}
                disabled={sending}
                class="h-8 flex-1 rounded-md border border-line bg-canvas px-2.5 font-mono text-xs transition-colors select-text hover:border-edge"
            />
        </div>

        <div class="flex items-center justify-between">
            <Button variant="secondary" disabled={sending} onclick={pickFiles}>
                <FolderPlus size={14} aria-hidden="true" />
                Choose files
            </Button>
            <span class="text-xs text-muted tabular-nums">
                {paths.length} selected
            </span>
        </div>

        {#if paths.length > 0}
            <ul
                class="max-h-36 divide-y divide-line overflow-y-auto rounded-lg border border-line bg-canvas"
            >
                {#each paths as path, index (path)}
                    <li class="flex items-center gap-2 px-3 py-1.5 text-xs">
                        <span class="min-w-0 flex-1 truncate" title={path}>
                            {fileName(path)}
                        </span>
                        <button
                            type="button"
                            disabled={sending}
                            onclick={() => removeAt(index)}
                            aria-label="Remove {fileName(path)}"
                            class="text-muted transition-colors hover:text-tomato-11"
                        >
                            <Trash2 size={13} aria-hidden="true" />
                        </button>
                    </li>
                {/each}
            </ul>
        {/if}
    </div>

    {#if error}
        <p
            class="rounded-lg border border-tomato-6 bg-tomato-3/40 px-3 py-2 text-xs text-tomato-11"
        >
            {error}
        </p>
    {/if}

    {#if report}
        <div
            class="flex items-start gap-2 rounded-lg border border-line bg-subtle px-3 py-2.5 text-xs"
        >
            <Check
                size={14}
                class="mt-0.5 shrink-0 text-ink"
                aria-hidden="true"
            />
            <div class="space-y-0.5">
                <p class="font-medium text-ink">
                    Sent {report.uploaded} file{report.uploaded === 1
                        ? ""
                        : "s"} ({size(report.bytes)}) to {report.remoteDir}
                </p>
                {#if report.failed > 0}
                    <p class="text-tomato-11">
                        {report.failed} failed{report.firstError
                            ? `: ${report.firstError}`
                            : ""}
                    </p>
                {/if}
            </div>
        </div>
    {/if}

    <Button
        variant="main"
        size="large"
        disabled={!connected || paths.length === 0 || sending}
        onclick={send}
        class="justify-center"
    >
        {#if sending}
            <LoaderCircle size={15} class="animate-spin" aria-hidden="true" />
            Sending…
        {:else}
            <Upload size={15} aria-hidden="true" />
            Send to iPhone{paths.length > 0 ? ` (${paths.length})` : ""}
        {/if}
    </Button>
</div>
