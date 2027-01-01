# Loaded media range selection

Click a media tile to set an anchor. Shift-click another loaded tile to select
the inclusive range; the anchor remains unchanged for further range selection.
A plain click toggles a single tile. Clearing selection, selecting all loaded
tiles, or resetting the album/favorites filter resets the anchor. Existing
selections from other filters remain unchanged. A missing anchor falls back to
a normal click; unloaded items cannot be selected by this action.

Comparable behavior: Immich timeline
[`Timeline.svelte`](https://github.com/immich-app/immich/blob/9fb8ce76f51f86d7d84e876dc7628e8fc3f00278/web/src/lib/components/timeline/Timeline.svelte#L429-L451)
(AGPL-3.0, inspected at the pinned revision). Rollport's loaded-only behavior is
an independent implementation; no upstream code or dependency was imported.

Validation: Node browse tests cover additive range selection, reverse direction,
prior hidden selection, anchor reset, missing target, and unusual property names.
A Chromium fixture with five synthetic tiles verified Shift selection, favorites
reset while preserving hidden selections, and Clear/disabled import. The fixture
provided only local synthetic browse responses; no actual phone, import, or
transfer was performed. Svelte check and web build passed.
