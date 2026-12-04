<script lang="ts">
  import { logoFor, timeAgo, type ScrapedItem } from "$lib/api";
  import { feed } from "$lib/feed.svelte";
  import { Bookmark, BookmarkCheck, X, iconForType } from "$lib/icons";
  import { closesLabel, closesSoon, eventDate, formatPay, monthDay, splitTitle, typeBadgeClass } from "$lib/item";
  import { highlight } from "$lib/query";

  // One result, everywhere a result is listed (Roles, Saved): a rounded card
  // with who and what on top, the facts worth a glance (pay, deadline, how much
  // of it you cover) as chips, and where it came from underneath. The same
  // card fills a phone's width and the 420px list beside the detail pane, so
  // there is one shape to keep right rather than a row and a card that drift.
  let {
    item,
    onOpen,
    lead = "auto",
    meta,
    selected = false,
    dismissable = true,
    marks = [],
  }: {
    item: ScrapedItem;
    onOpen: (item: ScrapedItem) => void;
    /** The leading visual. "auto" picks by type: logo for roles, a date tile
     *  for events, the type glyph for anything else. */
    lead?: "auto" | "logo" | "date" | "type" | "none";
    /** A status line that leads the footer, e.g. where an application stands. */
    meta?: string;
    /** Highlights the card the split-pane detail column is showing. */
    selected?: boolean;
    dismissable?: boolean;
    /** Search terms to highlight in the title. */
    marks?: string[];
  } = $props();

  let logoFailed = $state(false);

  const parts = $derived(splitTitle(item));
  /** Only split into runs when there is something to mark: most cards have nothing. */
  const titleRuns = $derived(marks.length > 0 ? highlight(parts.primary, marks) : null);
  const isRole = $derived(item.item_type === "Internship" || item.item_type === "Job");
  const isEvent = $derived(item.item_type === "Event");
  const logo = $derived(logoFor(item.url));
  const TypeIcon = $derived(iconForType(item.item_type));
  const match = $derived(isRole && feed.skills.length > 0 ? feed.match(item) : null);
  const saved = $derived(feed.isSaved(item.url));
  const seen = $derived(feed.isSeen(item.url));

  const shape = $derived(lead !== "auto" ? lead : isRole ? "logo" : isEvent ? "date" : "type");

  // Only for the date tile, and through one shared formatter. `Intl` builds a
  // fresh formatter per `toLocaleString` call with options, which is one of the
  // slowest things a card can do.
  const date = $derived(shape === "date" ? monthDay(eventDate(item)) : null);

  const place = $derived(item.location?.split("|")[0].trim() || null);
  /** A role names its company; anything else names its source. */
  const subText = $derived(isRole ? (item.company?.trim() || parts.secondary) : item.source_platform);

  const pay = $derived(isRole ? formatPay(item) : null);
  /** A role's own deadline, when its page published one. */
  const deadline = $derived(isRole ? closesLabel(item) : null);
  // A last call is flagged by Rust a week out, so it is called out in the urgent colour even
  // before the three-day mark `closesSoon` uses.
  const urgent = $derived(isRole && (closesSoon(item) || item.last_call === true));
  const strong = $derived(match ? match.have / match.total >= 0.6 : false);

  const foot = $derived(
    [isEvent ? null : timeAgo(item.timestamp), isRole ? `via ${item.source_platform}` : null]
      .filter(Boolean)
      .join(" · "),
  );

  // A new item means a fresh logo attempt — and every list keys its `{#each}`
  // on `item.url`, so a new item *is* a new component and `logoFailed` starts
  // false on its own.
</script>

<!--
  An article rather than a button: the card carries its own save and dismiss
  controls, which cannot nest inside another button. The title button is the
  accessible name; the stretched span makes the rest of the card clickable.
-->
<article
  aria-current={selected ? "true" : undefined}
  class="group relative flex flex-col gap-2.5 rounded-[18px] bg-surface p-4 shadow-card transition-shadow
         {selected ? 'ring-2 ring-brand' : 'hover:ring-1 hover:ring-line'}"
