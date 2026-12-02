<script lang="ts">
  import type { ScrapedItem } from "$lib/api";
  import { feed } from "$lib/feed.svelte";
  import {
    APPLIED_FILTERS,
    DEADLINES,
    FRESHNESS,
    HUB_DISCIPLINES,
    INTEREST_SPECIALTY,
    MODALITIES,
    PAY_FLOORS,
    SPECIALTIES,
    TYPES,
    activeFilterCount,
    locationOptions,
    toggle,
    type AppliedFilter,
    type FreshnessLabel,
    type Modality,
    type TypeFilter,
  } from "$lib/filters";
  import { ChevronDown, Filter, X } from "$lib/icons";
  import type { DeadlineFilter, RolesFilters } from "$lib/roles.svelte";

  // The filter strip under a search field: a Filters drawer with every facet,
  // then chips. What is on is filled and carries a cross, what is off is an
  // outline, and nothing that is on ever hides in the drawer. Shared by Roles
  // and Saved, so the two filter the same way and cannot drift apart. Each
  // page owns its filter state and runs the pass; the bar only reads the
  // state and hands every change back through `set`.
  let {
    filters: f,
    set,
    items,
    searching = false,
    onClear,
    applied = true,
    id,
  }: {
    /** The page's live filter state. Read here, never written. */
    filters: RolesFilters;
    /** Applies a change to the page's filters. */
    set: (patch: Partial<RolesFilters>) => void;
    /** The list being filtered, which the Source facet is built from. */
    items: readonly ScrapedItem[];
    /** A search is on, so "Clear all" has something to clear with no chip on. */
    searching?: boolean;
    onClear: () => void;
    /** Offer "Your application". Off where the page filters by status itself. */
    applied?: boolean;
    /** The drawer's id, for the toggle's `aria-controls`. */
    id: string;
  } = $props();

  let moreOpen = $state(false);

  const allSources = $derived([...new Set(items.map((i) => i.source_platform))].sort());
  const locations = $derived(locationOptions(feed.setupOptions.regions));
  const levels = $derived(feed.setupOptions.seniority);

  const activeFilters = $derived(activeFilterCount(f));
  const narrowed = $derived(activeFilters > 0 || searching);

  type Chip = { key: string; label: string; active: boolean; onToggle: () => void };

  /**
   * The chips on the bar itself: everything currently on, then a few worth
   * reaching for, chosen from the reader's own profile — their home region,
   * the specialties their interests name, the levels they said they want —
   * rather than one city and one stack for everybody.
   */
  const quickChips = $derived.by(() => {
    const chips: Chip[] = [];
    const p = feed.prefs;

    for (const t of TYPES) {
      if (t === "All") continue;
      // Only offer the kind the reader collects both of; with one, the chip filters nothing.
      if (!(p.internships && p.jobs) && f.type !== t) continue;
      chips.push({
        key: `type:${t}`,
        label: t === "Job" ? "Jobs" : "Internships",
        active: f.type === t,
        onToggle: () => set({ type: f.type === t ? "All" : t }),
      });
    }

    for (const m of MODALITIES) {
      if (m === "All") continue;
      if (m === "Remote" || f.modality === m)
        chips.push({
          key: `mode:${m}`,
          label: m,
          active: f.modality === m,
          onToggle: () => set({ modality: f.modality === m ? "All" : m }),
        });
    }

    const home = feed.homeRegion;
    for (const l of locations) {
      if (l === home || f.locations.includes(l))
        chips.push({
          key: `loc:${l}`,
          label: l,
          active: f.locations.includes(l),
          onToggle: () => set({ locations: toggle(f.locations, l) }),
        });
    }

    const fromInterests = new Set(
      feed.interests.map((i) => INTEREST_SPECIALTY[i]).filter(Boolean).slice(0, 2),
    );
    for (const s of SPECIALTIES) {
      if (fromInterests.has(s) || f.specialties.includes(s))
        chips.push({
          key: `spec:${s}`,
          label: s,
          active: f.specialties.includes(s),
          onToggle: () => set({ specialties: toggle(f.specialties, s) }),
        });
    }

    const wantedLevels = new Set(feed.targetSeniority);
    for (const l of levels) {
      if (wantedLevels.has(l) || f.seniority.includes(l))
        chips.push({
          key: `lvl:${l}`,
          label: l,
          active: f.seniority.includes(l),
          onToggle: () => set({ seniority: toggle(f.seniority, l) }),
        });
    }

    const week = FRESHNESS[2].label;
    for (const fr of FRESHNESS) {
      if (fr.label === "Any time") continue;
      if (fr.label === week || f.freshness === fr.label)
        chips.push({
          key: `fresh:${fr.label}`,
          label: fr.label === week ? "Posted this week" : fr.label,
          active: f.freshness === fr.label,
          onToggle: () => set({ freshness: f.freshness === fr.label ? "Any time" : fr.label }),
        });
    }

    if (f.deadline !== "Any")
      chips.push({
        key: "deadline",
        label: f.deadline,
        active: true,
        onToggle: () => set({ deadline: "Any" }),
      });
    if (f.minPay !== null)
      chips.push({
        key: "pay",
        label: `${formatK(f.minPay)}+/yr`,
        active: true,
        onToggle: () => set({ minPay: null }),
      });
    if (f.payDisclosed && f.minPay === null)
      chips.push({ key: "paid", label: "States pay", active: true, onToggle: () => set({ payDisclosed: false }) });

    for (const s of f.sources)
      chips.push({ key: `src:${s}`, label: s, active: true, onToggle: () => set({ sources: toggle(f.sources, s) }) });

    if (f.discipline !== "All")
      chips.push({ key: "disc", label: f.discipline, active: true, onToggle: () => set({ discipline: "All" }) });

    if (feed.skills.length > 0)
      chips.push({
        key: "match",
        label: "60%+ skill match",
        active: f.goodMatchOnly,
        onToggle: () => set({ goodMatchOnly: !f.goodMatchOnly }),
      });

    // Offered once there is something to hide: a reader who has applied
    // somewhere is the one who wants those roles out of the way. An "on"
    // chip shows wherever it is set, so a stored filter is never invisible.
    if (f.applied !== "Any")
      chips.push({ key: "applied", label: f.applied, active: true, onToggle: () => set({ applied: "Any" }) });
    else if (applied && feed.applicationStatuses.size > 0)
      chips.push({ key: "applied", label: "Not applied", active: false, onToggle: () => set({ applied: "Not applied" }) });

    // On before off, so what you have chosen reads left to right.
    return [...chips.filter((c) => c.active), ...chips.filter((c) => !c.active)];
  });

  function formatK(n: number): string {
    return `$${Math.round(n / 1000)}k`;
  }
