<script lang="ts">
  import { tick } from "svelte";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import type { ScrapedItem } from "$lib/api";
  import EmptyState from "$lib/components/EmptyState.svelte";
  import InfiniteScroll from "$lib/components/InfiniteScroll.svelte";
  import ItemDetail from "$lib/components/ItemDetail.svelte";
  import ItemModal from "$lib/components/ItemModal.svelte";
  import ItemRow from "$lib/components/ItemRow.svelte";
  import PageHeader from "$lib/components/PageHeader.svelte";
  import RoleFilterBar from "$lib/components/RoleFilterBar.svelte";
  import RowSkeleton from "$lib/components/RowSkeleton.svelte";
  import SavedSearches from "$lib/components/SavedSearches.svelte";
  import SortMenu from "$lib/components/SortMenu.svelte";
  import { feed } from "$lib/feed.svelte";
  import { Briefcase, Search, X } from "$lib/icons";
  import { descriptionHits } from "$lib/descriptionSearch.svelte";
  import { activeFilterCount, byQueryTier, filterRoles, sortItems } from "$lib/filters";
  import { highlightTerms, parseQuery, search } from "$lib/query";
  import { roles } from "$lib/roles.svelte";

  // The job-board layout: a scrolling result list beside a detail pane that
  // stays put. Below lg there is no room for two columns, so the list goes full
  // width and the detail opens as a modal instead.
  //
  // One filter surface: a search field, then chips. What is on is filled and
  // carries a cross, what is off is an outline, and nothing that is on ever
  // hides in the "Filters" drawer. The state lives in `roles`, outside this
  // page, so it survives navigation and restarts; the ⌘K palette's "See all"
  // lands here with its query applied.

  const f = roles.filters;

  let selected = $state<ScrapedItem | null>(null);
  let searchInput = $state<HTMLInputElement | null>(null);
  let listEl = $state<HTMLElement | null>(null);

  /** What is typed, ahead of the debounced query the list is filtered by. */
  let draft = $state(roles.filters.query);
  let draftTimer: ReturnType<typeof setTimeout> | undefined;
  /** Short enough to feel live, long enough not to re-filter 40k rows per key. */
  const QUERY_DEBOUNCE_MS = 120;

  const PAGE = 40;
  let shown = $state(PAGE);

  /** True once there is room for two columns. Drives which of the detail pane
   *  and the modal is mounted — never both, or the modal's scroll lock would
   *  freeze the page behind a pane that is already visible. */
  let wide = $state(false);

  $effect(() => {
    void roles.init();
    const mq = window.matchMedia("(min-width: 1024px)");
    const sync = () => (wide = mq.matches);
    sync();
    mq.addEventListener("change", sync);
    return () => mq.removeEventListener("change", sync);
  });

  // Every change to the chips is written through (debounced) to settings.
  $effect(() => {
    void JSON.stringify(roles.filters);
    roles.changed();
  });

  // A query set from elsewhere — a saved search, the palette — shows in the
  // field. Not while the field has focus: the debounced write would otherwise
  // echo back over keys typed since.
  $effect(() => {
    const q = roles.filters.query;
    if (document.activeElement !== searchInput) draft = q;
  });

  function onDraft(value: string) {
    draft = value;
    clearTimeout(draftTimer);
    draftTimer = setTimeout(() => (roles.filters.query = draft), QUERY_DEBOUNCE_MS);
  }

  function clearQuery() {
    clearTimeout(draftTimer);
    draft = "";
    roles.filters.query = "";
  }

  const items = $derived(feed.internships);

  const parsed = $derived(parseQuery(roles.filters.query));
  const marks = $derived(highlightTerms(parsed));

  /** Postings whose fetched description matches, which the rows alone cannot tell. */
  const described = descriptionHits(() => parsed);

  /**
   * Search first, over the stable snapshot whose index is memoized on it, then
   * the chips, then the sort. Nothing here builds a string per row unless a
   * specialty chip asks for one.
   */
  const result = $derived.by(() => {
    // A plain copy for the pass: the filter reads a dozen fields per row, and
    // through the reactive proxy that is a dozen tracked reads times 40,000.
    const f = $state.snapshot(roles.filters);
    const hits = search(items, parsed, described.hits);
    // Read only while the chip is on: it subscribes this pass to every
    // change in the tracker, and with the chip off none of them matter.
    const applied = f.applied === "Any" ? undefined : feed.applicationStatuses;
    const kept = filterRoles(hits.items, f, (i) => feed.match(i), Date.now(), applied);
    const sorted = sortItems(kept, f.sort);
    return f.sort === "Best match" ? byQueryTier(sorted, hits.tier) : sorted;
  });

  // Back to the top when the filters change the list, but leave paging alone
  // when a background refresh lands on the same filter.
  const signature = $derived(`${result.length}|${result[0]?.url ?? ""}`);
  $effect(() => {
    void signature;
    shown = PAGE;
  });

  const visible = $derived(result.slice(0, shown));
  const resultUrls = $derived(new Set(result.map((i) => i.url)));

  /** At desktop widths the pane opens on the top result. Re-picks when a filter leaves the selection behind. */
  $effect(() => {
    if (!wide) return;
    if (!selected || !resultUrls.has(selected.url)) selected = result[0] ?? null;
  });

  const activeFilters = $derived(activeFilterCount(roles.filters));

  function clearAll() {
    clearTimeout(draftTimer);
    draft = "";
    roles.clear();
  }

  const subtitle = $derived(
    feed.loading
      ? "Loading roles…"
      : `${result.length.toLocaleString()} of ${items.length.toLocaleString()} open roles${
          activeFilters > 0 ? ` · ${activeFilters} filter${activeFilters > 1 ? "s" : ""}` : ""
        }`,
  );

  // --- keyboard ---

  function typing(target: EventTarget | null): boolean {
    const el = target as HTMLElement | null;
    return !!el && (el.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(el.tagName));
  }

  /** Moves the selection, paging the list along and keeping the row in view. */
  function move(by: number) {
    if (result.length === 0) return;
    const at = selected ? result.findIndex((i) => i.url === selected!.url) : -1;
    const next = Math.max(0, Math.min(result.length - 1, at + by));
    if (next >= shown) shown = next + PAGE;
    selected = result[next];
    void tick().then(() =>
      listEl?.querySelector('[aria-current="true"]')?.scrollIntoView({ block: "nearest" }),
    );
  }

  function onKeydown(e: KeyboardEvent) {
    if (e.defaultPrevented || e.metaKey || e.ctrlKey || e.altKey) return;
    // A menu (sort, saved searches) owns its own arrow keys.
    if ((e.target as Element | null)?.closest?.('[role="menu"], [role="menuitemradio"]')) return;
    if (e.key === "/" && !typing(e.target)) {
      e.preventDefault();
      searchInput?.focus();
      searchInput?.select();
      return;
    }
    if (typing(e.target)) {
      if (e.key === "Escape" && e.target === searchInput) {
        if (draft) clearQuery();
        else searchInput?.blur();
      } else if (e.key === "ArrowDown" && e.target === searchInput && wide) {
        e.preventDefault();
        searchInput?.blur();
        move(selected ? 0 : 1);
      }
      return;
    }
    // A dialog or menu is up: its keys are its own.
    if (document.querySelector('[aria-modal="true"]')) return;
    if (!wide) return;

    switch (e.key) {
      case "j":
      case "ArrowDown":
        e.preventDefault();
        move(1);
        break;
      case "k":
      case "ArrowUp":
        e.preventDefault();
        move(-1);
        break;
      case "o":
      case "Enter":
        if (selected && (e.key === "o" || e.target === document.body)) {
          e.preventDefault();
          void openUrl(selected.url).catch(() => {});
        }
        break;
      case "s":
        if (selected) void feed.toggleSaved(selected);
        break;
      case "x":
        if (selected) {
          const gone = selected;
          move(1);
          void feed.dismiss(gone);
        }
        break;
    }
  }
