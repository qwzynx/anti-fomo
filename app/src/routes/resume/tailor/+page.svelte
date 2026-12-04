<script lang="ts">
  import { page } from "$app/state";
  import { afterNavigate, goto } from "$app/navigation";
  import { toast } from "$lib/toast.svelte";
  import { confirm } from "$lib/confirm.svelte";
  import EmptyState from "$lib/components/EmptyState.svelte";
  import PageHeader from "$lib/components/PageHeader.svelte";
  import ResumePreview from "$lib/components/resume/ResumePreview.svelte";
  import TailorPanel from "$lib/components/resume/TailorPanel.svelte";
  import TailorStart from "$lib/components/resume/TailorStart.svelte";
  import ThemePicker from "$lib/components/resume/ThemePicker.svelte";
  import {
    ArrowLeft,
    ClipboardPaste,
    Download,
    Eye,
    FileText,
    ListChecks,
    Loader,
    Palette,
    Replace,
    RotateCcw,
    SlidersHorizontal,
  } from "$lib/icons";
  import * as api from "$lib/api";
  import { logoFor } from "$lib/api";
  import type { ResumeVariant, ResumeView } from "$lib/api";
  import { outcomeMessage, saveResumePdf } from "$lib/resumeFile";
  import { resume } from "$lib/resume.svelte";
  import { hasScrapedPosting } from "$lib/item";

  /**
   * One posting, one résumé, tailored.
   *
   * The posting arrives as `?url=`, which is the whole state this route needs —
   * it makes the screen linkable and survives a reload, and it is why the
   * builder and this share one store rather than one passing the other a
   * document.
   *
   * Laid out like the rest of the app: a toolbar, then two panes that scroll
   * on their own — the outline of what goes on the page, and the page. Below
   * `lg:` there is room for one, so a switch picks which.
   *
   * Everything the tailoring decided comes back from a single `layout_resume`
   * call, not from a layout call plus a separate "what did you pick" call. The
   * two are not independent: the fit loop *is* the tailoring, so asking for
   * them apart would let the outline disagree with the page about which
   * bullets survived.
   */

  const url = $derived(page.url.searchParams.get("url") ?? "");

  let view = $state.raw<ResumeView | null>(null);
  let variant = $state.raw<ResumeVariant | null>(null);
  let item = $state.raw<api.ScrapedItem | null>(null);
  let loading = $state(true);
  let busy = $state(false);
  let error = $state<string | null>(null);
  let tab = $state<"content" | "design">("content");
  /** Which pane a narrow window shows. */
  let narrowPane = $state<"edit" | "preview">("edit");

  /**
   * Whether this screen was reached from inside the app. Opened any other way
   * — a reload, a deep link — there is no history entry to go back to, and
   * `history.back()` did nothing at all.
   */
  let cameFromApp = $state(false);
  afterNavigate(({ from }) => {
    cameFromApp = from !== null;
  });

  function back() {
    if (cameFromApp) history.back();
    else void goto("/resume");
  }

  const emptyVariant = (): ResumeVariant => ({
    theme: null,
    headline: null,
    include: {},
    order: {},
    section_order: [],
    text: {},
    skills_lead: [],
    frozen: false,
  });

  /** Sections whose entry order the app may choose; the rest keep the reader's. */
  const REORDERABLE = new Set(["projects", "leadership", "awards", "custom"]);

  /**
   * Writes the app's choice down, once.
   *
   * The first time a posting is tailored the app picks which bullets fit and
   * which project leads; after that the reader is in charge. Every bullet the
   * pass left off becomes an explicit "off", its project order an explicit
   * order, and the variant is marked frozen — Rust then trims and reorders
   * nothing, so unticking a bullet can no longer make room for the pass to
   * bring a different one back. Only bullets inside entries that are on are
   * written, so switching an entry back on later brings its bullets with it.
   */
  function frozenFrom(v: ResumeVariant, laid: ResumeView): ResumeVariant {
    const doc = resume.doc;
    if (!doc) return { ...v, frozen: true };
    const onPage = new Set(laid.bullets);
    const include = { ...v.include };
    for (const section of doc.sections) {
      if (include[section.id] === false) continue;
      for (const entry of section.entries) {
        if (include[entry.id] === false) continue;
        for (const b of entry.bullets) {
          if (include[b.id] === undefined && b.text.trim() && !onPage.has(b.id)) include[b.id] = false;
        }
      }
    }
    const order = { ...v.order };
    for (const section of doc.sections) {
      const drawn = laid.order[section.id];
      if (REORDERABLE.has(section.kind) && !order[section.id] && drawn && drawn.length > 1) {
        order[section.id] = drawn;
      }
    }
    return { ...v, include, order, frozen: true };
  }

  /**
   * Drops rewordings that no longer reword anything: the bullet is gone, or
   * the résumé now says exactly that (a rewording saved to the résumé). Left
   * in, they would keep a bullet marked "Reworded" over its own words.
   */
  function tidied(v: ResumeVariant): ResumeVariant | null {
    const doc = resume.doc;
    if (!doc) return null;
    const master = new Map(
      doc.sections.flatMap((s) => s.entries.flatMap((e) => e.bullets.map((b) => [b.id, b.text.trim()] as const))),
    );
    const text = { ...v.text };
    let changed = false;
    for (const [id, words] of Object.entries(v.text)) {
      if (master.get(id) === undefined || master.get(id) === words.trim()) {
        delete text[id];
        changed = true;
      }
    }
    return changed ? { ...v, text } : null;
  }

  /** After a layout of a variant the app still chooses for: freeze it. */
  async function settle() {
    if (!variant) return;
    const clean = tidied(variant);
    if (variant.frozen) {
      if (clean) await applyVariant(clean);
      return;
    }
    if (!view) return;
    await applyVariant(frozenFrom(clean ?? variant, view));
  }

  async function load() {
    if (!url) {
      loading = false;
      return;
    }
    loading = true;
    error = null;
    try {
      // The résumé store is shared with the builder, so this screen edits the
      // same document the builder does — no second copy to fall out of step.
      await resume.ensure();
      const [stored, posting] = await Promise.all([
        resume.id ? api.getResumeVariant(url, resume.id) : Promise.resolve(null),
        api.getItemDetail(url),
      ]);
      variant = { ...emptyVariant(), ...(stored ?? {}) };
      saved = variant;
      item = posting;
      await relayout();
      await settle();
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      loading = false;
    }
  }

  let layoutToken = 0;
  async function relayout() {
    if (!resume.id) return;
    const mine = ++layoutToken;
    try {
      const next = await api.layoutResume({ id: resume.id, url, theme: variant?.theme ?? undefined });
      if (mine === layoutToken) view = next;
    } catch (e) {
      if (mine === layoutToken) toast.error("lay out the tailored résumé", e);
    }
  }

  // --- saving overrides ---
  //
  // Ticking boxes is fast, and each tick is a save. Saves run one at a time
  // with the latest waiting, so two in flight cannot land out of order, and a
  // failure rolls back to the last copy that is actually on disk rather than
  // to whatever happened to be on screen when that click began.

  /** The last variant the database confirmed. */
  let saved: ResumeVariant | null = null;
  let queued: ResumeVariant | null = null;
  let flushing = false;

  async function applyVariant(next: ResumeVariant) {
    if (!resume.id || !url) return;
    variant = next;
    queued = next;
    if (flushing) return;
    flushing = true;
    // Pinned for the whole run: a jump to another posting mid-queue must not
    // write this one's choices under that one's URL.
    const id = resume.id;
    const target = url;
    try {
      while (queued) {
        const v = queued;
        queued = null;
        try {
          await api.saveResumeVariant(target, id, v);
          saved = v;
        } catch (e) {
          queued = null;
          variant = saved ?? emptyVariant();
          toast.error("save that change", e);
          break;
        }
      }
    } finally {
      flushing = false;
    }
    await relayout();
  }

  /**
   * A rewording promoted to the résumé itself. The bullet's text is written
   * and saved first, then this posting's override is dropped — it would only
   * repeat what the résumé now says — and the page laid out again.
   */
  async function saveToResume(bulletId: string, text: string) {
    if (!variant) return;
    let ok = false;
    try {
      ok = await resume.setBulletText(bulletId, text);
    } catch (e) {
      toast.error("save that wording to your résumé", e);
      return;
    }
    if (!ok) {
      toast.error("save that wording to your résumé", resume.error ?? "the bullet is no longer there");
      return;
    }
    // The override now repeats the résumé word for word: drop it, and any
    // other this posting holds that has gone the same way.
    const rest = { ...variant.text };
    delete rest[bulletId];
    const next = { ...variant, text: rest };
    await applyVariant(tidied(next) ?? next);
    toast.success(`Saved to “${resume.name}” — every version now starts from this wording`);
  }

  const hasOverrides = $derived(
    !!variant &&
      (Object.keys(variant.include).length > 0 ||
        Object.keys(variant.order).length > 0 ||
        variant.section_order.length > 0 ||
        Object.keys(variant.text).length > 0 ||
        variant.headline !== null ||
        variant.theme !== null),
  );

  async function reset() {
    if (!resume.id) return;
    const ok = await confirm({
      title: "Start this tailoring over?",
      body: "Everything you chose for this posting — what is on the page, the order, rewordings, the headline and the design — is cleared, and the app picks once more. Your résumé itself is not touched.",
      confirmLabel: "Start over",
      danger: true,
    });
    if (!ok) return;
    queued = null;
    try {
      await api.clearResumeVariant(url, resume.id);
    } catch (e) {
      toast.error("reset the tailoring", e);
      return;
    }
    variant = emptyVariant();
    saved = variant;
    await relayout();
    // The one fresh choice a reset asks for, written down again at once.
    await settle();
  }

  async function download() {
    if (!view) return;
    busy = true;
    try {
      const outcome = await saveResumePdf({
        id: resume.id ?? undefined,
        url,
        theme: variant?.theme ?? undefined,
        filename: view.filename,
        reveal: true,
      });
      const message = outcomeMessage(outcome);
      if (message) outcome.ok ? toast.success(message) : toast.error("save the PDF", message);
    } finally {
      busy = false;
    }
  }

  $effect(() => {
    void url;
    void load();
  });

  /** A version made without a job: nothing to match, the reader decides. */
  const byHand = $derived(api.isPasted(url) && !!item && !hasScrapedPosting(item));

  const heading = $derived(item?.title ?? "this posting");
  const subtitle = $derived(
    !url
      ? "Pick a job, or paste one from anywhere"
      : item
      ? `${item.title}${item.company ? ` · ${item.company}` : ""} — from “${resume.name}”`
      : `From “${resume.name}”`,
  );

  const pasted = $derived(api.isPasted(url));
  const logo = $derived(item && !pasted ? logoFor(item.url) : null);
  let logoFailed = $state(false);
  $effect(() => {
    void url;
    logoFailed = false;
  });
