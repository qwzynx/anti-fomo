<script lang="ts">
  import { goto } from "$app/navigation";
  import { logoFor, type ScrapedItem } from "$lib/api";
  import { statusInfo, type Phase } from "$lib/applications";
  import EmptyState from "$lib/components/EmptyState.svelte";
  import FeedCard from "$lib/components/FeedCard.svelte";
  import InfiniteScroll from "$lib/components/InfiniteScroll.svelte";
  import ItemModal from "$lib/components/ItemModal.svelte";
  import PageHeader from "$lib/components/PageHeader.svelte";
  import ProfileCard from "$lib/components/ProfileCard.svelte";
  import RowSkeleton from "$lib/components/RowSkeleton.svelte";
  import { feed } from "$lib/feed.svelte";
  import { Flame, Inbox, Sparkles } from "$lib/icons";
  import { closesInDays, closesLabel, eventDate, splitTitle } from "$lib/item";
  import { roles } from "$lib/roles.svelte";

  // Home: one ranked feed of cards, with what the ranking knows about you on
  // the left and what needs acting on — deadlines, applications — on the right.
  //
  // The feed is Rust's top 400 across every kind of item, already in rank
  // order; this page only narrows it by kind and pages it in. Filtering by
  // anything finer belongs on Roles.

  type Kind = "All" | "Roles" | "Events" | "Reading";

  /** Cards per page. A card is four times a list row, so fewer than a list's 40. */
  const PAGE = 12;
  const CLOSING_SHOWN = 4;

  let selected = $state<ScrapedItem | null>(null);
  let kind = $state<Kind>("All");
  let shown = $state(PAGE);

  const now = $derived(Date.now());

  /**
   * The feed without anything already over. An event is judged by the date it is about (a
   * hackathon's deadline, not the day entries opened), the same way Events judges it.
   */
  const live = $derived(
    feed.items.filter((i) => i.item_type !== "Event" || new Date(eventDate(i)).getTime() >= now),
  );

  const counts = $derived.by(() => {
    const c: Record<Kind, number> = { All: live.length, Roles: 0, Events: 0, Reading: 0 };
    for (const i of live) c[kindOf(i)]++;
    return c;
  });

  /** The kinds worth a pill: the ones this feed actually has. */
  const kinds = $derived((["All", "Roles", "Events", "Reading"] as Kind[]).filter((k) => k === "All" || counts[k] > 0));

  const list = $derived(kind === "All" ? live : live.filter((i) => kindOf(i) === kind));
  const visible = $derived(list.slice(0, shown));

  /**
   * Strong postings that are about to close. Rust ranks "about to" against the clock at the last
   * re-rank, which can be up to an hour old, so a deadline that has since passed is dropped here
   * rather than shown as a last call it no longer is.
   */
  const closing = $derived(feed.lastCall.filter((i) => (closesInDays(i) ?? -1) >= 0));

  /** What actually changed, which is the one number a home page owes you. */
  const fresh = $derived.by(() => {
    const cutoff = now - 24 * 3600 * 1000;
    return feed.items.filter((i) => !feed.isSeen(i.url) && new Date(i.timestamp).getTime() >= cutoff).length;
  });

  /** Applications by where they stand. Read only here, so only Home subscribes to every change. */
  const stages = $derived.by(() => {
    const by: Record<Phase, number> = { applied: 0, interviewing: 0, offer: 0, closed: 0 };
    for (const status of feed.applicationStatuses.values()) {
      const info = statusInfo(status);
      if (info) by[info.phase]++;
    }
    const total = by.applied + by.interviewing + by.offer + by.closed;
    return { by, total };
  });

  const STAGE_ROWS: { phase: Phase; label: string; bar: string }[] = [
    { phase: "applied", label: "Applied", bar: "bg-brand" },
    { phase: "interviewing", label: "Interviews", bar: "bg-event" },
    { phase: "offer", label: "Offers", bar: "bg-job" },
    { phase: "closed", label: "Closed", bar: "bg-subtle/40" },
  ];

  const today = new Intl.DateTimeFormat(undefined, { weekday: "long", month: "long", day: "numeric" }).format(new Date());

  function kindOf(i: ScrapedItem): Exclude<Kind, "All"> {
    if (i.item_type === "Internship" || i.item_type === "Job") return "Roles";
    if (i.item_type === "Event") return "Events";
    return "Reading";
  }

  function pick(next: Kind) {
    kind = next;
    shown = PAGE;
  }

  async function seeClosing() {
    roles.set({ deadline: "Closing this week" });
    await goto("/internships");
  }
