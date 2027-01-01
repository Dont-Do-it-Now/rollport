// What the window shows, from the facts: every screen and the one button after
// a run. Run with `pnpm test`. Most of these need a cable pulled at the right
// moment to see by hand.
import * as flowApi from "./flow.ts"
import assert from "node:assert/strict"
import { describe, test } from "node:test"
import {
    QUIET,
    screen,
    selectionOf,
    duration,
    elapsed,
    places,
    since,
    size,
    type Batch,
    type Device,
    type Flow,
    type Report,
    type Roll,
    type Screen,
    type Source,
} from "./flow.ts"

const phone: Device = {
    state: "ready",
    udid: "00008110-000A",
    name: "Anna’s iPhone",
    version: "26.1",
}
const waiting = (need: "trust" | "unlock"): Source => ({
    source: "listed",
    devices: [{ state: "waiting", udid: phone.udid, need: { need } }],
    chosen: { state: "waiting", udid: phone.udid, need: { need } },
})
const ready: Source = { source: "listed", devices: [phone], chosen: phone }
const missing: Source = { source: "missing" }

const batch = (files: number, bytes = files * 1e6): Batch => ({
    files,
    bytes,
    videos: 0,
    clips: 0,
    kinds: {
        standard: 0,
        live: 0,
        liveVideos: 0,
        portrait: 0,
        portraitOriginal: 0,
        panorama: 0,
        burst: 0,
        burstAll: 0,
        screenshots: 0,
        videos: 0,
        slowMotion: 0,
        favorites: 0,
        hidden: 0,
    },
    newest: [],
})
const read = (fresh: number, bytes?: number): Roll => ({
    roll: "done",
    all: batch(fresh + 100),
    new: batch(fresh, bytes),
    metadata: batch(0),
    kinds: batch(fresh + 100).kinds,
    newKinds: batch(fresh, bytes).kinds,
    support: {
        database: false,
        portrait: false,
        panorama: false,
        burst: false,
        screenshots: false,
        slowMotion: false,
        portraitOriginal: false,
        favorites: false,
        hidden: false,
    },
    albums: [],
    selectedAlbum: null,
})
const reading = (failed: string | null = null): Roll => ({
    roll: "reading",
    seen: 0,
    latest: null,
    failed,
})

const known: Extract<Flow["folder"], { folder: "known" }> = {
    folder: "known",
    path: "~/Pictures/iPhone",
    frozen: false,
    lastImport: null,
    free: 500e9,
    network: false,
    layout: "{name}",
    naming: "IMG_0001.HEIC",
    takes: "everything",
    metadata: {
        location: "fillMissing",
        camera: "fillMissing",
        title: "fillMissing",
    },
    exportFormat: "original",
}

const flow = (changes: Partial<Flow> = {}): Flow => ({
    ...QUIET,
    source: ready,
    folder: known,
    roll: read(0),
    ...changes,
})

const finished = (changes: Partial<Report> = {}): Flow["run"] =>
    ({
        run: "finished",
        imported: 140,
        updated: 0,
        bytes: 998e6,
        seconds: 94,
        trouble: null,
        end: "done",
        newest: [],
        udid: phone.udid,
        ...changes,
    }) as Flow["run"]

/// The report a flow shows, or a failure saying what it showed instead.
function done(of: Flow): Extract<Screen, { screen: "done" }> {
    const shown = screen(of)
    assert.equal(shown.screen, "done")
    return shown as Extract<Screen, { screen: "done" }>
}