</script>

<svelte:head><title>Tailored résumé · Anti-FOMO</title></svelte:head>

{#snippet actionsBar(wide: boolean)}
  {#if url}
    <button onclick={back} class="tool" title="Back"><ArrowLeft size={15} /><span class={wide ? "" : "hidden sm:inline"}>Back</span></button>
    <button onclick={() => goto("/resume/tailor")} class="tool" title="Tailor against a different job">
      <Replace size={15} /><span class={wide ? "" : "hidden sm:inline"}>Change job</span>
    </button>
  {/if}
  {#if hasOverrides}
    <button
      onclick={reset}
      class="tool"
      title="Clear every choice made for this posting and let the app pick once more"
    >
      <RotateCcw size={15} /><span class={wide ? "" : "hidden sm:inline"}>Start over</span>
    </button>
  {/if}
  {#if view && wide}
    <span class="hidden md:contents">{@render savePdf(true)}</span>
  {/if}
{/snippet}

{#snippet savePdf(wide: boolean)}
  <button
    onclick={download}
    disabled={busy}
    class="btn-primary ml-1 disabled:opacity-50 {wide ? 'h-10 px-5 text-[14px]' : ''}"
  >
    {#if busy}<Loader size={15} class="animate-spin" />{:else}<Download size={15} />{/if}
    Save PDF
  </button>
{/snippet}

<div class="flex h-full min-h-0 flex-col">
  <PageHeader title="Tailor résumé" {subtitle} desktop={false}>
    <!-- The phone's header has room for the one action; the rest are on the
         card below it. Without a posting it carries Back and nothing else. -->
    {#snippet actions()}
      {#if view && url}{@render savePdf(false)}{:else}{@render actionsBar(false)}{/if}
    {/snippet}
  </PageHeader>

  {#if error}
    <p class="mx-4 mt-3 shrink-0 rounded-2xl bg-danger-soft px-4 py-3 text-[13px] text-danger sm:mx-6" role="alert">
      {error}
    </p>
  {/if}

  {#if !url}
    <TailorStart />
  {:else if loading}
    <div class="flex flex-1 items-center justify-center">
      <Loader size={22} class="animate-spin text-subtle" />
    </div>
  {:else if !resume.exists}
    <EmptyState
      icon={FileText}
      title="No résumé yet"
      body="Build one first and every posting can tailor a copy of it."
      actionLabel="Build my résumé"
      onAction={() => goto("/resume")}
    />
  {:else if view && variant && resume.doc}
    <div class="frame mx-auto flex min-h-0 w-full flex-1 flex-col gap-4 px-3 py-3 sm:px-6 md:py-6">
      <!-- What this version is for, and what to do with it. -->
      <section class="card flex shrink-0 flex-wrap items-center gap-x-4 gap-y-2 px-4 py-3 md:px-5 md:py-4" aria-label="This version">
        {#if logo && !logoFailed}
          <img
            src={logo}
            alt=""
            class="hidden h-12 w-12 shrink-0 rounded-2xl border border-line-soft bg-surface object-contain p-2 sm:block"
            onerror={() => (logoFailed = true)}
          />
        {:else}
          <span class="hidden h-12 w-12 shrink-0 items-center justify-center rounded-2xl bg-brand-soft text-brand-soft-fg sm:flex">
            {#if byHand}<ListChecks size={20} />{:else if pasted}<ClipboardPaste size={20} />{:else}<FileText
                size={20}
              />{/if}
          </span>
        {/if}
        <div class="min-w-0 flex-1 basis-56">
          <p class="eyebrow">{byHand ? "A version by hand" : "Tailored for"}</p>
          <h1 class="truncate text-[18px] leading-tight font-bold md:text-[21px]">{item?.title ?? "This posting"}</h1>
          <p class="truncate text-[13.5px] text-muted">
            {#if item?.company}<span class="font-semibold text-brand">{item.company}</span> · {/if}from “{resume.name}” ·
            {view.pages.length}
            {view.pages.length === 1 ? "page" : "pages"}
          </p>
        </div>
        <div class="-ml-2 flex shrink-0 items-center gap-1 md:ml-0">{@render actionsBar(true)}</div>
      </section>

      <!-- One card at a time below lg:, chosen here. -->
      <div class="flex shrink-0 gap-2 lg:hidden" role="group" aria-label="Show">
        {#each [{ id: "edit", label: "Edit", icon: SlidersHorizontal }, { id: "preview", label: `Preview · ${view.pages.length} ${view.pages.length === 1 ? "page" : "pages"}`, icon: Eye }] as const as p (p.id)}
          {@const Icon = p.icon}
          <button
            onclick={() => (narrowPane = p.id)}
            aria-pressed={narrowPane === p.id}
            class="pill flex-1 justify-center {narrowPane === p.id ? 'pill-on' : ''}"
          >
            <Icon size={14} />
            {p.label}
          </button>
        {/each}
      </div>

      <div class="flex min-h-0 flex-1 gap-5">
        <!-- The outline: its sections are cards on the ground, beside the page. -->
        <div
          class="min-h-0 w-full flex-col lg:flex lg:w-[460px] lg:shrink-0 xl:w-[500px] {narrowPane ===
          'edit'
            ? 'flex'
            : 'hidden'}"
        >
          <div class="flex shrink-0 items-center gap-2 px-1 pb-3" role="group" aria-label="Edit">
            {#each [{ id: "content", label: "Content", icon: SlidersHorizontal }, { id: "design", label: "Design", icon: Palette }] as const as t (t.id)}
              {@const Icon = t.icon}
              <button onclick={() => (tab = t.id)} aria-pressed={tab === t.id} class="pill {tab === t.id ? 'pill-on' : ''}">
                <Icon size={14} />
                {t.label}
              </button>
            {/each}
          </div>

          {#if tab === "design"}
            <div class="pane card flex-1 px-5 py-5">
              <ThemePicker
                theme={view.theme}
                options={resume.themes}
                onChange={(next) => void applyVariant({ ...(variant ?? emptyVariant()), theme: next })}
              />
              <p class="mt-5 rounded-2xl bg-sidebar px-4 py-3 text-[12.5px] text-muted">
                A design picked here applies to this posting only. The Design tab on your résumé sets the
                default for every other one.
              </p>
            </div>
          {:else}
            {#key url}
              <TailorPanel
                doc={resume.doc}
                {view}
                {variant}
                {byHand}
                onVariant={(next) => void applyVariant(next)}
                onSaveToResume={(id, text) => void saveToResume(id, text)}
              />
            {/key}
          {/if}
        </div>

        <!-- The page -->
        <div
          class="card min-h-0 min-w-0 flex-1 flex-col overflow-hidden lg:flex {narrowPane === 'preview'
            ? 'flex'
            : 'hidden'}"
        >
          <ResumePreview
            pages={view.pages}
            maxPages={view.theme.max_pages}
            fill={view.fill}
            label="Résumé tailored to {heading}"
          />
        </div>
      </div>
    </div>
  {/if}
</div>

<style>
  /* Wide enough for the outline and a page that fills the preview card from
     top to bottom: the job card sits above it here, so there is more chrome
     over the page than in the builder (306px). Never narrower than it was. */
  .frame {
    --sheet: calc((100dvh - 306px) * 0.773 + 156px);
    max-width: max(1400px, calc(500px + 1.25rem + var(--sheet) + 3rem));
  }
</style>
