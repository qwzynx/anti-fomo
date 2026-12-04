<script lang="ts" module>
  // Kept outside the component so a city picked here is still picked after a
  // trip to Roles and back. Not persisted: unlike a saved search, it is a
  // glance, not a setting.
  const picked = $state<{ city: string | null; source: string | null; when: When; day: string | null }>({
    city: null,
    source: null,
    when: "Any time",
    day: null,
  });

  type When = "Any time" | "Today" | "This week" | "This weekend" | "Next 30 days";
  const WHENS: When[] = ["Any time", "Today", "This week", "This weekend", "Next 30 days"];

  const DAY_LONG = new Intl.DateTimeFormat(undefined, { weekday: "long", month: "long", day: "numeric" });
  const CLOCK = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" });
  const MONTH_YEAR = new Intl.DateTimeFormat(undefined, { month: "long", year: "numeric" });
  const SHORT_DAY = new Intl.DateTimeFormat(undefined, { weekday: "short", month: "short", day: "numeric" });
  const WEEKDAYS = Array.from({ length: 7 }, (_, i) =>
    new Intl.DateTimeFormat(undefined, { weekday: "narrow" }).format(new Date(2026, 10, 1 + i)),
  );
</script>

<script lang="ts">
  import { openUrl } from "@tauri-apps/plugin-opener";
  import type { ScrapedItem } from "$lib/api";
  import EmptyState from "$lib/components/EmptyState.svelte";
  import InfiniteScroll from "$lib/components/InfiniteScroll.svelte";
  import ItemModal from "$lib/components/ItemModal.svelte";
  import PageHeader from "$lib/components/PageHeader.svelte";
  import RowSkeleton from "$lib/components/RowSkeleton.svelte";
  import { feed } from "$lib/feed.svelte";
  import { ArrowUpRight, Bookmark, BookmarkCheck, CalendarDays, ChevronLeft, ChevronRight, Trophy } from "$lib/icons";
  import { closesLabel, eventDate } from "$lib/item";
  import { toast } from "$lib/toast.svelte";

  // Events, Luma-style: what is on, day by day, with the city you are in one
  // tap away and a month at a glance beside it.
  //
  // Two kinds of thing arrive as events. A meetup or a talk happens at a time,
  // and goes on the agenda. An open call — a hackathon taking entries — has a
  // deadline rather than a start, and a day on the agenda would be a lie about
  // when it happens, so those get their own list.
  //
  // `feed.events` is every event still to come, already in date order, from
  // its own command (a week of meetups can rank out of the feed's 400).

  /** Events per page of the agenda. */
  const PAGE = 30;
  const CITIES_SHOWN = 8;
  const CALLS_SHOWN = 5;

  let selected = $state<ScrapedItem | null>(null);
  let shown = $state(PAGE);
  let allCalls = $state(false);
  /** The month the calendar shows, as its first day. */
  let month = $state(startOfMonth(new Date()));

  const now = new Date();
  const today = startOfDay(now);

  /** A day's key, local time: what the agenda groups by and the calendar dots. */
  function dayKey(d: Date): string {
    return `${d.getFullYear()}-${d.getMonth() + 1}-${d.getDate()}`;
  }

  function fromKey(key: string): Date {
    const [y, m, d] = key.split("-").map(Number);
    return new Date(y, m - 1, d);
  }

  function startOfDay(d: Date): number {
    return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  }

  function startOfMonth(d: Date): Date {
    return new Date(d.getFullYear(), d.getMonth(), 1);
  }

  /**
   * A city as a key: the part before the comma, without accents, so "Montréal,
   * QC", "Montreal, QC" and "Toronto, Ontario" / "Toronto, ON" land together.
   */
  function cityKey(location: string | null | undefined): string | null {
    const first = location?.split("|")[0].split(",")[0].trim();
    if (!first) return null;
    return first.normalize("NFD").replace(/[̀-ͯ]/g, "").toLowerCase();
  }

  /** Each event's date and city, worked out once per snapshot of the list. */
  const facts = $derived(
    new Map(
      feed.events.map((e) => {
        const at = new Date(eventDate(e));
        return [e.url, { at, day: dayKey(at), city: cityKey(e.location) }] as const;
      }),
    ),
  );

  const calls = $derived(feed.events.filter((e) => e.closes_at));
  const dated = $derived(feed.events.filter((e) => !e.closes_at));

  /** Cities with something on, busiest first, each under its most common spelling. */
  const cities = $derived.by(() => {
    const by = new Map<string, { n: number; names: Map<string, number> }>();
    for (const e of dated) {
      const key = facts.get(e.url)?.city;
      if (!key) continue;
      const name = e.location!.split("|")[0].split(",")[0].trim();
      const c = by.get(key) ?? { n: 0, names: new Map() };
      c.n++;
      c.names.set(name, (c.names.get(name) ?? 0) + 1);
      by.set(key, c);
    }
    return [...by.entries()]
      .map(([key, c]) => ({ key, n: c.n, name: [...c.names.entries()].sort((a, b) => b[1] - a[1])[0][0] }))
      .sort((a, b) => b.n - a.n);
  });
  const cityName = $derived(cities.find((c) => c.key === picked.city)?.name ?? null);
  /** The busiest, plus the picked one wherever it ranks. */
  const cityPills = $derived(
    cities.filter((c, i) => i < CITIES_SHOWN || c.key === picked.city),
  );

  const sources = $derived.by(() => {
    const n = new Map<string, number>();
    for (const e of feed.events) n.set(e.source_platform, (n.get(e.source_platform) ?? 0) + 1);
    return [...n.entries()].sort((a, b) => b[1] - a[1]);
  });

  /** The window a "when" pill means, as [from, to) in epoch ms. */
  function windowFor(when: When): [number, number] {
    const day = 86_400_000;
    const dow = new Date(today).getDay(); // 0 = Sunday
    switch (when) {
      case "Today":
        return [0, today + day];
      case "This week":
        return [0, today + (7 - dow) * day + day]; // through Sunday
      case "This weekend": {
        const sat = today + ((6 - dow + 7) % 7) * day;
        // On a Sunday the weekend is today.
        return dow === 0 ? [0, today + day] : [sat, sat + 2 * day];
      }
      case "Next 30 days":
        return [0, today + 30 * day];
      default:
        return [0, Infinity];
    }
  }

  /** The agenda: dated events through the city, source, when and day filters. */
  const agenda = $derived.by(() => {
    const [from, to] = windowFor(picked.when);
    return dated.filter((e) => {
      const f = facts.get(e.url)!;
      if (picked.city && f.city !== picked.city) return false;
      if (picked.source && e.source_platform !== picked.source) return false;
      if (picked.day && f.day !== picked.day) return false;
      const t = f.at.getTime();
      return t >= from && t < to;
    });
  });

  const openCalls = $derived(picked.source ? calls.filter((e) => e.source_platform === picked.source) : calls);

  /** The page of the agenda on screen, grouped by day. */
  const days = $derived.by(() => {
    const groups: { key: string; label: string; events: ScrapedItem[] }[] = [];
    for (const e of agenda.slice(0, shown)) {
      const f = facts.get(e.url)!;
      const last = groups.at(-1);
      if (last && last.key === f.day) last.events.push(e);
      else groups.push({ key: f.day, label: dayLabel(f.at), events: [e] });
    }
    return groups;
  });

  const weekCount = $derived.by(() => {
    const [, to] = windowFor("This week");
    return dated.filter((e) => {
      const f = facts.get(e.url)!;
      return (!picked.city || f.city === picked.city) && f.at.getTime() < to;
    }).length;
  });

  /** Which days of the calendar's month have something on, under the city and source picked. */
  const busy = $derived.by(() => {
    const set = new Set<string>();
    for (const e of dated) {
      const f = facts.get(e.url)!;
      if (picked.city && f.city !== picked.city) continue;
      if (picked.source && e.source_platform !== picked.source) continue;
      set.add(f.day);
    }
    return set;
  });

  const grid = $derived.by(() => {
    const first = month.getDay();
    const count = new Date(month.getFullYear(), month.getMonth() + 1, 0).getDate();
    const cells: ({ n: number; key: string; past: boolean; isToday: boolean } | null)[] = [];
    for (let i = 0; i < first; i++) cells.push(null);
    for (let n = 1; n <= count; n++) {
      const d = new Date(month.getFullYear(), month.getMonth(), n);
      const t = d.getTime();
      cells.push({ n, key: dayKey(d), past: t < today, isToday: t === today });
    }
    return cells;
  });
  const thisMonth = $derived(month.getTime() === startOfMonth(now).getTime());

  // A new filter starts the agenda from the top.
  $effect(() => {
    void picked.city;
    void picked.source;
    void picked.when;
    void picked.day;
    shown = PAGE;
  });

  function dayLabel(at: Date): string {
    const diff = Math.round((startOfDay(at) - today) / 86_400_000);
    if (diff <= 0) return "Today";
    if (diff === 1) return "Tomorrow";
    return DAY_LONG.format(at);
  }

  /** "6:30" and "PM" apart, for the time tile. */
  function clock(at: Date): { time: string; period: string } {
    let time = "";
    let period = "";
    for (const p of CLOCK.formatToParts(at)) {
      if (p.type === "dayPeriod") period = p.value;
      else if (p.type !== "literal" || time) time += p.value;
    }
    return { time: time.trim(), period: period.toUpperCase() };
  }

  function pickDay(key: string) {
    picked.day = picked.day === key ? null : key;
    if (picked.day) picked.when = "Any time";
  }

  function clearAll() {
    picked.city = null;
    picked.source = null;
    picked.when = "Any time";
    picked.day = null;
  }

  async function open(item: ScrapedItem) {
    try {
      await openUrl(item.url);
    } catch (e) {
      toast.error("open the link", e);
    }
  }

  const narrowed = $derived(picked.city !== null || picked.source !== null || picked.when !== "Any time" || picked.day !== null);
  const heading = $derived(cityName ? `Events in ${cityName}` : "Upcoming events");
  const subtitle = $derived(
    `${weekCount} this week${cityName ? ` in ${cityName}` : ""} · ${dated.length.toLocaleString()} coming up`,
  );
