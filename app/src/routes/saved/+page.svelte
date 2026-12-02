<script lang="ts">
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import type { ScrapedItem } from "$lib/api";
  import {
    APPLICATION_STATUSES,
    isStatus,
    isTrackingStage,
    matchesStage,
    parseStage,
    stageCounts as countStages,
    statusDotClass,
    statusLabel,
    type StageFilter,
  } from "$lib/applications";
  import EmptyState from "$lib/components/EmptyState.svelte";
  import InfiniteScroll from "$lib/components/InfiniteScroll.svelte";
  import ItemDetail from "$lib/components/ItemDetail.svelte";
  import ItemModal from "$lib/components/ItemModal.svelte";
  import ItemRow from "$lib/components/ItemRow.svelte";
  import PageHeader from "$lib/components/PageHeader.svelte";
  import RoleFilterBar from "$lib/components/RoleFilterBar.svelte";
  import RowSkeleton from "$lib/components/RowSkeleton.svelte";
  import { descriptionHits } from "$lib/descriptionSearch.svelte";
  import { agoShort } from "$lib/elapsed";
  import { feed } from "$lib/feed.svelte";
  import { activeFilterCount, byQueryTier, filterRoles } from "$lib/filters";
  import { Bookmark, ListChecks, Search, X } from "$lib/icons";
  import { eventDate } from "$lib/item";
  import { highlightTerms, parseQuery, search } from "$lib/query";
  import { savedFilters } from "$lib/savedFilters.svelte";

  // What you kept, as a mailbox: a list beside the item. Searched and filtered
  // the way Roles is — the same query syntax, description hits and filter bar
  // — then narrowed by kind and, for roles, by where your application stands.
  // The application filter lives in the URL (`?stage=`), so the Today page can
  // link straight to the ones in play; the search and chips live in
  // `savedFilters`, outside the page, so they survive leaving it.

  type Kind = "All" | "Roles" | "Reading" | "Events";

  const KINDS: { key: Kind; types: ScrapedItem["item_type"][] }[] = [
    { key: "All", types: ["Internship", "Job", "Article", "Event"] },
    { key: "Roles", types: ["Internship", "Job"] },
    { key: "Reading", types: ["Article"] },
    { key: "Events", types: ["Event"] },
  ];

  const PAGE = 40;
  /** Short enough to feel live, long enough not to re-filter per key. */
  const QUERY_DEBOUNCE_MS = 120;

  const f = savedFilters.filters;

  let selected = $state<ScrapedItem | null>(null);
  let kind = $state<Kind>("All");
  let shown = $state(PAGE);
  let wide = $state(false);
  let searchInput = $state<HTMLInputElement | null>(null);

  /** What is typed, ahead of the debounced query the list is filtered by. */
  let draft = $state(savedFilters.filters.query);
  let draftTimer: ReturnType<typeof setTimeout> | undefined;

  $effect(() => {
    void savedFilters.init();
    const mq = window.matchMedia("(min-width: 1024px)");
    const sync = () => (wide = mq.matches);
    sync();
    mq.addEventListener("change", sync);
    return () => mq.removeEventListener("change", sync);
  });

  // Every change to the search and chips is written through (debounced).
  $effect(() => {
    void JSON.stringify(savedFilters.filters);
    savedFilters.changed();
  });

  // A query restored from storage shows in the field. Not while the field has
  // focus: the debounced write would otherwise echo back over keys typed since.
  $effect(() => {
    const q = savedFilters.filters.query;
    if (document.activeElement !== searchInput) draft = q;
  });

  function onDraft(value: string) {
    draft = value;
    clearTimeout(draftTimer);
    draftTimer = setTimeout(() => (savedFilters.filters.query = draft), QUERY_DEBOUNCE_MS);
  }

  function clearQuery() {
    clearTimeout(draftTimer);
    draft = "";
    savedFilters.filters.query = "";
  }

  /** The search and every chip; kind and status are left as they are. */
  function clearAll() {
    clearTimeout(draftTimer);
    draft = "";
    savedFilters.clear();
  }

  /** The stage lives in the URL, so the Today page can link straight to it. */
  const stage = $derived(parseStage(page.url.searchParams.get("stage")));
  const tracking = $derived(isTrackingStage(stage));

  function setStage(next: StageFilter) {
    const url = new URL(page.url);
    if (next === "any") url.searchParams.delete("stage");
    else url.searchParams.set("stage", next);
    void goto(url, { replaceState: true, keepFocus: true, noScroll: true });
  }

  const isRole = (i: ScrapedItem) => i.item_type === "Internship" || i.item_type === "Job";
  const stageOf = (i: ScrapedItem) => feed.application(i.url)?.status ?? null;

  function stageMatches(i: ScrapedItem): boolean {
    if (stage === "any") return true;
    return isRole(i) && matchesStage(stageOf(i), stage);
  }

  const parsed = $derived(parseQuery(savedFilters.filters.query));
  const marks = $derived(highlightTerms(parsed));
  /** Saved roles keep their fetched description, so a word only in the body still finds them. */
  const described = descriptionHits(() => parsed);

  /**
   * The search and the chips, before kind and status: what the kind and
   * status counts are counted over, so each says how many it would show.
   * Searched over the stable snapshot (its index is memoized on it), title
   * and employer hits ahead of body hits, then in the order they were saved.
   */
  const narrowed = $derived.by(() => {
    const snap = $state.snapshot(savedFilters.filters);
    const hits = search(feed.saved, parsed, described.hits);
    const applied = snap.applied === "Any" ? undefined : feed.applicationStatuses;
    const kept = filterRoles(hits.items, snap, (i) => feed.match(i), Date.now(), applied);
    return byQueryTier(kept, hits.tier);
  });

  const activeFilters = $derived(activeFilterCount(savedFilters.filters));
  const searching = $derived(!parsed.empty || activeFilters > 0);

  const kindTypes = $derived(
    new Set(KINDS.find((k) => k.key === (tracking ? "Roles" : kind))?.types ?? []),
  );
  const list = $derived(narrowed.filter((i) => kindTypes.has(i.item_type) && stageMatches(i)));
  const visible = $derived(list.slice(0, shown));

  const kindCounts = $derived(
    new Map(KINDS.map((k) => [k.key, narrowed.filter((i) => k.types.includes(i.item_type)).length])),
  );

  /** Counts per status filter over the matching roles, for the stage chips — one pass. */
  const stageCounts = $derived(countStages(narrowed.filter(isRole).map(stageOf)));

  // Back to the top when the list changes under a filter, but leave paging
  // alone when a reload lands on the same one.
  const signature = $derived(`${kind}|${stage}|${list.length}|${list[0]?.url ?? ""}`);
  $effect(() => {
    void signature;
    shown = PAGE;
  });

  const urls = $derived(new Set(list.map((i) => i.url)));
  $effect(() => {
    if (!wide) return;
    if (!selected || !urls.has(selected.url)) selected = list[0] ?? null;
  });

  /**
   * The row's trailing text: a role's status and how long it has sat there,
   * an event's countdown; otherwise the row's own default.
   */
  function metaFor(item: ScrapedItem): string | undefined {
    if (isRole(item)) {
      const app = feed.application(item.url);
      if (!app?.status) return undefined;
      return `${statusLabel(app.status)}${app.updated_at ? ` · ${agoShort(app.updated_at)}` : ""}`;
    }
    if (item.item_type !== "Event") return undefined;
    const days = Math.round((new Date(eventDate(item)).getTime() - Date.now()) / 86400000);
    const when = days === 0 ? "today" : days === 1 ? "tomorrow" : `in ${days} days`;
    if (days < 0) return "Already passed";
    if (item.closes_at) return `Closes ${when}`;
    return when.charAt(0).toUpperCase() + when.slice(1);
  }

  const subtitle = $derived.by(() => {
    if (feed.loading) return "Loading…";
    const n = list.length;
    if (searching)
      return `${n} of ${feed.saved.length} saved${
        activeFilters > 0 ? ` · ${activeFilters} filter${activeFilters > 1 ? "s" : ""}` : ""
      }`;
    switch (stage) {
      case "any":
      case "none":
        return `${feed.saved.length} kept on this device, even after they leave the feed`;
      case "active":
        return `${n} in play — applied, screening, interviewing or with an offer`;
      case "tracked":
        return `${n} application${n === 1 ? "" : "s"}, wherever they stand`;
      case "closed":
        return `${n} decided — accepted, rejected, withdrawn or ghosted`;
      default:
        return `${n} marked ${statusLabel(stage)}`;
    }
  });

  /** Groups first, then each status — a status chip only once something has it. */
  const stageChips = $derived<{ key: StageFilter; label: string; count: number | null }[]>([
    { key: "any", label: "Any stage", count: null },
    { key: "none", label: "Not applied", count: stageCounts.get("none") ?? 0 },
    { key: "tracked", label: "All applications", count: stageCounts.get("tracked") ?? 0 },
    { key: "active", label: "In play", count: stageCounts.get("active") ?? 0 },
    { key: "closed", label: "Closed", count: stageCounts.get("closed") ?? 0 },
    ...APPLICATION_STATUSES.map((s) => ({ key: s.value, label: s.label, count: stageCounts.get(s.value) ?? 0 })),
  ]);

  /** The empty view's wording, for a filter that matched nothing. */
  const emptyTitle = $derived(
    stage === "active"
      ? "No applications in play"
      : stage === "closed"
        ? "No decided applications"
        : stage === "tracked"
          ? "No applications yet"
          : isStatus(stage)
            ? `Nothing marked ${statusLabel(stage)}`
            : "Nothing here",
  );

  function showEverything() {
    kind = "All";
    clearAll();
    setStage("any");
  }

  // --- keyboard ---

  function typing(target: EventTarget | null): boolean {
    const el = target as HTMLElement | null;
    return !!el && (el.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(el.tagName));
  }

  function onKeydown(e: KeyboardEvent) {
    if (e.defaultPrevented || e.metaKey || e.ctrlKey || e.altKey) return;
    if (e.key === "/" && !typing(e.target)) {
      e.preventDefault();
      searchInput?.focus();
      searchInput?.select();
    } else if (e.key === "Escape" && e.target === searchInput) {
      if (draft) clearQuery();
      else searchInput?.blur();
    }
  }
