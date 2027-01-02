# Unavailable album while browsing

If the currently selected album disappears from the library, keep the explicit album selection but clear its displayed rows and cursor. Invalidate pending browse requests without making a new request for that unavailable album. Show a status explaining its disappearance, and retain the All button even when the current album list is empty. A reappearing album starts at offset zero; an explicit All click starts an independent query. Existing selection and import actions are unchanged.

## Verification

- `node --test src/lib/browse.test.ts`: the two new synthetic request-order fixtures failed on the previous loader (20/22) and passed after the change (22/22).
- `node --test src/lib/*.test.ts`: 81/81 passed; formatting checked with the actual repository Prettier configuration.
- An offline Chromium 143 fixture mounted the actual Browser.svelte component with Svelte 5.57.1, actual UI dependencies, synthetic album props and a mocked browse-only command. Before: removing the only album left two old rows visible and no All button; a delayed append then added two stale rows. After: removal cleared all rows, showed the missing-album status and retained All; the delayed append published nothing and no additional request was sent. Restoring the album initiated offset zero; removing it again and explicitly choosing All superseded the stale request, and only the current All row appeared. No import, transfer, deletion, account, device, network, or real media was used.

This change is about browse correctness. No latency or device performance gain is asserted.