</script>

{#snippet pills()}
  <div class="flex flex-col gap-2" role="group" aria-label="City">
    <h3 class="font-display text-[15px] font-bold">City</h3>
    <div class="flex flex-wrap gap-1.5">
      <button onclick={() => (picked.city = null)} aria-pressed={picked.city === null} class="pill {picked.city === null ? 'pill-on' : ''}">
        Everywhere
      </button>
      {#each cityPills as c (c.key)}
        <button
          onclick={() => (picked.city = picked.city === c.key ? null : c.key)}
          aria-pressed={picked.city === c.key}
          class="pill {picked.city === c.key ? 'pill-on' : ''}"
        >
          {c.name}<span class="text-[12px] tabular-nums opacity-70">{c.n}</span>
        </button>
      {/each}
    </div>
  </div>
  <div class="flex flex-col gap-2" role="group" aria-label="When">
    <h3 class="font-display text-[15px] font-bold">When</h3>
    <div class="flex flex-wrap gap-1.5">
      {#each WHENS as w (w)}
        <button
          onclick={() => {
            picked.when = w;
            picked.day = null;
          }}
          aria-pressed={picked.when === w && !picked.day}
          class="pill {picked.when === w && !picked.day ? 'pill-on' : ''}"
        >
          {w}
        </button>
      {/each}
    </div>
  </div>
  {#if sources.length > 1}
    <div class="flex flex-col gap-2" role="group" aria-label="Source">
      <h3 class="font-display text-[15px] font-bold">Source</h3>
      <div class="flex flex-wrap gap-1.5">
        {#each sources as [name, n] (name)}
          <button
            onclick={() => (picked.source = picked.source === name ? null : name)}
            aria-pressed={picked.source === name}
            class="pill {picked.source === name ? 'pill-on' : ''}"
          >
            {name}<span class="text-[12px] tabular-nums opacity-70">{n}</span>
          </button>
        {/each}
      </div>
    </div>
  {/if}
{/snippet}

{#snippet callList(list: ScrapedItem[])}
  {#each list as e (e.url)}
    <button onclick={() => (selected = e)} class="flex flex-col items-start text-left">
      <span class="line-clamp-2 text-[14px] leading-snug font-semibold hover:text-brand">{e.title}</span>
      <span class="text-[12.5px] text-subtle">
        {[e.location?.split("|")[0].trim(), closesLabel(e) ?? `Closes ${SHORT_DAY.format(new Date(e.closes_at!))}`]
          .filter(Boolean)
          .join(" · ")}
      </span>
    </button>
  {/each}
{/snippet}

<div class="flex h-full min-h-0 flex-col">
  <PageHeader title="Events" {subtitle} desktop={false} />

  <div class="pane flex-1">
    {#if feed.loading}
      <div class="mx-auto max-w-3xl p-4"><RowSkeleton count={6} /></div>
    {:else if feed.events.length === 0}
      <EmptyState
        icon={CalendarDays}
        title={feed.refreshing ? "Collecting events…" : "No upcoming events cached"}
        body={feed.refreshing
          ? "Events appear here as each source finishes."
          : "Turn on event sources in Settings, or refresh to pull what is coming up."}
        actionLabel={feed.refreshing ? "Stop" : "Refresh now"}
        onAction={() => (feed.refreshing ? feed.stop() : feed.refresh(true))}
      />
    {:else}
      <div
        class="mx-auto grid w-full max-w-[1240px] items-start gap-6 px-4 py-5 sm:px-6 md:py-7 lg:grid-cols-[240px_minmax(0,1fr)] xl:grid-cols-[240px_minmax(0,1fr)_300px]"
      >
        <!-- Left: what to show. Sticky beside a long agenda. -->
        <aside class="card sticky top-0 hidden flex-col gap-5 p-5 lg:flex" aria-label="Filters">
          {@render pills()}
          {#if narrowed}
            <button onclick={clearAll} class="self-start text-[13px] font-semibold text-brand">Clear all</button>
          {/if}
        </aside>

        <!-- Centre: the agenda. -->
        <section class="flex min-w-0 flex-col gap-4" aria-label="Agenda">
          <div>
            <h1 class="text-[28px] leading-tight font-bold sm:text-[32px]">{heading}</h1>
            <p class="mt-1 text-[15px] text-muted">{subtitle}</p>
          </div>

          <!-- Below lg the rail is gone, so its pills come up here. -->
          <div class="flex flex-col gap-4 lg:hidden">
            {@render pills()}
          </div>

          {#if picked.day}
            <div class="flex items-center gap-2 text-[14px]">
              <span class="chip bg-foreground px-3 py-1 text-[13px] text-background">
                {DAY_LONG.format(fromKey(picked.day))}
              </span>
              <button onclick={() => (picked.day = null)} class="font-semibold text-brand">Show every day</button>
            </div>
          {/if}

          <!-- Below xl the right rail is gone, so open calls come in here. -->
          {#if openCalls.length > 0}
            <div class="card flex flex-col gap-3 p-5 xl:hidden">
              <h2 class="flex items-center gap-2 text-[17px] font-bold">
                <Trophy size={17} class="text-star" />Hackathons open now
              </h2>
              <div class="grid gap-3 sm:grid-cols-2">
                {@render callList(openCalls.slice(0, 4))}
              </div>
            </div>
          {/if}

          {#if agenda.length === 0}
            <div class="card">
              <EmptyState
                icon={CalendarDays}
                title="Nothing on"
                body={cityName
                  ? `Nothing in ${cityName} fits. Try another week, or everywhere.`
                  : "Nothing fits every filter at once. Try dropping one."}
                actionLabel="Clear filters"
                onAction={clearAll}
              />
            </div>
          {/if}

          {#each days as d (d.key)}
            <section class="card p-2" aria-label={d.label}>
              <h2 class="px-3 pt-2.5 pb-1.5 text-[16px] font-bold">{d.label}</h2>
              {#each d.events as e (e.url)}
                {@const at = facts.get(e.url)!.at}
                {@const c = clock(at)}
                {@const saved = feed.isSaved(e.url)}
                <article class="flex items-center gap-3.5 rounded-[14px] px-3 py-3 transition-colors hover:bg-hover">
                  <div
                    class="flex h-[52px] w-[52px] shrink-0 flex-col items-center justify-center rounded-[14px] bg-event-soft leading-tight text-event"
                    aria-hidden="true"
                  >
                    <span class="text-[13px] font-bold tabular-nums">{c.time}</span>
                    <span class="text-[10px] font-bold tracking-wider">{c.period}</span>
                  </div>
                  <div class="min-w-0 flex-1">
                    <h3 class="font-display text-[16.5px] leading-snug font-bold {feed.isSeen(e.url) ? 'text-muted' : ''}">
                      <button onclick={() => (selected = e)} class="line-clamp-2 text-left hover:text-brand">{e.title}</button>
                    </h3>
                    <p class="truncate text-[13px] text-subtle">
                      {[e.location?.split("|")[0].trim(), e.source_platform].filter(Boolean).join(" · ")}
                    </p>
                  </div>
                  <button
                    onclick={() => feed.toggleSaved(e)}
                    aria-pressed={saved}
                    aria-label={saved ? "Remove from saved" : "Save this event"}
                    class="btn-soft h-10 shrink-0 max-sm:w-10 max-sm:px-0 {saved
                      ? 'bg-brand-soft text-brand-soft-fg hover:bg-brand-soft'
                      : ''}"
                  >
                    {#if saved}
                      <BookmarkCheck size={16} strokeWidth={2.4} /><span class="max-sm:hidden">Saved</span>
                    {:else}
                      <Bookmark size={16} /><span class="max-sm:hidden">Save</span>
                    {/if}
                  </button>
                  <button
                    onclick={() => open(e)}
                    aria-label="Open the event page"
                    title="Event page"
                    class="flex h-10 w-10 shrink-0 items-center justify-center rounded-full bg-brand text-brand-fg transition-colors hover:bg-brand-hover"
                  >
                    <ArrowUpRight size={17} strokeWidth={2.4} />
                  </button>
                </article>
              {/each}
            </section>
          {/each}
          {#if agenda.length > 0}
            <InfiniteScroll {shown} total={agenda.length} noun="events" onMore={() => (shown += PAGE)} />
          {/if}
        </section>

        <!-- Right: the month, and what is taking entries. -->
        <aside class="sticky top-0 hidden flex-col gap-4 xl:flex" aria-label="Calendar">
          <section class="card flex flex-col gap-3 p-5">
            <div class="flex items-center justify-between">
              <h2 class="text-[17px] font-bold">{MONTH_YEAR.format(month)}</h2>
              <div class="flex gap-1">
                <button
                  onclick={() => (month = new Date(month.getFullYear(), month.getMonth() - 1, 1))}
                  disabled={thisMonth}
                  aria-label="Previous month"
                  class="flex h-8 w-8 items-center justify-center rounded-full bg-hover text-muted hover:text-foreground disabled:opacity-40"
                >
                  <ChevronLeft size={16} />
                </button>
                <button
                  onclick={() => (month = new Date(month.getFullYear(), month.getMonth() + 1, 1))}
                  aria-label="Next month"
                  class="flex h-8 w-8 items-center justify-center rounded-full bg-hover text-muted hover:text-foreground"
                >
                  <ChevronRight size={16} />
                </button>
              </div>
            </div>
            <div class="grid grid-cols-7 gap-0.5 text-center text-[12px]">
              {#each WEEKDAYS as w, i (i)}
                <span class="pb-1 font-bold text-subtle">{w}</span>
              {/each}
              {#each grid as cell, i (i)}
                {#if cell}
                  {@const on = busy.has(cell.key)}
                  {@const chosen = picked.day === cell.key}
                  <button
                    onclick={() => pickDay(cell.key)}
                    disabled={!on}
                    aria-pressed={chosen}
                    aria-label="{cell.n}{on ? ', has events' : ''}"
                    class="flex h-9 flex-col items-center justify-center gap-0.5 rounded-full tabular-nums transition-colors
                           {chosen
                      ? 'bg-foreground font-bold text-background'
                      : cell.isToday
                        ? 'bg-brand-soft font-bold text-brand-soft-fg'
                        : cell.past
                          ? 'text-subtle/60'
                          : on
                            ? 'font-semibold hover:bg-hover'
                            : 'text-subtle'}"
                  >
                    {cell.n}
                    <span class="h-1 w-1 rounded-full {on ? (chosen ? 'bg-background' : 'bg-event') : 'bg-transparent'}"></span>
                  </button>
                {:else}
                  <span></span>
                {/if}
              {/each}
            </div>
          </section>

          {#if openCalls.length > 0}
            <section class="card flex flex-col gap-3.5 p-5">
              <h2 class="flex items-center gap-2 text-[17px] font-bold">
                <Trophy size={17} class="text-star" />Hackathons open now
              </h2>
              {@render callList(allCalls ? openCalls : openCalls.slice(0, CALLS_SHOWN))}
              {#if openCalls.length > CALLS_SHOWN}
                <button onclick={() => (allCalls = !allCalls)} class="self-start text-[13px] font-semibold text-brand">
                  {allCalls ? "Show fewer" : `Show all ${openCalls.length}`}
                </button>
              {/if}
            </section>
          {/if}
        </aside>
      </div>
    {/if}
  </div>
</div>

<ItemModal item={selected} onClose={() => (selected = null)} />