</script>

{#snippet facet(label: string, options: readonly string[], current: string[], onToggle: (v: string) => void)}
  <div class="flex flex-col gap-1.5">
    <p class="eyebrow">{label}</p>
    <div class="flex flex-wrap gap-1">
      {#each options as option (option)}
        {@const active = current.includes(option)}
        <button
          onclick={() => onToggle(option)}
          aria-pressed={active}
          class="chip {active
            ? 'bg-brand text-brand-fg'
            : 'border border-line bg-surface text-muted hover:border-subtle/60 hover:text-foreground'}"
        >
          {option}
        </button>
      {/each}
    </div>
  </div>
{/snippet}

<div class="shrink-0 border-b border-line">
  <div class="scrollbar-hide flex items-center gap-1.5 overflow-x-auto px-4 py-2 lg:flex-wrap">
    <button
      onclick={() => (moreOpen = !moreOpen)}
      aria-expanded={moreOpen}
      aria-controls={id}
      class="inline-flex h-7 shrink-0 items-center gap-1.5 rounded-md border px-2.5 text-[12px] font-medium transition-colors
             {moreOpen || activeFilters > 0
        ? 'border-brand/40 bg-brand-soft text-brand-soft-fg'
        : 'border-line bg-surface text-muted hover:text-foreground'}"
    >
      <Filter size={12} strokeWidth={2.25} class="shrink-0" />
      Filters
      {#if activeFilters > 0}
        <span class="tabular-nums">{activeFilters}</span>
      {/if}
      <ChevronDown size={12} strokeWidth={2.25} class="shrink-0 transition-transform {moreOpen ? 'rotate-180' : ''}" />
    </button>
    <span class="mx-0.5 h-4 w-px shrink-0 bg-line" aria-hidden="true"></span>
    {#each quickChips as chip (chip.key)}
      <button
        onclick={chip.onToggle}
        aria-pressed={chip.active}
        class="inline-flex h-7 shrink-0 items-center gap-1 rounded-md px-2.5 text-[12px] transition-colors
               {chip.active
          ? 'bg-brand font-semibold text-brand-fg'
          : 'border border-line bg-surface font-medium text-muted hover:border-subtle/60 hover:text-foreground'}"
      >
        {chip.label}
        {#if chip.active}
          <X size={11} strokeWidth={2.5} class="shrink-0 opacity-80" />
        {/if}
      </button>
    {/each}
    {#if narrowed}
      <button onclick={onClear} class="ml-1 shrink-0 text-[12px] font-medium text-subtle hover:text-foreground">
        Clear all
      </button>
    {/if}
  </div>

  {#if moreOpen}
    <div
      {id}
      class="pane animate-fade-in grid max-h-[45vh] gap-4 border-t border-line-soft bg-sidebar px-4 py-3 lg:grid-cols-3"
    >
      {@render facet("Type", TYPES.filter((t) => t !== "All"), f.type === "All" ? [] : [f.type], (v) => set({ type: f.type === v ? "All" : (v as TypeFilter) }))}
      {@render facet("Level", levels, f.seniority, (v) => set({ seniority: toggle(f.seniority, v) }))}
      {@render facet("Work mode", MODALITIES.filter((m) => m !== "All"), f.modality === "All" ? [] : [f.modality], (v) => set({ modality: f.modality === v ? "All" : (v as Modality) }))}
      {@render facet("Specialty", SPECIALTIES, f.specialties, (v) => set({ specialties: toggle(f.specialties, v) }))}
      {@render facet("Location", locations, f.locations, (v) => set({ locations: toggle(f.locations, v) }))}
      {@render facet("Posted within", FRESHNESS.map((fr) => fr.label), [f.freshness], (v) => set({ freshness: v as FreshnessLabel }))}
      {@render facet("Pay at least (per year)", PAY_FLOORS.map(formatK), f.minPay === null ? [] : [formatK(f.minPay)], (v) => {
        const n = PAY_FLOORS.find((p) => formatK(p) === v) ?? null;
        set({ minPay: f.minPay === n ? null : n });
      })}
      {@render facet("Pay", ["States pay"], f.payDisclosed ? ["States pay"] : [], () => set({ payDisclosed: !f.payDisclosed }))}
      {@render facet("Deadline", DEADLINES.filter((d) => d !== "Any"), f.deadline === "Any" ? [] : [f.deadline], (v) => set({ deadline: f.deadline === v ? "Any" : (v as DeadlineFilter) }))}
      {#if applied}
        {@render facet("Your application", APPLIED_FILTERS.filter((a) => a !== "Any"), f.applied === "Any" ? [] : [f.applied], (v) => set({ applied: f.applied === v ? "Any" : (v as AppliedFilter) }))}
      {/if}
      {@render facet("Discipline", HUB_DISCIPLINES, [f.discipline], (v) => set({ discipline: v }))}
      <div class="lg:col-span-2">
        {@render facet("Source", allSources, f.sources, (v) => set({ sources: toggle(f.sources, v) }))}
      </div>
      <p class="text-[12px] text-subtle lg:col-span-3">
        Level and pay only match postings that state them. Pay is compared per year, in the
        posting's own currency.
      </p>
    </div>
  {/if}
</div>
