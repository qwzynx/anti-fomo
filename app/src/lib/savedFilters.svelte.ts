/**
 * What the Saved page is searched and filtered by.
 *
 * The same shape as the Roles filters — Saved renders the same filter bar
 * (`RoleFilterBar`) and runs the same pass (`filterRoles`) — but its own
 * state under its own key, so narrowing Roles to "Remote" does not quietly
 * hide half of what you kept. Persisted like Roles' (`ui.`-prefixed, so Rust
 * does not re-rank for it) so the chips survive leaving the page. The
 * application status filter is not here: it lives in the URL (`?stage=`), so
 * the Today page can link straight to it.
 */

import * as api from "./api";
import { DEFAULT_FILTERS, revive, type RolesFilters } from "./roles.svelte";

const KEY = "ui.saved_filters";
/** Writes coalesce: a burst of chip taps is one row update. */
const PERSIST_DELAY_MS = 400;

/** Never reassigned — always edited in place, so a page may hold a reference to it. */
const filters = $state<RolesFilters>(structuredClone(DEFAULT_FILTERS));
let loading: Promise<void> | null = null;
/** The stored filters have been read. Writing before then would clobber them with defaults. */
let ready = false;
let persistTimer: ReturnType<typeof setTimeout> | undefined;

export const savedFilters = {
  /** Live and deep: edit fields in place. Call `changed()` after. */
  get filters() {
    return filters;
  },

  /** Loads what was stored, once per session. */
  init(): Promise<void> {
    loading ??= (async () => {
      try {
        const raw = await api.getSetting(KEY);
        // A query typed before the read landed wins.
        const query = filters.query;
        Object.assign(filters, revive(raw));
        if (query) filters.query = query;
      } catch {
        // Defaults are a fine place to start.
      } finally {
        ready = true;
      }
    })();
    return loading;
  },

  /** Call after any edit to `filters`. */
  changed() {
    if (!ready) return;
    clearTimeout(persistTimer);
    persistTimer = setTimeout(() => {
      // Best effort: a filter that did not stick costs nothing worth a toast.
      void api.setSetting(KEY, JSON.stringify($state.snapshot(filters))).catch(() => {});
    }, PERSIST_DELAY_MS);
  },

  /** Clears the search and every chip. */
  clear() {
    Object.assign(filters, structuredClone(DEFAULT_FILTERS));
    this.changed();
  },
};
