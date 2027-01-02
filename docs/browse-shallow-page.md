# Bounded shallow browse pages

In the read-only library browser, every page formerly sorted every matching media record before taking its window. Large libraries now keep a bounded heap for offsets whose requested prefix is at most 1,024 items, counting every matching record and ranking by the same descending taken timestamp plus original input order. Oldest-first snapshots are traversed backwards to avoid replacing the heap at every row; timestamp ties still use the original index. Small or deep pages keep the established sort, and offsets beyond the total avoid sorting. Album, favorite, trashed and live-video rules and paging bounds are unchanged.

Synthetic Rust 1.101 source-extracted verification used the exact old and current browse methods with inert state/media/time stand-ins. The 4,096-record regression verifies stable timestamp ties, both traversal orders, album and favorite combinations, several paging offsets and limits including overflow. Both extracted regression tests passed, including the previous missing-album test. The permanent state regression also runs in actual Rust CI.

Two paired runs of 30 alternating samples on 100,000 synthetic records compared every returned BrowsePage field exactly. Examples, median milliseconds per shallow browse:

- Random order, first 60: 11.479 to 1.040; repeat 11.068 to 0.995.
- Random order, offset 300: 13.970 to 1.151; repeat 11.219 to 1.108.
- Newest-first, first 60: repeat 1.327 to 0.941.
- Oldest-first, first 60: repeat 1.329 to 0.956.
- Timestamp ties, first 60: repeat 2.424 to 1.545.

All measured shallow-page medians improved in both final runs, while deep-page sort controls retained the same algorithm and varied on the shared host. For the first random page, a separate counting allocator reported 2,863,944 to 8,400 requested allocation bytes (including reallocations, not peak RSS). No real media, account, device, transfer, deletion, import, or deployment was used. These are source-extracted browse timings, not native user-interface latency.