>
  <div class="flex items-start gap-3">
    {#if shape === "logo"}
      {#if logo && !logoFailed}
        <img
          src={logo}
          alt=""
          width="44"
          height="44"
          loading="lazy"
          decoding="async"
          onerror={() => (logoFailed = true)}
          class="h-11 w-11 shrink-0 rounded-[13px] border border-line-soft bg-white object-contain p-1.5"
        />
      {:else}
        <div
          class="flex h-11 w-11 shrink-0 items-center justify-center rounded-[13px] bg-brand-soft font-display text-[17px] font-bold text-brand-soft-fg"
          aria-hidden="true"
        >
          {(subText ?? parts.primary).charAt(0).toUpperCase()}
        </div>
      {/if}
    {:else if shape === "date" && date}
      <div class="flex h-11 w-11 shrink-0 flex-col items-center justify-center rounded-[13px] bg-event-soft text-event" aria-hidden="true">
        <span class="text-[9px] leading-none font-bold tracking-wider uppercase">{date.month}</span>
        <span class="font-display text-[17px] leading-tight font-bold">{date.day}</span>
      </div>
    {:else if shape === "type"}
      <div
        class="flex h-11 w-11 shrink-0 items-center justify-center rounded-[13px] {typeBadgeClass(item.item_type)}"
        aria-hidden="true"
      >
        <TypeIcon size={18} strokeWidth={2.1} />
      </div>
    {/if}

    <div class="min-w-0 flex-1">
      <h3 class="font-display text-[15.5px] leading-snug font-bold {seen && !selected ? 'text-muted' : ''}">
        <button onclick={() => onOpen(item)} class="line-clamp-2 text-left">
          <span class="absolute inset-0" aria-hidden="true"></span>
          {#if titleRuns}{#each titleRuns as run, i (i)}{#if run.hit}<mark
                  class="rounded-sm bg-star-soft px-px text-inherit">{run.text}</mark
                >{:else}{run.text}{/if}{/each}{:else}{parts.primary}{/if}
        </button>
      </h3>
      {#if subText}
        <p class="mt-0.5 truncate text-[13.5px] text-muted">{subText}</p>
      {/if}
      {#if place}
        <p class="truncate text-[13px] text-subtle">{place}</p>
      {/if}
    </div>

    <!--
      Above the stretched link, or the card would swallow these clicks.

      Always rendered, never hover-revealed: hover does not exist on Android,
      and a control that only appears on hover is one a phone never has.
    -->
    <div class="relative z-10 -mt-1.5 -mr-1.5 flex shrink-0 items-center">
      <button
        onclick={() => feed.toggleSaved(item)}
        aria-pressed={saved}
        aria-label={saved ? "Remove from saved" : "Save this item"}
        title={saved ? "Remove from saved" : "Save"}
        class="tap h-9 w-9 {saved ? 'text-brand hover:text-brand' : ''}"
      >
        {#if saved}
          <BookmarkCheck size={17} strokeWidth={2.4} />
        {:else}
          <Bookmark size={17} />
        {/if}
      </button>
      {#if dismissable}
        <button onclick={() => feed.dismiss(item)} aria-label="Hide this item" title="Not interested" class="tap h-9 w-9">
          <X size={17} />
        </button>
      {/if}
    </div>
  </div>

  {#if pay || deadline || match}
    <div class="flex flex-wrap gap-1.5">
      {#if pay}
        <span class="chip bg-job-soft text-job">{pay}</span>
      {/if}
      {#if deadline}
        <span class="chip {urgent ? 'bg-star-soft text-star' : 'bg-hover text-muted'}">{deadline}</span>
      {/if}
      {#if match}
        <span
          class="chip tabular-nums {strong ? 'bg-brand-soft text-brand-soft-fg' : 'bg-hover text-muted'}"
          title="You cover {match.have} of the {match.total} skills this posting asks for"
        >
          {match.have} of {match.total} skills
        </span>
      {/if}
    </div>
  {/if}

  {#if meta || foot}
    <p class="truncate text-[12px] text-subtle">
      {#if meta}<span class="font-semibold text-foreground">{meta}</span>{foot ? " · " : ""}{/if}{foot}
    </p>
  {/if}
</article>
