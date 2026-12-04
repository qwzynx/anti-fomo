<script lang="ts">
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { logoFor, timeAgo, type ScrapedItem } from "$lib/api";
  import { feed } from "$lib/feed.svelte";
  import { ArrowUpRight, Bookmark, BookmarkCheck, Sparkles, Target, X, iconForType } from "$lib/icons";
  import { closesLabel, closesSoon, eventDate, formatPay, monthDay, splitTitle } from "$lib/item";
  import { toast } from "$lib/toast.svelte";

  // One item on Home's feed, as a card: who and what, the facts worth a glance
  // (pay, deadline, level), how much of it you already cover, why it is here,
  // and the three things you might do about it without opening it.
  //
  // Only ever rendered for the page of cards on screen, so the per-card work
  // below (a skill split, a date format) is paid tens of times, not 400.
  let {
    item,
    onOpen,
  }: {
    item: ScrapedItem;
    onOpen: (item: ScrapedItem) => void;
  } = $props();

  let logoFailed = $state(false);

  const isRole = $derived(item.item_type === "Internship" || item.item_type === "Job");
  const isEvent = $derived(item.item_type === "Event");
  const parts = $derived(splitTitle(item));
  const company = $derived(item.company?.trim() || parts.secondary);
  const logo = $derived(isRole ? logoFor(item.url) : null);
  const TypeIcon = $derived(iconForType(item.item_type));
  const date = $derived(isEvent ? monthDay(eventDate(item)) : null);
  const saved = $derived(feed.isSaved(item.url));
  const seen = $derived(feed.isSeen(item.url));

  const place = $derived(item.location?.split("|")[0].trim() || null);
  const meta = $derived(
    [isRole ? place : null, `via ${item.source_platform}`, isEvent ? null : timeAgo(item.timestamp)]
      .filter(Boolean)
      .join(" · "),
  );
  /** For an event, the line under the title is when and where; for anything else, who. */
  const sub = $derived(
    isEvent
      ? [whenLabel(eventDate(item)), place].filter(Boolean).join(" · ")
      : isRole
        ? company
        : null,
  );

  const pay = $derived(isRole ? formatPay(item) : null);
  const deadline = $derived(isRole ? closesLabel(item) : null);
  const urgent = $derived(isRole && (closesSoon(item) || item.last_call === true));
  const match = $derived(isRole && feed.skills.length > 0 ? feed.match(item) : null);
  const split = $derived(match ? feed.splitSkills(item) : null);

  const why = $derived.by(() => {
    const tags = item.matched_interests ?? [];
    if (item.last_call) return "A strong match that closes this week";
    if (tags.length === 0) return null;
    const list = tags.length === 1 ? tags[0] : `${tags.slice(0, -1).join(", ")} and ${tags.at(-1)}`;
    return `Matches your ${list} ${tags.length === 1 ? "interest" : "interests"}`;
  });

  const cta = $derived(isRole ? "Apply" : isEvent ? "Event page" : "Read");

  /** "Tonight · 6:00 PM", "Sat, Dec 5 · 10:30 AM". Event rows only, so the formatters stay cheap. */
  function whenLabel(iso: string): string {
    const at = new Date(iso);
    const days = Math.floor((startOfDay(at) - startOfDay(new Date())) / 86_400_000);
    const time = TIME.format(at);
    if (item.closes_at) return `Closes ${days <= 0 ? "today" : days === 1 ? "tomorrow" : DAY.format(at)}`;
    if (days === 0) return `${at.getHours() >= 17 ? "Tonight" : "Today"} · ${time}`;
    if (days === 1) return `Tomorrow · ${time}`;
    return `${DAY.format(at)} · ${time}`;
  }

  function startOfDay(d: Date): number {
    return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  }

  async function open() {
    try {
      await openUrl(item.url);
    } catch (e) {
      toast.error("open the link", e);
    }
  }
</script>

<script lang="ts" module>
  const TIME = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" });
  const DAY = new Intl.DateTimeFormat(undefined, { weekday: "short", month: "short", day: "numeric" });
</script>