</script>

<svelte:window onkeydown={onKeydown} />

<div class="flex h-full min-h-0 flex-col">
  <PageHeader title="Saved" {subtitle}>
    <label
      class="flex h-8 w-full max-w-md min-w-0 items-center gap-2 rounded-md border border-line bg-surface px-2.5 transition-colors focus-within:border-brand"
    >
      <Search size={14} class="shrink-0 text-subtle" />
      <input
        bind:this={searchInput}
        value={draft}
        oninput={(e) => onDraft(e.currentTarget.value)}
        type="search"
        placeholder="Search saved roles, stories, events"
        aria-label="Search saved"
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
      {#if !tracking}
        <!-- A segmented control, the way an app picks a mailbox. -->
        <div
          class="hidden items-center rounded-md border border-line bg-surface p-0.5 sm:flex"
          role="group"
          aria-label="Kind"
        >
          {#each KINDS as k (k.key)}
            {@const n = kindCounts.get(k.key) ?? 0}
            {#if k.key === "All" || n > 0 || kind === k.key}
              <button
                onclick={() => (kind = k.key)}
                aria-pressed={kind === k.key}
                class="h-6 rounded px-2.5 text-[12px] font-medium transition-colors
                       {kind === k.key ? 'bg-hover text-foreground' : 'text-subtle hover:text-foreground'}"
              >
                {k.key}
                <span class="ml-0.5 tabular-nums opacity-70">{n}</span>
              </button>
            {/if}
          {/each}
        </div>
      {/if}
    {/snippet}
  </PageHeader>

  <!-- The same bar as Roles. "Your application" is left off: the status row
       below says more, with a count on each. -->
  <RoleFilterBar
    filters={f}
    set={(patch) => Object.assign(savedFilters.filters, patch)}
    items={feed.saved}
    searching={!parsed.empty}
    onClear={clearAll}
    applied={false}
    id="saved-filters"
  />

  {#if (kind === "All" || kind === "Roles" || tracking) && ((stageCounts.get("tracked") ?? 0) > 0 || stage !== "any")}
    <div class="shrink-0 border-b border-line">
      <div
        class="scrollbar-hide flex items-center gap-1.5 overflow-x-auto px-4 py-2"
        role="group"
        aria-label="Filter by application status"
      >
        <ListChecks size={13} class="mr-1 shrink-0 text-subtle" />
        {#each stageChips as chip (chip.key)}
          {#if chip.count === null || chip.count > 0 || stage === chip.key}
            <button
              onclick={() => setStage(chip.key)}
              aria-pressed={stage === chip.key}
              class="inline-flex h-7 shrink-0 items-center gap-1.5 rounded-md px-2.5 text-[12px] transition-colors
                     {stage === chip.key
                ? 'bg-brand font-semibold text-brand-fg'
                : 'border border-line bg-surface font-medium text-muted hover:text-foreground'}"
            >
              {#if isStatus(chip.key)}
                <span class="h-2 w-2 rounded-full {statusDotClass(chip.key)}"></span>
              {/if}
              {chip.label}
              {#if chip.count !== null}
                <span class="tabular-nums opacity-70">{chip.count}</span>
              {/if}
            </button>
          {/if}
        {/each}
      </div>
    </div>
  {/if}

  <div class="min-h-0 flex-1">
    {#if feed.loading}
      <div class="p-2"><RowSkeleton count={8} /></div>
    {:else if feed.saved.length === 0}
      <EmptyState
        icon={Bookmark}
        title="Nothing saved yet"
        body="Save any role, story or event and it stays here — even after the listing ages out of the feed. Saved roles get an application tracker."
        actionLabel="Browse roles"
        onAction={() => goto("/internships")}
      />
    {:else if list.length === 0 && searching && narrowed.length === 0}
      <EmptyState
        icon={Search}
        title="Nothing saved matches"
        body={!parsed.empty && activeFilters === 0
          ? `Nothing you saved matches “${f.query.trim()}”. Try fewer words, or a shorter one — words match at their start, so “eng” finds “engineer”.`
          : "Nothing you saved fits every filter at once. Try dropping one."}
        actionLabel="Clear search and filters"
        onAction={clearAll}
      />
    {:else if list.length === 0}
      <EmptyState
        icon={tracking ? ListChecks : Bookmark}
        title={emptyTitle}
        body={tracking
          ? "Open a saved role and mark it Applied — it will be tracked here through screening, interviews and offers, with the date of every step."
          : "You have saved items, just none that match this view."}
        actionLabel="Show everything saved"
        onAction={showEverything}
      />
    {:else}
      <div class="flex h-full min-h-0">
        <div class="pane w-full lg:w-[400px] lg:shrink-0 lg:border-r lg:border-line">
          {#each visible as item (item.url)}
            <ItemRow
              {item}
              variant={wide ? "dense" : "band"}
              lead={isRole(item) ? "auto" : "type"}
              meta={metaFor(item)}
              dismissable={false}
              selected={selected?.url === item.url}
              onOpen={(i) => (selected = i)}
              {marks}
            />
          {/each}
          <InfiniteScroll {shown} total={list.length} noun="items" onMore={() => (shown += PAGE)} />
        </div>
        {#if wide && selected}
          <section class="flex min-w-0 flex-1 flex-col" aria-label="Saved item">
            {#key selected.url}
              <ItemDetail item={selected} dismissable={false} />
            {/key}
          </section>
        {/if}
      </div>
    {/if}
  </div>
</div>

{#if !wide}
  <ItemModal item={selected} onClose={() => (selected = null)} dismissable={false} />
{/if}