</script>

<svelte:window onkeydown={onKeydown} />

<!--
  A view in three bands: the toolbar (search, saved searches, sort), a strip of
  filter chips, and the results. At lg the results are two panes side by side
  — the list and the posting — each scrolling on its own, the way a mail client
  shows a message beside its inbox. Below lg the list takes the width and a
  posting opens as a sheet.
-->
<div class="flex h-full min-h-0 flex-col">
  <PageHeader title="Roles" subtitle={subtitle}>
    <label
      class="flex h-8 w-full max-w-md min-w-0 items-center gap-2 rounded-md border border-line bg-surface px-2.5 transition-colors focus-within:border-brand"
    >
      <Search size={14} class="shrink-0 text-subtle" />
      <input
        bind:this={searchInput}
        value={draft}
        oninput={(e) => onDraft(e.currentTarget.value)}
        type="search"
        placeholder="Search roles, companies, skills"
        aria-label="Search roles"
        title={'Every word must match. "exact phrase" · -exclude · company:name'}
        autocomplete="off"
        spellcheck="false"
        class="h-full min-w-0 flex-1 bg-transparent text-[13px] outline-none placeholder:text-subtle [&::-webkit-search-cancel-button]:hidden"
      />
      {#if draft}
        <button
          onclick={clearQuery}
          aria-label="Clear search"
          class="-mr-1 flex h-6 w-6 shrink-0 items-center justify-center rounded text-subtle hover:bg-hover hover:text-foreground"
        >
          <X size={13} />
        </button>
      {:else}
        <span class="kbd hidden lg:inline-flex" title="Press / to search">/</span>
      {/if}
    </label>
    {#snippet actions()}
      <SavedSearches {items} />
      <SortMenu bind:value={f.sort} />
    {/snippet}
  </PageHeader>

  <RoleFilterBar
    filters={f}
    set={(patch) => roles.set(patch)}
    {items}
    searching={!parsed.empty}
    onClear={clearAll}
    id="roles-filters"
  />

  <div class="min-h-0 flex-1">
    {#if feed.loading}
      <div class="p-2"><RowSkeleton count={10} /></div>
    {:else if result.length > 0}
      <div class="flex h-full min-h-0">
        <div
          bind:this={listEl}
          class="pane w-full lg:w-[400px] lg:shrink-0 lg:border-r lg:border-line"
        >
          {#each visible as item (item.url)}
            <ItemRow
              {item}
              variant={wide ? "dense" : "band"}
              selected={selected?.url === item.url}
              onOpen={(i) => (selected = i)}
              {marks}
            />
          {/each}
          <InfiniteScroll {shown} total={result.length} noun="roles" onMore={() => (shown += PAGE)} />
        </div>

        {#if wide}
          <section class="flex min-w-0 flex-1 flex-col bg-background" aria-label="Posting">
            {#if selected}
              {#key selected.url}
                <ItemDetail item={selected} />
              {/key}
            {/if}
            <p class="shrink-0 border-t border-line px-4 py-1.5 text-[11px] text-subtle">
              <span class="kbd">j</span> <span class="kbd">k</span> move
              <span class="kbd ml-2">o</span> open
              <span class="kbd ml-2">s</span> save
              <span class="kbd ml-2">x</span> hide
              <span class="kbd ml-2">/</span> search
            </p>
          </section>
        {/if}
      </div>
    {:else if items.length === 0}
      <EmptyState
        icon={Briefcase}
        title={feed.refreshing ? "Collecting roles…" : "No roles cached yet"}
        body={feed.refreshing
          ? "Roles appear here as each source finishes."
          : "Refresh to pull the latest openings from all sources."}
        actionLabel={feed.refreshing ? "Stop" : "Refresh now"}
        onAction={() => (feed.refreshing ? feed.stop() : feed.refresh(true))}
      />
    {:else}
      <EmptyState
        icon={Search}
        title="No roles match"
        body={!parsed.empty && activeFilters === 0
          ? `Nothing matches “${roles.filters.query.trim()}”. Try fewer words, or a shorter one — words match at their start, so “eng” finds “engineer”.`
          : "Nothing fits every filter at once. Try dropping the location, level or pay."}
        actionLabel="Clear search and filters"
        onAction={clearAll}
      />
    {/if}
  </div>
</div>

<!-- Only below lg: at desktop widths the pane above is already showing this. -->
{#if !wide}
  <ItemModal item={selected} onClose={() => (selected = null)} />
{/if}