describe("the report's button and the line under it", () => {
    const cases: [string, Flow, { next: string | null; after: string }][] = [
        [
            "a stopped run waits for the count, with Continue shown",
            flow({ run: finished({ end: "stopped" }), roll: null }),
            { next: "later", after: "Continue imports what is left." },
        ],
        [
            "a run that did all of it shows no button while it counts",
            flow({ run: finished(), roll: null }),
            { next: null, after: "Looking through the camera roll…" },
        ],
        [
            "files left: Continue",
            flow({ run: finished(), roll: read(3) }),
            { next: "continue", after: "Continue imports what is left." },
        ],
        [
            "a run that copied nothing starts again",
            flow({
                run: finished({ end: "full", imported: 0, bytes: 0 }),
                roll: read(3),
            }),
            { next: "continue", after: "" },
        ],
        [
            "nothing left: Check again",
            flow({ run: finished(), roll: read(0) }),
            { next: "rescan", after: "You can unplug the iPhone." },
        ],
        [
            "the cable came out and the phone is gone",
            flow({ run: finished({ end: "unplugged" }), source: missing }),
            { next: "later", after: "Connect the iPhone again to continue." },
        ],
        [
            "the cable came out and another phone is there",
            flow({
                run: finished({ end: "unplugged" }),
                source: { source: "listed", devices: [phone], chosen: null },
            }),
            { next: "later", after: "Connect the iPhone again to continue." },
        ],
        [
            "back, but locked",
            flow({
                run: finished({ end: "unplugged" }),
                source: waiting("unlock"),
            }),
            { next: "later", after: "Unlock the iPhone to continue." },
        ],
        [
            "back, but asking to be trusted",
            flow({
                run: finished({ end: "stopped" }),
                source: waiting("trust"),
            }),
            { next: "later", after: "Tap Trust on the iPhone to continue." },
        ],
        [
            "back, but its files cannot be read yet",
            flow({
                run: finished({ end: "unplugged" }),
                roll: reading("locked"),
            }),
            { next: "later", after: "Unlock the iPhone to continue." },
        ],
        [
            "a run that did all of it, its phone gone",
            flow({ run: finished(), source: missing }),
            { next: null, after: "Connect the iPhone to look for new photos." },
        ],
        [
            "a stopped run, its phone gone",
            flow({ run: finished({ end: "stopped" }), source: missing }),
            { next: "later", after: "Connect the iPhone again to continue." },
        ],
        [
            "a run that did all of it, back but its files cannot be read yet",
            flow({ run: finished(), roll: reading("locked") }),
            { next: null, after: "Unlock the iPhone to look for new photos." },
        ],
        [
            "a run that did all of it needs nothing from a locked phone",
            flow({ run: finished(), source: waiting("unlock") }),
            { next: null, after: "You can unplug the iPhone." },
        ],
    ]

    for (const [name, of, expected] of cases)
        test(name, () => {
            const { next, after } = done(of)
            assert.deepEqual({ next, after }, expected)
        })

    test("only a phone being read turns the spinner", () => {
        const reading = cases
            .filter(([, of]) => done(of).reading)
            .map(([name]) => name)
        assert.deepEqual(reading, [
            "a run that did all of it shows no button while it counts",
        ])
    })
})

