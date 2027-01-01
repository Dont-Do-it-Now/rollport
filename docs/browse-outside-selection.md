# See selections outside the loaded view

The existing selection survives album and favorites changes. The footer now
shows the total selected and how many are outside the loaded view. While
loading, indicate that the selection is retained. When visible and outside
selections coexist, **Deselect outside view** removes only those outside paths
from local selection state; while loading this action is disabled. Clear and
Import Selected retain their existing behavior. No media is deleted or
transferred by the deselection action.

The selection count control was compared with maintained Immich
[`AssetSelectControlBar.svelte`](https://github.com/immich-app/immich/blob/9fb8ce76f51f86d7d84e876dc7628e8fc3f00278/web/src/lib/components/timeline/AssetSelectControlBar.svelte#L14-L23)
(AGPL-3.0 at the pinned revision); Rollport's loaded-view count and explicit
selection cleanup are independently implemented.

Validation: Node tests preserve order, exclude false and outside entries,
and update counts as pages load. Actual Chromium five synthetic tiles:
4 selected, 2 outside after favorites; explicit deselection keeps 2 loaded
paths; clearing favorites reveals the other paths no longer selected. No
actual phone, media import, or transfer. Svelte check and web build passed.