</script>

{#snippet closingRow(item: ScrapedItem)}
  {@const parts = splitTitle(item)}
  {@const logo = logoFor(item.url)}
  <button onclick={() => (selected = item)} class="flex w-full items-start gap-3 text-left">
    <span class="flex h-10 w-10 shrink-0 items-center justify-center overflow-hidden rounded-xl border border-line-soft bg-white">
      {#if logo}
        <img src={logo} alt="" width="40" height="40" loading="lazy" class="h-full w-full object-contain p-1.5" />
      {:else}
        <span class="font-display text-[15px] font-bold text-brand-soft-fg">{(item.company ?? parts.primary).charAt(0)}</span>
      {/if}
    </span>
    <span class="flex min-w-0 flex-col items-start gap-0.5">
      <span class="line-clamp-2 text-[14px] leading-snug font-semibold hover:text-brand">{parts.primary}</span>
      <span class="truncate text-[12px] text-subtle">{item.company ?? parts.secondary ?? item.source_platform}</span>
      <span class="chip bg-star-soft px-2 py-0.5 text-star">{closesLabel(item)}</span>
    </span>
  </button>
{/snippet}

<div class="flex h-full min-h-0 flex-col">
  <PageHeader title="Home" subtitle={fresh > 0 ? `${fresh} new since yesterday` : undefined} desktop={false} />

  <div class="pane flex-1">
    {#if feed.loading}
      <div class="mx-auto max-w-3xl p-4"><RowSkeleton count={10} /></div>
    {:else if feed.items.length === 0}
      <EmptyState
        icon={Inbox}
        title={feed.refreshing ? "Collecting your feed…" : "Nothing cached yet"}
        body={feed.refreshing
          ? "Results appear here as each source finishes. You can leave this open, or stop it from the top bar."
          : "Pull the latest listings, stories and events from your sources. It all stays on this device."}
        actionLabel={feed.refreshing ? "Stop" : "Refresh now"}
        onAction={() => (feed.refreshing ? feed.stop() : feed.refresh(true))}
      />
    {:else}
      <div
        class="mx-auto grid w-full max-w-[1240px] items-start gap-6 px-4 py-5 sm:px-6 md:py-7 lg:grid-cols-[250px_minmax(0,1fr)] xl:grid-cols-[250px_minmax(0,1fr)_300px]"
      >
        <!-- Left: you. Sticky, so it stays beside the feed as the feed scrolls. -->
        <aside class="sticky top-0 hidden flex-col gap-4 lg:flex" aria-label="Your profile">
          <ProfileCard />
        </aside>

        <!-- Centre: the feed. -->
        <section class="flex min-w-0 flex-col gap-4" aria-label="Feed">
          <div class="card flex flex-col gap-4 p-5 sm:px-6">
            <div>
              <p class="text-[13px] font-semibold text-brand">{today}</p>
              <h1 class="mt-0.5 text-[28px] leading-tight font-bold sm:text-[32px]">
                {#if fresh > 0}
                  {fresh.toLocaleString()} new since yesterday
                {:else}
                  Nothing new since yesterday
                {/if}
              </h1>
              <p class="mt-1 text-[14px] text-muted">
                Ranked by how well each fits your interests and skills. It all stays on this device.
              </p>
            </div>
            <div class="flex flex-wrap gap-2" role="group" aria-label="Show">
              {#each kinds as k (k)}
                <button onclick={() => pick(k)} aria-pressed={kind === k} class="pill {kind === k ? 'pill-on' : ''}">
                  {k}
                  <span class="text-[12px] tabular-nums opacity-70">{counts[k].toLocaleString()}</span>
                </button>
              {/each}
            </div>
          </div>

          <!-- One nudge, and only until it has been answered. Skills go first:
               it is the one that changes what every card here says. -->
          {#if feed.needsSkillsSetup}
            <button
              onclick={() => feed.openSkillsForm()}
              class="animate-fade-in flex w-full items-center gap-3 rounded-2xl bg-brand-soft px-5 py-3.5 text-left text-[14px] text-brand-soft-fg"
            >
              <Sparkles size={17} class="shrink-0" />
              <span>
                <span class="font-semibold">Tell us what you can build</span> and every role here will show how much
                of it you already cover.
              </span>
            </button>
          {:else if feed.interests.length === 0}
            <a
              href="/settings"
              class="animate-fade-in flex w-full items-center gap-3 rounded-2xl bg-brand-soft px-5 py-3.5 text-[14px] text-brand-soft-fg"
            >
              <Sparkles size={17} class="shrink-0" />
              <span>
                <span class="font-semibold">Pick your interests</span> to rank all of this around what you actually
                care about.
              </span>
            </a>
          {/if}

          <!-- Below xl the right rail is gone, so its most urgent half comes in here. -->
          {#if closing.length > 0}
            <div class="card flex flex-col gap-3 p-5 xl:hidden">
              <div class="flex items-center justify-between">
                <h2 class="flex items-center gap-2 text-[17px] font-bold">
                  <Flame size={17} class="text-star" />Closing this week
                </h2>
                <button onclick={seeClosing} class="text-[13px] font-semibold text-brand">See all</button>
              </div>
              <div class="grid gap-4 sm:grid-cols-2">
                {#each closing.slice(0, 2) as item (item.url)}
                  {@render closingRow(item)}
                {/each}
              </div>
            </div>
          {/if}

          {#each visible as item (item.url)}
            <FeedCard {item} onOpen={(i) => (selected = i)} />
          {/each}
          {#if list.length > 0}
            <InfiniteScroll {shown} total={list.length} noun="items" onMore={() => (shown += PAGE)} />
          {/if}
        </section>

        <!-- Right: what needs acting on. -->
        <aside class="sticky top-0 hidden flex-col gap-4 xl:flex" aria-label="To act on">
          <section class="card flex flex-col gap-4 p-5">
            <h2 class="flex items-center gap-2 text-[17px] font-bold">
              <Flame size={17} class="text-star" />Closing this week
            </h2>
            {#if closing.length > 0}
              {#each closing.slice(0, CLOSING_SHOWN) as item (item.url)}
                {@render closingRow(item)}
              {/each}
              <button onclick={seeClosing} class="self-start text-[13px] font-semibold text-brand">
                See everything closing this week
              </button>
            {:else}
              <p class="text-[13px] text-subtle">No strong match closes in the next seven days.</p>
            {/if}
          </section>

          <section class="card flex flex-col gap-3 p-5">
            <div class="flex items-baseline justify-between">
              <h2 class="text-[17px] font-bold">Applications in play</h2>
              <a href="/saved?stage=tracked" class="text-[13px] font-semibold text-brand">Tracker</a>
            </div>
            {#if stages.total > 0}
              {#each STAGE_ROWS as row (row.phase)}
                {@const n = stages.by[row.phase]}
                <div class="flex items-center gap-3">
                  <span class="w-20 text-[13px] text-muted">{row.label}</span>
                  <span class="h-2 flex-1 overflow-hidden rounded-full bg-hover">
                    <span class="block h-full rounded-full {row.bar}" style="width: {(n / stages.total) * 100}%"></span>
                  </span>
                  <span class="w-7 text-right font-display text-[16px] font-bold tabular-nums">{n}</span>
                </div>
              {/each}
            {:else}
              <p class="text-[13px] text-subtle">
                Mark a saved role as applied and it is tracked here, from first send to offer.
              </p>
            {/if}
          </section>

          <p class="px-1 text-[12px] text-subtle">
            {feed.internships.length.toLocaleString()} roles cached on this device. Nothing is sent anywhere.
          </p>
        </aside>
      </div>
    {/if}
  </div>
</div>

<ItemModal item={selected} onClose={() => (selected = null)} />