describe("the report's title, badge and words", () => {
    test("metadata-only remainder offers Continue and does not say nothing is left", () => {
        const roll = read(0)
        assert.equal(roll.roll, "done")
        const shown = done(
            flow({
                run: finished({ end: "stopped", imported: 0, updated: 2 }),
                roll: { ...roll, metadata: batch(5) },
            }),
        )
        assert.equal(shown.next, "continue")
        assert.equal(shown.after, "Continue updates what is left.")
        assert.match(shown.detail, /5 existing files left to update\./)
        assert.doesNotMatch(shown.detail, /Nothing left/)
    })

    test("report action continues metadata-only work and identifies updates before any progress", () => {
        const roll = { ...read(0), metadata: batch(5) } as Roll
        assert.deepEqual(
            flowApi.reportAction(
                finished({ end: "stopped", imported: 0, updated: 2 }),
                roll,
            ),
            { label: "Continue", title: "Update what is left" },
        )
        assert.deepEqual(
            flowApi.reportAction(
                finished({ end: "stopped", imported: 0, updated: 0 }),
                roll,
            ),
            { label: "Update", title: "Update existing metadata" },
        )
        assert.deepEqual(
            flowApi.reportAction(
                finished({ end: "stopped", imported: 0, updated: 2 }),
                null,
            ),
            { label: "Continue", title: "Continue what is left" },
        )
        assert.deepEqual(flowApi.reportAction(finished(), read(3)), {
            label: "Continue",
            title: "Import what is left",
        })
        assert.deepEqual(
            flowApi.reportAction(
                finished({ end: "stopped", imported: 0 }),
                read(3),
            ),
            { label: "Import", title: "Import again" },
        )
    })

    test("interrupted reports retain completed metadata count", () => {
        const remaining = { ...read(0), metadata: batch(5) } as Roll
        for (const end of ["stopped", "unplugged"] as const) {
            const shown = done(
                flow({
                    run: finished({ end, imported: 0, updated: 2 }),
                    roll: remaining,
                }),
            )
            assert.match(
                shown.detail,
                /Updated metadata for 2 existing files\./,
            )
            assert.match(shown.detail, /5 existing files left to update\./)
        }
        const mixed = done(
            flow({
                run: finished({ end: "stopped", imported: 3, updated: 1 }),
                roll: { ...read(4), metadata: batch(2) } as Roll,
            }),
        )
        assert.match(mixed.detail, /Updated metadata for 1 existing file\./)
        assert.match(
            mixed.detail,
            /4 left to import\. 2 existing files left to update\./,
        )
        const complete = done(
            flow({
                run: finished({ end: "stopped", imported: 0, updated: 2 }),
                roll: read(0),
            }),
        )
        assert.match(complete.detail, /Nothing left to update\./)
    })

    test("a stopped run reports both new files and unfinished metadata", () => {
        const roll = read(3)
        assert.equal(roll.roll, "done")
        const shown = done(
            flow({
                run: finished({ end: "stopped" }),
                roll: { ...roll, metadata: batch(5) },
            }),
        )
        assert.equal(shown.next, "continue")
        assert.match(
            shown.detail,
            /3 left to import\. 5 existing files left to update\./,
        )
    })

    test("a stop that also lost files carries the trouble badge", () => {
        const shown = done(
            flow({
                run: finished({
                    end: "stopped",
                    trouble: {
                        failed: 2,
                        name: "IMG_0001.HEIC",
                        reason: "gone",
                    },
                }),
            }),
        )
        assert.equal(shown.title, "Stopped after 140")
        assert.equal(shown.badge, "trouble")
    })

    test("a full disk before the first file", () => {
        const shown = done(
            flow({
                run: finished({ end: "full", imported: 0, bytes: 0 }),
                roll: read(3, 5e9),
                folder: { ...known, free: 1e9 },
            }),
        )
        assert.equal(shown.title, "Not enough space")
        assert.equal(shown.badge, "full")
        assert.match(shown.detail, /^Free up 4(\.0)? GB to import\.$/)
    })

    test("a full disk after some: what fits is in, the rest needs room", () => {
        const shown = done(
            flow({
                run: finished({ end: "full" }),
                roll: read(3, 5e9),
                folder: { ...known, free: 1e9 },
            }),
        )
        assert.equal(shown.title, "Imported 140")
        assert.equal(shown.badge, "full")
        assert.match(
            shown.detail,
            /Free up 4(\.0)?\u00A0GB to import the rest\.$/,
        )
    })

    test("one file that would not copy is named", () => {
        const shown = done(
            flow({
                run: finished({
                    trouble: {
                        failed: 1,
                        name: "IMG_0001.HEIC",
                        reason: "gone",
                    },
                }),
            }),
        )
        assert.match(
            shown.detail,
            /IMG_0001\.HEIC could not be copied and is still on the iPhone\.$/,
        )
        assert.equal(shown.reason, "gone")
    })

    test("a file lost without a name is not called one", () => {
        const shown = done(
            flow({
                run: finished({
                    trouble: {
                        failed: 2,
                        name: "",
                        reason: "the copy stopped unexpectedly",
                    },
                }),
            }),
        )
        assert.doesNotMatch(shown.detail, /The first was/)
    })

    test("a failed run passes on what the machine said", () => {
        const shown = done(
            flow({ run: finished({ end: "failed", reason: "disk gone" }) }),
        )
        assert.equal(shown.title, "Import failed")
        assert.equal(shown.reason, "disk gone")
    })

    test("another import in the folder is a wait, not a failure", () => {
        const shown = done(
            flow({
                run: finished({
                    end: "failed",
                    imported: 0,
                    reason: "Another import is writing into this folder. Import again once it is done.",
                }),
            }),
        )
        assert.equal(shown.title, "Another import is running")
        assert.equal(shown.badge, "stopped")
        assert.equal(shown.reason, "")
    })

    test("a camera roll that cannot be read is not said to be counted", () => {
        const shown = done(
            flow({
                run: finished({ end: "unplugged" }),
                roll: reading("locked"),
            }),
        )
        assert.doesNotMatch(shown.detail, /Counting/)
    })

    test("a broken folder is named in its advice", () => {
        const shown = screen(
            flow({
                folder: {
                    folder: "broken",
                    path: "~/Pictures/iPhone",
                    reason: "gone",
                },
            }),
        )
        assert.ok(shown.screen === "setup")
        assert.match(shown.said.detail, /~\/Pictures\/iPhone is there/)
    })

    test("a pulled cable says so", () => {
        const shown = done(flow({ run: finished({ end: "unplugged" }) }))
        assert.equal(shown.title, "Disconnected after 140")
        assert.equal(shown.badge, "unplugged")
    })
})