<article class="card flex flex-col gap-3 p-5">
  <div class="flex items-start gap-3.5">
    {#if date}
      <div
        class="flex h-14 w-14 shrink-0 flex-col items-center justify-center rounded-2xl bg-event-soft text-event"
        aria-hidden="true"
      >
        <span class="text-[10px] font-bold tracking-widest uppercase">{date.month}</span>
        <span class="font-display text-[22px] leading-none font-bold">{date.day}</span>
      </div>
    {:else if logo && !logoFailed}
      <img
        src={logo}
        alt=""
        width="56"
        height="56"
        loading="lazy"
        decoding="async"
        onerror={() => (logoFailed = true)}
        class="h-14 w-14 shrink-0 rounded-2xl border border-line-soft bg-white object-contain p-2"
      />
    {:else if isRole}
      <div
        class="flex h-14 w-14 shrink-0 items-center justify-center rounded-2xl bg-brand-soft font-display text-[22px] font-bold text-brand-soft-fg"
        aria-hidden="true"
      >
        {(company ?? parts.primary).charAt(0).toUpperCase()}
      </div>
    {:else}
      <div class="flex h-14 w-14 shrink-0 items-center justify-center rounded-2xl bg-article-soft text-article" aria-hidden="true">
        <TypeIcon size={22} />
      </div>
    {/if}

    <div class="min-w-0 flex-1">
      <h3 class="font-display text-[18px] leading-snug font-bold text-pretty {seen ? 'text-muted' : ''}">
        <button onclick={() => onOpen(item)} class="text-left hover:text-brand">{parts.primary}</button>
      </h3>
      {#if sub}
        <p class="mt-0.5 text-[14px] {isEvent ? 'font-semibold text-event' : 'text-muted'}">{sub}</p>
      {/if}
      <p class="mt-0.5 truncate text-[13px] text-subtle">{meta}</p>
    </div>

    <button
      onclick={() => feed.dismiss(item)}
      aria-label="Not interested"
      title="Not interested"
      class="tap -mt-1 -mr-1 h-10 w-10 shrink-0"
    >
      <X size={17} />
    </button>
  </div>

  {#if pay || deadline || item.seniority}
    <div class="flex flex-wrap gap-1.5">
      {#if pay}
        <span class="chip bg-job-soft text-job">{pay}</span>
      {/if}
      {#if deadline}
        <span class="chip {urgent ? 'bg-star-soft text-star' : 'bg-hover text-muted'}">{deadline}</span>
      {/if}
      {#if item.seniority}
        <span class="chip bg-hover text-muted">{item.seniority}</span>
      {/if}
    </div>
  {/if}

  {#if match && split}
    <div class="flex flex-wrap items-center gap-x-2.5 gap-y-1 text-[13px]">
      <span class="flex gap-[3px]" role="img" aria-label="You cover {match.have} of {match.total} skills">
        {#each { length: Math.min(match.total, 8) } as _, i (i)}
          <span
            class="h-1.5 w-4 rounded-full {i < Math.round((match.have / match.total) * Math.min(match.total, 8))
              ? 'bg-brand'
              : 'bg-line'}"
          ></span>
        {/each}
      </span>
      <span class="font-semibold">{match.have} of {match.total} skills</span>
      {#if split.missing.length > 0}
        <span class="min-w-0 truncate text-subtle">missing {split.missing.slice(0, 3).join(", ")}</span>
      {/if}
    </div>
  {/if}

  {#if why}
    <p class="flex items-center gap-1.5 text-[13px] text-subtle">
      <Sparkles size={13} class="shrink-0 text-brand" />{why}
    </p>
  {/if}

  <div class="flex flex-wrap items-center gap-1.5 pt-1">
    <button
      onclick={() => feed.toggleSaved(item)}
      aria-pressed={saved}
      class="btn-soft h-10 {saved ? 'bg-brand-soft text-brand-soft-fg hover:bg-brand-soft' : ''}"
    >
      {#if saved}
        <BookmarkCheck size={16} strokeWidth={2.4} /> Saved
      {:else}
        <Bookmark size={16} /> Save
      {/if}
    </button>
    {#if isRole}
      <a href="/resume/tailor?url={encodeURIComponent(item.url)}" class="btn-soft h-10">
        <Target size={16} /> Tailor résumé
      </a>
    {/if}
    <span class="flex-1"></span>
    <button onclick={open} class="btn-primary h-10 px-5 text-[14px]">
      {cta}
      <ArrowUpRight size={15} strokeWidth={2.4} />
    </button>
  </div>
</article>
