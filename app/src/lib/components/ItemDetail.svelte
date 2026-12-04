<script lang="ts">
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { logoFor, timeAgo, type ScrapedItem } from "$lib/api";
  import { feed } from "$lib/feed.svelte";
  import {
    ArrowUpRight,
    Banknote,
    Bookmark,
    BookmarkCheck,
    EyeOff,
    FileText,
    Hourglass,
    MapPin,
    Sparkles,
    X,
    iconForType,
  } from "$lib/icons";
  import {
    closesLabel,
    closesSoon,
    ctaLabel,
    formatPay,
    hasScrapedPosting,
    sourceBlurb,
    splitTitle,
    tagsFor,
    typeBadgeClass,
  } from "$lib/item";
  import ApplicationTracker from "./ApplicationTracker.svelte";
  import JobSections from "./JobSections.svelte";
  import SkillMatch from "./SkillMatch.svelte";

  // Everything there is to say about one item, with no opinion about where it
  // is mounted. The modal wraps this in dialog chrome on phones; the jobs page
  // pins it in the right-hand column on desktop. Both need identical content,
  // and keeping one copy is what stops them drifting apart.
  let {
    item,
    onClose,
    titleId,
    dismissable = true,
    onDismissed,
  }: {
    item: ScrapedItem;
    /** Renders a close button when the host is dismissable. */
    onClose?: () => void;
    titleId?: string;
    /** Offers "hide from feed". Off where hiding means nothing, e.g. Saved. */
    dismissable?: boolean;
    /** Told after a hide, so a modal host can close itself. */
    onDismissed?: (item: ScrapedItem) => void;
  } = $props();

  let logoFailed = $state(false);
  /** Set when the opener refuses or is unavailable, so the click is not silent. */
  let openFailed = $state(false);

  /**
   * The posting in full.
   *
   * `item` is a list row, and a list row deliberately carries no description —
   * shipping all four fetched fields with every row is what made the hub a
   * 45.6 MB payload. This is the only place any of it is rendered, so this is
   * where it is asked for.
   */
  let fetched = $state<ScrapedItem | null | undefined>(undefined);
  /** The fetch itself failed — distinct from "fetched, and there was nothing". */
  let fetchFailed = $state(false);

  $effect(() => {
    const url = item.url;
    // Read the cache into a local first: assigning straight to `fetched` and
    // then checking `fetched !== undefined` below made this effect both read
    // and write the same state in one pass, which Svelte's dev build flags as
    // an infinite update loop — the write reschedules the effect, whose
    // rerun reads the value it just wrote, forever. `peeked` breaks the cycle.
    const peeked = feed.peekDetail(url);
    fetched = peeked;
    fetchFailed = false;
    if (peeked !== undefined) return;

    let live = true;
    feed.detail(url).then(
      (d) => {
        if (live) fetched = d;
      },
      () => {
        // Settle on the list row rather than spinning forever.
        if (!live) return;
        fetched = null;
        fetchFailed = true;
      },
    );
    return () => {
      live = false;
    };
  });

  /** The list row until the fetch lands, so the header paints immediately. */
  const full = $derived(fetched && fetched.url === item.url ? fetched : item);
  const pending = $derived(fetched === undefined);

  const logo = $derived(logoFor(item.url));
  const parts = $derived(splitTitle(item));
  /** The employer: its own field where the source gave one, else the title's " at …". */
  const company = $derived(item.company?.trim() || parts.secondary);
  const tags = $derived(tagsFor(item));
  const cta = $derived(ctaLabel(item));
  const TypeIcon = $derived(iconForType(item.item_type));
  const saved = $derived(feed.isSaved(item.url));
  /** Whether the enrichment pass reached this posting. */
  const enriched = $derived(hasScrapedPosting(full) || Boolean(full.perks));
  /** Only a role has requirements to tailor a résumé against. */
  const isOpportunity = $derived(item.item_type === "Job" || item.item_type === "Internship");
  const locations = $derived(
    item.location
      ? item.location
          .split("|")
          .map((l) => l.trim())
          .filter(Boolean)
      : [],
  );
  /** Where it is, who carried it, and how old — the line under the title. */
  const meta = $derived(
    [locations[0], `via ${item.source_platform}`, timeAgo(item.timestamp)]
      .filter(Boolean)
      .join(" · "),
  );

  const deadline = $derived(closesLabel(item));
  const urgent = $derived(closesSoon(item));
  const pay = $derived(formatPay(item));

  // Discipline, attribute tags and source, deduped.
  const chips = $derived([
    ...new Set([item.discipline, ...tags, item.source_platform].filter(Boolean)),
  ]);

  // A new item means a fresh logo attempt, and a clean slate for the link.
  $effect(() => {
    void item.url;
    logoFailed = false;
    openFailed = false;
  });

  // Opening an item counts as reading it, which sinks it in later rankings.
  $effect(() => {
    void feed.markSeen(item);
  });

  /**
   * Links must leave the webview, not navigate the app out of itself.
   *
   * A refusal here is worth showing. The opener plugin checks the URL against
   * a scope before it will open anything, so a capability missing
   * `opener:allow-default-urls` turns every apply button into a no-op that
   * only says so in the console — which is exactly how it went unnoticed.
   */
  async function open(url: string) {
    try {
      await openUrl(url);
      openFailed = false;
    } catch (e) {
      console.error("could not open link", e);
      openFailed = true;
    }
  }