describe("which screen wins", () => {
    test("a copy outranks the cable", () => {
        const shown = screen(
            flow({
                source: waiting("unlock"),
                run: {
                    run: "copying",
                    done: 1,
                    total: 2,
                    bytes: 1,
                    totalBytes: 2,
                    eta: null,
                    latest: null,
                },
            }),
        )
        assert.equal(shown.screen, "importing")
    })

    test("a report outranks a missing phone", () => {
        assert.equal(
            screen(flow({ source: missing, run: finished() })).screen,
            "done",
        )
    })

    test("a phone that waits is asked for before its camera roll", () => {
        const shown = screen(flow({ source: waiting("trust"), roll: null }))
        assert.equal(shown.screen, "prompt")
    })

    test("a camera roll that cannot be read asks for the phone unlocked", () => {
        const shown = screen(flow({ roll: reading("the iPhone is locked") }))
        assert.ok(shown.screen === "prompt")
        assert.equal(shown.said.title, "Unlock the iPhone")
        assert.equal(shown.said.art, "lock")
    })

    test("a camera roll that will not open for another reason is a failure", () => {
        const shown = screen(
            flow({ roll: reading("AFC refused the connection") }),
        )
        assert.ok(shown.screen === "prompt")
        assert.equal(shown.said.title, "Cannot read the camera roll")
        assert.equal(shown.said.art, "trouble")
    })

    test("a full disk is said before a network drive", () => {
        const shown = screen(
            flow({
                roll: read(3, 5e9),
                folder: {
                    ...known,
                    free: 1e9,
                    network: true,
                },
            }),
        )
        assert.ok(shown.screen === "ready")
        assert.equal(shown.warning?.tone, "short")
    })

    test("nothing new and never imported: no last import is named", () => {
        const shown = screen(flow({ roll: read(0) }))
        assert.ok(shown.screen === "current")
        assert.doesNotMatch(shown.detail, /Last import/)
    })

    test("no folder yet: the phone's need comes first", () => {
        const shown = screen(
            flow({
                source: waiting("trust"),
                folder: { folder: "unset", suggested: null },
            }),
        )
        assert.ok(shown.screen === "setup")
        assert.equal(shown.said.title, "Tap Trust on the iPhone")
    })
})

describe("sizes and times, as a person says them", () => {
    test("a size is said as it rounds", () => {
        for (const [bytes, said] of [
            [0, "0 B"],
            [999, "999 B"],
            [1_000, "1.0 KB"],
            [9_940_000, "9.9 MB"],
            [9_960_000, "10 MB"],
            [999_499, "999 KB"],
            [999_950, "1.0 MB"],
            [999_600_000, "1.0 GB"],
        ] as const)
            assert.equal(size(bytes), said.replace(" ", "\u00A0"))
    })

    test("a span that has happened", () => {
        for (const [seconds, said] of [
            [0, "1 second"],
            [59, "59 seconds"],
            [60, "1 minute"],
            [89, "1 minute"],
            [3599, "1 hour"],
            [5400, "1 hour 30 minutes"],
            [7200, "2 hours"],
        ] as const)
            assert.equal(elapsed(seconds), said)
    })

    test("time left is not a number under a minute", () => {
        assert.equal(duration(44), "Less than a minute left")
        assert.equal(duration(45), "About 1 minute left")
        assert.equal(duration(150), "About 3 minutes left")
    })

    test("a day is today, yesterday, or a date with its year only if not this one", () => {
        const noon = new Date()
        noon.setHours(12, 0, 0, 0)
        const at = (date: Date) => date.getTime() / 1000
        const daysBack = (days: number) => {
            const day = new Date(noon)
            day.setDate(day.getDate() - days)
            return day
        }

        assert.equal(since(at(noon)), "today")
        assert.equal(since(at(daysBack(1))), "yesterday")

        const lastYear = new Date(noon.getFullYear() - 1, 2, 4, 12)
        assert.match(
            since(at(lastYear)),
            new RegExp(`${lastYear.getFullYear()}`),
        )

        // Three days back is this year unless today is 1 to 3 January.
        const earlier = daysBack(3)
        if (earlier.getFullYear() === noon.getFullYear())
            assert.doesNotMatch(since(at(earlier)), /\d{4}/)
    })
})

