# Album page lookup allocation

Browse previously allocated a lowercased path for every eligible record on
each album query. The new path reuses one temporary buffer for ASCII
paths and retains Rust's full Unicode lowercase conversion for other
paths (case expansion and contextual mappings included). All, Favorites,
missing-album, timestamp ordering, stable ties, offsets and filters keep
their existing semantics. The All route is specialized separately from
the album filter: a first shared mutable closure prototype slowed All
browsing and was discarded.

The empty/unavailable library also now returns the same clamped 1–200
limit as a populated snapshot, rather than a caller's unchecked limit.

Actual production browse method extracted with inert metadata fixtures,
Rust 1.101.0 optimized build: four focused tests passed, including the old
stable timestamp and missing-album tests, new ASCII/Unicode membership
and empty-snapshot page-metadata regression (old 1/2, new 2/2). Exact
complete page equality for every benchmark call across five workloads
and five queries, including favorite, deep offset, absent album, and
All. No physical media, device, import, transfer or delete operation.

100,000 synthetic records; 30 alternating paired samples per
implementation after four warmups, milliseconds P50/P95/P99:

| Query | Old run 1 | New run 1 | Old run 2 | New run 2 |
|---|---:|---:|---:|---:|
| ASCII album first 60 | 10.589/14.863/15.561 | 8.005/10.494/18.751 | 11.407/12.271/12.804 | 8.610/9.423/9.888 |
| ASCII favorites first 60 | 6.204/8.035/10.035 | 5.032/5.657/6.792 | 6.432/7.153/26.533 | 5.449/7.413/29.084 |
| ASCII album offset 1500 | 14.590/21.084/23.886 | 12.680/18.798/58.404 | 15.812/20.406/20.590 | 12.483/14.491/15.189 |
| Lowercase ASCII album first 60 | 11.877/14.785/16.197 | 9.479/12.109/13.238 | 11.287/12.206/12.441 | 8.939/10.036/11.725 |
| 10% non-ASCII album first 60 | 17.197/23.141/60.202 | 15.110/68.633/163.833 | 16.568/34.595/61.329 | 14.311/111.484/168.935 |
| All non-ASCII album first 60 | 59.242/91.439/210.035 | 60.201/100.474/118.289 | 45.333/65.731/136.408 | 45.665/61.148/279.799 |
| ASCII All first 60 | 0.866/0.956/1.141 | 0.651/0.714/0.744 | 0.849/1.069/1.122 | 0.653/0.697/0.730 |

Separate counting allocator, total allocation/reallocation requested
bytes and calls (not peak memory):

| Query | Before bytes/calls | After bytes/calls |
|---|---:|---:|
| ASCII album first 60 | 2,667,204/95,105 | 9,388/183 |
| ASCII album offset 1500 | 3,443,628/95,119 | 785,812/197 |
| 10% non-ASCII first 60 | 3,597,588/104,597 | 1,205,548/19,167 |
| All non-ASCII first 60 | 11,971,338/190,028 | 11,971,338/190,028 |
| ASCII All first 60 | 9,360/182 | 9,360/182 |

Non-ASCII-only median is essentially unchanged/slightly slower; several
tail results regressed under noisy conditions, so no universal latency
claim. Small 32-record timings were near the clock floor. These are
synthetic browse filtering and ranking measurements, not native device,
filesystem, thumbnail rendering, idle CPU, or full application timings.