</script>

<div class="pane selectable relative flex min-h-0 flex-1 flex-col gap-6 px-5 py-6 sm:px-7">
  {#if onClose}
    <button onclick={onClose} aria-label="Close" class="tap absolute top-3 right-3 h-10 w-10">
      <X size={18} />
    </button>
  {/if}

  <!-- Who and what, the facts worth a glance, and everything you can do about
       it — all above the fold, the way a job board leads with Apply. -->
  <header class="flex flex-col gap-4">
    <div class="flex items-start gap-4 {onClose ? 'pr-10' : ''}">
      {#if logo && !logoFailed}
        <img
          src={logo}
          alt=""
          width="64"
          height="64"
          onerror={() => (logoFailed = true)}
          class="h-16 w-16 shrink-0 rounded-[18px] border border-line-soft bg-white object-contain p-2"
        />
      {:else}
        <div
          class="flex h-16 w-16 shrink-0 items-center justify-center rounded-[18px] {typeBadgeClass(item.item_type)}"
          aria-hidden="true"
        >
          <TypeIcon size={26} strokeWidth={2} />
        </div>
      {/if}
      <div class="min-w-0 flex-1">
        <h2 id={titleId} class="font-display text-[24px] leading-tight font-bold text-pretty sm:text-[27px]">
          {parts.primary}
        </h2>
        <p class="mt-1 text-[14.5px]">
          {#if company}<span class="font-semibold text-brand">{company}</span>
            <span class="text-muted">·</span>{/if}
          <span class="text-muted">{meta}</span>
        </p>
      </div>
    </div>

    <div class="flex flex-wrap gap-1.5">
      <span class="chip inline-flex items-center gap-1 px-3 py-1 text-[12.5px] {typeBadgeClass(item.item_type)}">
        <TypeIcon size={13} strokeWidth={2.4} />{item.item_type}
      </span>
      {#if pay}
        <span class="chip inline-flex items-center gap-1 bg-job-soft px-3 py-1 text-[12.5px] text-job">
          <Banknote size={13} />{pay}
        </span>
      {/if}
      {#if deadline}
        <span
          class="chip inline-flex items-center gap-1 px-3 py-1 text-[12.5px] {urgent
            ? 'bg-star-soft text-star'
            : 'bg-hover text-muted'}"
        >
          <Hourglass size={13} />{deadline}
        </span>
      {/if}
      {#if item.seniority}
        <span class="chip bg-hover px-3 py-1 text-[12.5px] text-muted">{item.seniority}</span>
      {/if}
      {#if locations.length > 1 || (item.location_tags && item.location_tags.length > 0)}
        <span class="chip inline-flex items-center gap-1 bg-hover px-3 py-1 text-[12.5px] text-muted">
          <MapPin size={13} />
          {locations.length > 1 ? `${locations.length} locations` : item.location_tags?.join(", ")}
        </span>
      {/if}
    </div>

    <div class="flex flex-wrap items-center gap-2">
      <button onclick={() => open(item.url)} class="btn-primary h-11 px-6 text-[15px]">
        {cta}
        <ArrowUpRight size={16} strokeWidth={2.5} />
      </button>
      <button
        onclick={() => feed.toggleSaved(item)}
        aria-pressed={saved}
        title={saved ? "Saved (s)" : "Save (s)"}
        class="btn-soft h-11 px-4.5 text-[14px] {saved ? 'bg-brand-soft text-brand-soft-fg hover:bg-brand-soft' : ''}"
      >
        {#if saved}
          <BookmarkCheck size={17} strokeWidth={2.4} /> Saved
        {:else}
          <Bookmark size={17} /> Save
        {/if}
      </button>
      <!-- Only where there is something to tailor against: an article never
           offers to write you a résumé. -->
      {#if isOpportunity}
        <a
          href="/resume/tailor?url={encodeURIComponent(item.url)}"
          onclick={onClose}
          class="btn-soft h-11 px-4.5 text-[14px]"
        >
          <FileText size={17} /> Tailor résumé
        </a>
      {/if}
      {#if dismissable}
        <button
          onclick={() => {
            void feed.dismiss(item);
            onDismissed?.(item);
          }}
          title="Hide (x)"
          class="tool h-11 px-3.5 text-[14px] font-semibold"
        >
          <EyeOff size={16} /> Not interested
        </button>
      {/if}
    </div>
    {#if openFailed}
      <p class="text-[13px] font-medium text-danger" role="alert">
        Could not hand this link to your browser. Open it directly: {item.url}
      </p>
    {/if}
  </header>

  <!-- The two panels that are about you rather than the posting: how much of
       it you cover, and where your application stands. Side by side when
       there is room. -->
  {#if (item.required_skills && item.required_skills.length > 0) || isOpportunity}
    <div class="grid gap-3.5 [grid-template-columns:repeat(auto-fit,minmax(min(280px,100%),1fr))]">
      <!-- Rust only fills `required_skills` for jobs and internships, so this
           is self-gating: an article never renders it. -->
      {#if item.required_skills && item.required_skills.length > 0}
        <SkillMatch {item} />
      {/if}
      {#if isOpportunity}
        <ApplicationTracker {item} />
      {/if}
    </div>
  {/if}

  {#if item.matched_interests && item.matched_interests.length > 0}
    <div class="-mt-2 flex flex-wrap items-center gap-1.5">
      <Sparkles size={14} class="text-brand" />
      <span class="text-[13px] font-medium text-muted">Matches your interests</span>
      {#each item.matched_interests as interest (interest)}
        <span class="chip bg-brand-soft text-brand-soft-fg">{interest}</span>
      {/each}
    </div>
  {/if}

  <JobSections item={full} />

  {#if pending}
    <div class="flex flex-col gap-2.5" aria-busy="true" aria-label="Loading the full posting">
      <div class="h-3 w-11/12 animate-pulse rounded-full bg-line-soft"></div>
      <div class="h-3 w-4/5 animate-pulse rounded-full bg-line-soft"></div>
      <div class="h-3 w-2/3 animate-pulse rounded-full bg-line-soft"></div>
    </div>
  {:else if fetchFailed}
    <p class="text-[13px] text-danger" role="alert">
      The full posting could not be loaded from the local store. What the list knows is shown below.
    </p>
  {/if}

  <!-- The scraped one-liner is redundant once the real posting is here.
       Held back while the fetch is in flight: the note below says the page
       could not be read, and saying that before we have looked is a lie. -->
  {#if !enriched && !pending}
    <div>
      <p class="max-w-[68ch] text-[15px] leading-relaxed whitespace-pre-line text-muted">
        {full.content_text ||
          "No further details were scraped for this item — open the source for the full picture."}
      </p>
      {#if isOpportunity}
        <!-- Says why the skills panel is missing. Nothing is inferred from the
             job title any more, so a posting we could not read shows no skills
             at all, and an unexplained gap reads as a bug. -->
        <p class="mt-3 text-[13px] text-subtle">
          This posting's own page could not be read, so there are no requirements or skills to match
          against. Open it on the source to see the full description.
        </p>
      {/if}
    </div>
  {/if}

  <div class="flex flex-col gap-3 border-t border-line-soft pt-5">
    <p class="text-[13px] text-subtle">{sourceBlurb(item)}</p>
    {#if chips.length > 0}
      <div class="flex flex-wrap gap-1.5">
        {#each chips as chip (chip)}
          <span class="chip bg-hover font-medium text-muted">{chip}</span>
        {/each}
      </div>
    {/if}
  </div>
</div>