describe("a folder's path, from whole to shortest", () => {
    test("a drive keeps its name first, and the middle gives way", () => {
        assert.deepEqual(
            places(
                "/Volumes/Photo Archive 2026/Family/Anna/iPhone imports/September",
            ),
            [
                "Photo Archive 2026/Family/Anna/iPhone imports/September",
                "Photo Archive 2026/…/Anna/iPhone imports/September",
                "Photo Archive 2026/…/iPhone imports/September",
                "Photo Archive 2026/…/September",
                "…/September",
            ],
        )
    })

    test("the home folder is ~", () => {
        assert.deepEqual(places("/Users/anna/Pictures/iPhone"), [
            "~/Pictures/iPhone",
            "~/…/iPhone",
            "…/iPhone",
        ])
        assert.deepEqual(places("/home/anna"), ["~"])
    })

    test("a Linux drive is its name", () => {
        assert.equal(
            places("/run/media/anna/PHOTOS/iPhone")[0],
            "PHOTOS/iPhone",
        )
        assert.equal(places("/media/anna/PHOTOS/iPhone")[0], "PHOTOS/iPhone")
        assert.equal(places("/mnt/photos/iPhone")[0], "photos/iPhone")
    })

    test("a Windows drive keeps its letter", () => {
        assert.deepEqual(places("D:\\Photos\\Family\\iPhone"), [
            "D:\\Photos\\Family\\iPhone",
            "D:\\…\\Family\\iPhone",
            "D:\\…\\iPhone",
            "…\\iPhone",
        ])
    })
})

test("saved media selections fill missing newer options and preserve explicit choices", () => {
    const full = selectionOf("everything")
    const { favoritesOnly, includeHidden, includeEdited, ...legacy } = full
    assert.deepEqual(selectionOf({ selection: legacy as typeof full }), {
        ...legacy,
        favoritesOnly: false,
        includeHidden: true,
        includeEdited: true,
    })
    assert.deepEqual(
        selectionOf({
            selection: {
                ...full,
                favoritesOnly: true,
                includeHidden: false,
                includeEdited: false,
            },
        }),
        {
            ...full,
            favoritesOnly: true,
            includeHidden: false,
            includeEdited: false,
        },
    )
})

test("shareable import summary reports outcomes without identifiers or paths", () => {
    const run = finished({
        end: "failed",
        reason: "/private/folder/photo.jpg",
        trouble: {
            failed: 2,
            name: "IMG_SECRET.JPG",
            reason: "private detail",
        },
        newest: ["/DCIM/IMG_SECRET.JPG"],
    })
    assert.ok(run?.run === "finished")
    assert.equal(typeof flowApi.importSummary, "function")
    const summary = flowApi.importSummary(run)
    assert.equal(
        summary,
        "Rollport import summary\nOutcome: failed\nImported: 140\nMetadata updated: 0\nFailed items: 2\nFetched bytes: 998000000\nElapsed seconds: 94",
    )
    assert.ok(!summary.includes("private"))
    assert.ok(!summary.includes(phone.udid))
    assert.ok(!summary.includes("IMG_SECRET"))
})

test("shareable summary reports completed run with failed items distinctly", () => {
    const run = finished({
        trouble: { failed: 1, name: "secret", reason: "secret" },
    })
    assert.ok(run?.run === "finished")
    assert.match(flowApi.importSummary(run), /Outcome: done with errors/)
    assert.match(flowApi.importSummary(run), /Failed items: 1/)
})

test("shareable summary distinguishes interrupted outcomes", () => {
    for (const end of ["stopped", "full", "unplugged"] as const) {
        const run = finished({ end })
        assert.ok(run?.run === "finished")
        assert.match(flowApi.importSummary(run), new RegExp("Outcome: " + end))
    }
})

