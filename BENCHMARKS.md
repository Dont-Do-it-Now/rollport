# Destination reconciliation benchmark (2027-01-01)

Baseline: `ed01f32c3204d28696c755f7ed826538d5ca77b0`.
The old reconciliation built a vector of relevant filenames per directory and
scanned it for each stored media row. It also allocated a suffix prefix for
many comparisons. The new scan indexes the matched expected stem/extension
pairs in a hash set. An exact match and a valid immediate numeric-suffix match
can coexist, as before. Name normalization, folder grouping and the database
schema are unchanged.

## Actual library entry point

Rust 1.101.0, Release, Linux, actual `read_folder` implementation and
rusqlite 0.40.2 with bundled SQLite, original locked direct dependencies.
Synthetic temporary library, `{name}` layout, 80 or 2,000 stored rows in one
directory. All media fixtures use the same synthetic date/size. On i mod 10:
0 gets an empty suffix, 1 a nonnumeric suffix, 2 a different extension,
3 the suffix `_001`, 4 the suffix `_0`, and 5–9 an exact name; case differs
from the stored names. Neither actual iPhone nor user files were involved.

Ten warmups followed by 100 alternating old/new calls on the same fixture.
Wall-clock microseconds, nearest-rank percentiles; every call verified the
complete expected key set (56 or 1,400 keys).

| Rows  | P50 before → after (µs) | P95 before → after (µs) | P99 before → after (µs) |
| ----- | ----------------------: | ----------------------: | ----------------------: |
| 80    |               647 → 434 |               970 → 730 |           1,673 → 1,067 |
| 2,000 |         115,160 → 4,443 |         131,759 → 5,071 |         143,808 → 6,822 |

A separate hot-path benchmark using the exact directory-scan and matching
functions, without SQLite or layout construction, measured 3,000 rows:
259,932/298,567/373,358 → 2,770/6,530/11,605 µs (P50/P95/P99).
With the old implementation on both sides the 20% median improvement check
failed, as expected (270,795 → 267,167 µs). All 660,000 boolean comparisons
matched expected results over 110 paired iterations.

The isolated release test harness compiled the actual library and state modules,
plus the original filename helper functions and Context trait. Library tests
12/12 and state tests 50/50 passed; the new SQLite regression covers exact
and numeric collision names, case, overlapping expected names and false matches.
No native Tauri build, device, network disk, memory or idle CPU measurements
are claimed for this change.