describe("fixed date ranges reject invalid or reversed days without changing the filter", () => {
    test("reversed range is not presented as a valid label in Options and footer", () => {
        assert.equal(
            flowApi.span("2026-12-31", "2026-12-01"),
            "Invalid date range",
        )
        assert.equal(
            flowApi.summary(
                { range: "between", from: "2026-12-31", to: "2026-12-01" },
                "everything",
            ),
            "Invalid date range, all media",
        )
    })

    test("invalid calendar dates do not normalize silently to another day", () => {
        for (const date of [
            "",
            "2026-02-30",
            "2026-13-01",
            "2026-2-01",
            "2025-02-29",
        ]) {
            assert.equal(flowApi.span(date, "2026-12-01"), "Invalid date range")
        }
    })

    test("valid leap day and equal endpoints remain valid", () => {
        assert.equal(flowApi.dateRangeProblem("2024-02-29", "2024-02-29"), null)
        assert.equal(flowApi.dateRangeProblem("2026-12-01", "2026-12-01"), null)
        assert.equal(flowApi.dateRangeProblem("2026-12-01", "2026-12-31"), null)
        assert.notEqual(
            flowApi.span("2024-02-29", "2024-02-29"),
            "Invalid date range",
        )
    })

    test("invalid and reversed endpoints receive a clear corrective message", () => {
        assert.equal(
            flowApi.dateRangeProblem("2026-02-30", "2026-12-01"),
            "Choose valid first and last dates.",
        )
        assert.equal(
            flowApi.dateRangeProblem("2026-12-31", "2026-12-01"),
            "The first day must be on or before the last day.",
        )
    })
})

test("date filter submission leaves the last accepted range in place on rejection", () => {
    let accepted: flowApi.Range = {
        range: "between",
        from: "2026-12-01",
        to: "2026-12-31",
    }
    const apply = (next: flowApi.Range) => {
        accepted = next
    }
    for (const next of [
        { range: "between", from: "2027-01-01", to: "2026-12-31" },
        { range: "between", from: "", to: "2026-12-31" },
    ] as const) {
        assert.ok(flowApi.applyDateRange(next, apply))
        assert.deepEqual(accepted, {
            range: "between",
            from: "2026-12-01",
            to: "2026-12-31",
        })
    }
    const next = {
        range: "between",
        from: "2026-12-15",
        to: "2026-12-31",
    } as const
    assert.equal(flowApi.applyDateRange(next, apply), null)
    assert.deepEqual(accepted, next)
    assert.equal(flowApi.applyDateRange({ range: "everything" }, apply), null)
    assert.deepEqual(accepted, { range: "everything" })
})

describe("running progress reflects completed files and metadata work", () => {
    function copying(
        done: number,
        total: number,
        bytes: number,
        totalBytes: number,
        eta: number | null = null,
    ) {
        const shown = screen(
            flow({
                run: {
                    run: "copying",
                    done,
                    total,
                    bytes,
                    totalBytes,
                    eta,
                    latest: null,
                },
            }),
        )
        assert.ok(shown.screen === "importing")
        return shown
    }

    test("all bytes arrived but remaining files are still processing", () => {
        const shown = copying(1, 3, 100, 100, 0)
        assert.equal(shown.percent, 99)
        assert.equal(shown.ratio, 0.99)
        assert.equal(shown.caption, "Finishing files…")
        assert.equal(shown.left, "2 files left")
    })

    test("zero-byte items still have meaningful file progress", () => {
        const shown = copying(1, 4, 0, 0)
        assert.equal(shown.percent, 25)
        assert.equal(shown.ratio, 0.25)
        assert.equal(shown.caption, "Processing files…")
        assert.equal(shown.left, "3 files left")
    })

    test("all processed outcomes can finish even if byte counters are incomplete", () => {
        const shown = copying(4, 4, 20, 100)
        assert.equal(shown.percent, 100)
        assert.equal(shown.ratio, 1)
        assert.equal(shown.caption, "Finishing report…")
        assert.equal(shown.left, "All files processed")
    })

    test("normal byte progress retains fractional bar and ETA", () => {
        const shown = copying(1, 4, 65, 200, 60)
        assert.equal(shown.percent, 32)
        assert.equal(shown.ratio, 0.325)
        assert.equal(shown.caption, duration(60))
        assert.equal(shown.left, size(135) + " left")
    })

    test("byte overrun cannot claim completion while a file remains", () => {
        const shown = copying(1, 2, 125, 100)
        assert.equal(shown.percent, 99)
        assert.equal(shown.left, "1 file left")
    })
})
