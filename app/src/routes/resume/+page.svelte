<script lang="ts">
  import PageHeader from "$lib/components/PageHeader.svelte";
  import EmptyState from "$lib/components/EmptyState.svelte";
  import Field from "$lib/components/resume/Field.svelte";
  import EntryEditor from "$lib/components/resume/EntryEditor.svelte";
  import ImportPanel from "$lib/components/resume/ImportPanel.svelte";
  import ResumePreview from "$lib/components/resume/ResumePreview.svelte";
  import ResumeSwitcher from "$lib/components/resume/ResumeSwitcher.svelte";
  import { confirm } from "$lib/confirm.svelte";
  import { toast } from "$lib/toast.svelte";
  import ThemePicker from "$lib/components/resume/ThemePicker.svelte";
  import { tick } from "svelte";
  import { SvelteSet } from "svelte/reactivity";
  import {
    ChevronRight,
    ChevronsDownUp,
    ChevronsUpDown,
    Download,
    FileText,
    Loader,
    Palette,
    Plus,
    RotateCcw,
    Target,
    Trash2,
    Upload,
  } from "$lib/icons";
  import { resume, emptyEntry } from "$lib/resume.svelte";
  import { feed } from "$lib/feed.svelte";
  import { outcomeMessage, saveResumeJson, saveResumePdf } from "$lib/resumeFile";
  import type { ResumeSection } from "$lib/api";

  /**
   * The résumé builder: the master document, edited once, previewed live.
   *
   * The preview is not a mock-up of the PDF — it is the same positioned boxes
   * Rust hands the PDF writer, drawn as SVG. Whatever this shows is what the
   * file contains, including where every line wraps and whether it fits a page.
   *
   * There is no save button. Nothing else in this app has one either: edits go
   * to the store, which relays out after a beat and writes after a longer one.
   */

  let tab = $state<"content" | "design">("content");

  // --- getting around a long résumé ---
  //
  // Entries start folded to a line each and sections can fold too, so the
  // page reads as an outline; the bar over it jumps to a section and says
  // which one is in view. `fold` is "open all / fold all": every entry editor
  // follows a change of its counter, and otherwise keeps its own state.
  let fold = $state({ open: false, n: 0 });
  const foldedSections = new SvelteSet<string>();
  /** The entry just added, which arrives open: there is nothing to fold yet. */
  let added = $state<{ section: string; index: number } | null>(null);
  let pane = $state<HTMLDivElement | null>(null);
  let inView = $state("you");

  const sectionKey = (section: ResumeSection) => section.id || section.kind;

  function toggleEverything() {
    const open = !fold.open;
    fold = { open, n: fold.n + 1 };
    if (open) foldedSections.clear();
  }

  function toggleSection(key: string) {
    if (foldedSections.has(key)) foldedSections.delete(key);
    else foldedSections.add(key);
  }

  async function jump(key: string) {
    foldedSections.delete(key);
    await tick();
    const el = document.getElementById(`resume-${key}`);
    if (!el || !pane) return;
    // Straight there, under the bar. A smooth scroll is not reliable in every
    // webview — in some it never starts — and a jump that goes nowhere is worse
    // than one without an animation.
    const nav = pane.querySelector<HTMLElement>("nav[aria-label='Résumé sections']");
    const offset = (nav?.offsetHeight ?? 48) + 12;
    pane.scrollTo({
      top: pane.scrollTop + el.getBoundingClientRect().top - pane.getBoundingClientRect().top - offset,
    });
    inView = key;
  }

  /** The last section whose top has passed just under the jump bar. */
  function spy() {
    if (!pane || tab !== "content") return;
    const line = pane.getBoundingClientRect().top + 96;
    let current = "you";
    for (const el of pane.querySelectorAll<HTMLElement>("[data-resume-section]")) {
      if (el.getBoundingClientRect().top <= line) current = el.dataset.resumeSection ?? current;
    }
    inView = current;
  }
  let importing = $state(false);
  let importText = $state("");
  /** What is running, so each button spins for its own job and not the others'. */
  let busy = $state<null | "pdf" | "json" | "import" | "reset" | "create">(null);

  /** A file saved, or why not. A cancelled dialog says nothing. */
  function report(outcome: Parameters<typeof outcomeMessage>[0]) {
    const message = outcomeMessage(outcome);
    if (!message) return;
    if (outcome.ok) toast.success(message);
    else toast.error("save the file", message);
  }

  // Once per session, not once per visit: coming back to the builder must show
  // the document as the user left it, including edits the debounced save has
  // not written yet. `resume.ensure` carries the reasoning.
  $effect(() => {
    void resume.ensure();
  });

  const doc = $derived(resume.doc);
  const view = $derived(resume.view);

  /** "You", then every section, for the outline and the jump bar. */
  const outline = $derived<{ key: string; label: string; count: number | null }[]>(
    doc
      ? [
          { key: "you", label: "You", count: null },
          ...doc.sections.map((sec) => ({
            key: sectionKey(sec),
            label: sec.title || "Untitled",
            count: sec.entries.length,
          })),
        ]
      : [],
  );

  /** Up to two initials for the header's avatar, from the name on the résumé. */
  const initials = $derived(
    (doc?.contact.name ?? "")
      .trim()
      .split(/\s+/)
      .filter(Boolean)
      .map((w) => w[0])
      .filter((_, i, all) => i === 0 || i === all.length - 1)
      .join("")
      .toUpperCase(),
  );
  const overLimit = $derived(!!view && view.pages.length > (resume.theme?.max_pages ?? 1));
  function touch() {
    resume.touch();
  }

  function addEntry(section: ResumeSection) {
    added = { section: sectionKey(section), index: section.entries.length };
    foldedSections.delete(sectionKey(section));
    section.entries = [...section.entries, emptyEntry()];
    // Read once, when the new editor mounts; cleared so no later editor that
    // happens to land at that index opens too.
    void tick().then(() => (added = null));
    touch();
  }

  function removeEntry(section: ResumeSection, at: number) {
    section.entries = section.entries.filter((_, i) => i !== at);
    touch();
  }

  function moveEntry(section: ResumeSection, at: number, delta: number) {
    const to = at + delta;
    if (to < 0 || to >= section.entries.length) return;
    const next = [...section.entries];
    [next[at], next[to]] = [next[to], next[at]];
    section.entries = next;
    touch();
  }

  function addLink() {
    if (!doc) return;
    doc.contact.links = [...doc.contact.links, { label: "GitHub", url: "" }];
    touch();
  }

  function removeLink(at: number) {
    if (!doc) return;
    doc.contact.links = doc.contact.links.filter((_, i) => i !== at);
    touch();
  }

  async function downloadPdf() {
    if (!view) return;
    busy = "pdf";
    try {
      // Flush any pending debounce first, or the file could be a beat behind
      // the preview the user is looking at.
      await resume.save();
      report(
        await saveResumePdf({
          id: resume.id ?? undefined,
          theme: resume.theme ?? undefined,
          filename: view.filename,
          reveal: true,
        }),
      );
    } finally {
      busy = null;
    }
  }

  async function exportJson() {
    busy = "json";
    try {
      await resume.save();
      report(await saveResumeJson(resume.id ?? undefined, resume.name));
    } finally {
      busy = null;
    }
  }

  /** Empties the résumé, after asking. */
  async function resetResume() {
    const ok = await confirm({
      title: `Erase everything in “${resume.name}”?`,
      body: "Every section is emptied — contact details, experience, projects, skills. The design is kept. This cannot be undone, so export a resume.json first if anything here is worth keeping.",
      confirmLabel: "Erase résumé",
      danger: true,
    });
    if (!ok) return;
    busy = "reset";
    try {
      await resume.reset();
      toast.info("Erased. The headings are still there to fill in again.");
    } finally {
      busy = null;
    }
  }

  async function runImport() {
    if (!importText.trim()) return;
    busy = "import";
    try {
      await resume.importJson(importText);
      importing = false;
      importText = "";
      toast.success(`Imported as “${resume.name}”`);
    } catch (e) {
      toast.error("import that résumé", e);
    } finally {
      busy = null;
    }
  }

  async function startNew() {
    busy = "create";
    try {
      await resume.create();
    } catch (e) {
      toast.error("start a résumé", e);
    } finally {
      busy = null;
    }
  }
</script>


<svelte:head><title>Résumé · Anti-FOMO</title></svelte:head>

{#snippet saveState()}
  <span class="inline-flex items-center gap-1.5 text-[12.5px] text-subtle" aria-live="polite">
    <span
      class="h-2 w-2 rounded-full {resume.saving
        ? 'animate-pulse bg-star'
        : resume.dirty
          ? 'bg-subtle/50'
          : 'bg-job'}"
      aria-hidden="true"
    ></span>
    {#if resume.saving}Saving…{:else if resume.dirty}Unsaved{:else}Saved on this device{/if}
  </span>
{/snippet}

{#snippet backup(compact: boolean)}
  <button onclick={exportJson} disabled={busy === "json"} class="btn-soft disabled:opacity-50">
    {#if busy === "json"}<Loader size={15} class="animate-spin" />{:else}<Download size={15} />{/if}
    {compact ? "Export" : "Export JSON"}
  </button>
  <button
    onclick={() => (importing = !importing)}
    aria-expanded={importing}
    class="btn-soft {importing ? 'bg-brand-soft text-brand-soft-fg hover:bg-brand-soft' : ''}"
  >
    <Upload size={15} /> Import
  </button>
{/snippet}

<div class="flex h-full min-h-0 flex-col">
  <PageHeader title="Résumé" subtitle="Write it once, tailor it to every role" desktop={false} />

  <div class="pane flex-1" bind:this={pane} onscroll={spy}>
    {#if resume.loading}
      <div class="flex justify-center py-16" aria-busy="true" aria-label="Loading the résumé">
        <Loader size={22} class="animate-spin text-subtle" />
      </div>
    {:else if !resume.exists && resume.error}
      <!-- A read that failed is not "no résumé yet": offering to start one here
           would create a second row beside the one that could not be read. -->
      <EmptyState
        icon={FileText}
        title="The résumé could not be loaded"
        body={resume.error}
        actionLabel="Try again"
        onAction={() => void resume.load()}
      />
    {:else if !resume.exists}
      <div class="mx-auto max-w-2xl px-4 py-6">
        <EmptyState
          icon={FileText}
          title="No résumé yet"
          body="Start an empty one and fill in your experience, or bring in what you already have — a resume.json, or the CVs and notes sitting in a chat thread."
          actionLabel="Start a résumé"
          onAction={() => void startNew()}
          busy={busy === "create"}
        />
        <div class="-mt-8 text-center">
          <button onclick={() => (importing = !importing)} aria-expanded={importing} class="btn-soft">
            <Upload size={15} />
            Bring in an existing résumé
          </button>
        </div>
        {#if importing}
          <div class="card mt-6 p-6">
            <ImportPanel bind:text={importText} busy={busy === "import"} onImport={runImport} />
          </div>
        {/if}
      </div>
    {:else if doc}
      <div
        class="builder mx-auto grid w-full items-start gap-6 px-4 py-5 sm:px-6 md:py-7 lg:grid-cols-[minmax(26rem,1fr)_minmax(0,var(--sheet))] xl:grid-cols-[210px_minmax(30rem,1fr)_minmax(0,var(--sheet))]"
      >
        <!-- Left: where you are in it, and the one copy that leaves the device. -->
        <aside class="sticky top-6 hidden flex-col gap-4 xl:flex" aria-label="Outline and backup">
          {#if tab === "content"}
            <nav class="card flex flex-col gap-0.5 p-3" aria-label="Outline">
              <p class="px-3 pt-1 pb-2 font-display text-[15px] font-bold">Sections</p>
              {#each outline as item (item.key)}
                <button
                  onclick={() => jump(item.key)}
                  aria-current={inView === item.key ? "location" : undefined}
                  class="flex h-9 items-center gap-2 rounded-full px-3 text-left text-[13.5px] transition-colors {inView ===
                  item.key
                    ? 'bg-brand-soft font-semibold text-brand-soft-fg'
                    : 'font-medium text-muted hover:bg-hover hover:text-foreground'}"
                >
                  <span class="min-w-0 flex-1 truncate">{item.label}</span>
                  {#if item.count}<span class="text-[12px] tabular-nums opacity-70">{item.count}</span>{/if}
                </button>
              {/each}
              <button
                onclick={toggleEverything}
                class="mt-2 flex h-9 items-center gap-2 rounded-full px-3 text-[13px] font-semibold text-brand hover:bg-brand-soft"
              >
                {#if fold.open}<ChevronsDownUp size={15} />{:else}<ChevronsUpDown size={15} />{/if}
                {fold.open ? "Fold every entry" : "Open every entry"}
              </button>
            </nav>
          {/if}
          <section class="card flex flex-col gap-3 p-5">
            <h2 class="text-[15px] font-bold">Backup</h2>
            <p class="text-[13px] text-subtle">
              Everything is on this device only. An export is the one copy that is not.
            </p>
            <div class="flex flex-wrap gap-2">{@render backup(false)}</div>
          </section>
        </aside>

        <!-- Centre: the document. Room below the last section, so a jump to it
             can bring it to the top rather than stopping short. -->
        <div class="flex min-w-0 flex-col gap-4 {tab === 'content' ? 'lg:pb-[45dvh]' : ''}">
          <!-- The profile header: whose résumé, which version, and what to do with it. -->
          <section class="card overflow-hidden" aria-label="This résumé">
            <div class="relative h-20 overflow-hidden bg-brand-soft" aria-hidden="true">
              <span class="absolute -top-10 right-10 h-28 w-28 rounded-full bg-brand/15"></span>
              <span class="absolute top-8 right-40 h-16 w-16 rounded-full bg-brand/10"></span>
              <span class="absolute -top-6 left-1/3 h-14 w-14 rounded-full bg-brand/10"></span>
            </div>
            <div class="flex flex-col gap-4 px-5 pb-5 sm:px-6">
              <div class="flex flex-wrap items-end justify-between gap-3">
                <span
                  class="relative -mt-10 flex h-20 w-20 shrink-0 items-center justify-center rounded-full border-4 border-surface bg-brand text-brand-fg"
                  aria-hidden="true"
                >
                  {#if initials}
                    <span class="font-display text-[26px] font-bold">{initials}</span>
                  {:else}
                    <FileText size={28} />
                  {/if}
                </span>
                <div class="flex flex-wrap items-center gap-2">
                  <!-- The way into tailoring without a posting open: paste one,
                       or make a version by hand. -->
                  <a href="/resume/tailor" class="btn-soft h-10 px-4 text-[14px]" title="Tailor this résumé to a job">
                    <Target size={16} /> Tailor for a job
                  </a>
                  <button
                    onclick={downloadPdf}
                    disabled={busy === "pdf" || !view}
                    class="btn-primary h-10 px-5 text-[14px] disabled:opacity-50"
                  >
                    {#if busy === "pdf"}<Loader size={16} class="animate-spin" />{:else}<Download size={16} />{/if}
                    Save PDF
                  </button>
                </div>
              </div>
              <div>
                <h1 class="text-[26px] leading-tight font-bold sm:text-[28px]">
                  {doc.contact.name.trim() || "Your résumé"}
                </h1>
                <p class="mt-0.5 text-[14.5px] text-muted">
                  {[doc.contact.headline, doc.contact.location].filter((s) => s?.trim()).join(" · ") ||
                    "Write it once. Every role you open can tailor a copy of it to what that posting asks for."}
                </p>
              </div>
              <div class="flex flex-wrap items-center gap-x-3 gap-y-2">
                <ResumeSwitcher />
                {@render saveState()}
                <span class="flex-1"></span>
                <div class="flex gap-2 xl:hidden">{@render backup(true)}</div>
              </div>
              <div class="flex flex-wrap gap-2 border-t border-line-soft pt-4" role="group" aria-label="Edit">
                {#each [{ id: "content", label: "Content", icon: FileText }, { id: "design", label: "Design", icon: Palette }] as const as t (t.id)}
                  {@const Icon = t.icon}
                  <button onclick={() => (tab = t.id)} aria-pressed={tab === t.id} class="pill {tab === t.id ? 'pill-on' : ''}">
                    <Icon size={15} />
                    {t.label}
                  </button>
                {/each}
              </div>
            </div>
          </section>

          {#if resume.error}
            <p class="rounded-2xl bg-danger-soft px-4 py-3 text-[13.5px] text-danger" role="alert">{resume.error}</p>
          {/if}

          {#if importing}
            <section class="card animate-fade-in p-5 sm:px-6">
              <ImportPanel
                bind:text={importText}
                busy={busy === "import"}
                onImport={runImport}
                hint="Imports as a separate résumé and opens it. Export the one you have first if you want it back."
              />
            </section>
          {/if}

          {#if tab === "design"}
            <section class="card p-5 sm:px-6">
              <h2 class="mb-4 text-[18px] font-bold">Design</h2>
              {#if resume.theme}
                <ThemePicker theme={resume.theme} options={resume.themes} onChange={(next) => resume.setTheme(next)} />
              {/if}
            </section>

            <section class="card p-5 sm:px-6">
              <h2 class="text-[18px] font-bold">Start over</h2>
              <p class="mt-1 mb-4 max-w-[62ch] text-[14px] text-muted">
                Empties every section — contact details, experience, projects, skills — and leaves the blank
                headings behind. The design is kept. This cannot be undone, so export a resume.json first if
                there is anything in here worth keeping.
              </p>
              <button
                onclick={resetResume}
                disabled={busy === "reset"}
                class="inline-flex h-9 items-center gap-1.5 rounded-full bg-danger-soft px-4 text-[13px] font-semibold text-danger transition-colors hover:bg-danger hover:text-danger-fg disabled:opacity-50"
              >
                <RotateCcw size={15} />
                {busy === "reset" ? "Erasing…" : "Reset résumé"}
              </button>
            </section>
          {:else}
            <!-- Below xl the outline rail is gone, so the jump bar sticks to the
                 top of the pane instead: where you are, and a way to the rest. -->
            <nav
              class="sticky top-0 z-10 -mx-1 flex items-center gap-1 bg-background/90 px-1 py-2 backdrop-blur xl:hidden"
              aria-label="Résumé sections"
            >
              <div class="scrollbar-hide flex min-w-0 flex-1 items-center gap-1.5 overflow-x-auto">
                {#each outline as item (item.key)}
                  <button
                    onclick={() => jump(item.key)}
                    aria-current={inView === item.key ? "location" : undefined}
                    class="pill h-8 shrink-0 px-3 {inView === item.key ? 'pill-on' : ''}"
                  >
                    {item.label}
                    {#if item.count}<span class="text-[12px] tabular-nums opacity-70">{item.count}</span>{/if}
                  </button>
                {/each}
              </div>
              <button
                onclick={toggleEverything}
                class="tool shrink-0"
                title={fold.open ? "Fold every entry to one line" : "Open every entry"}
              >
                {#if fold.open}<ChevronsDownUp size={15} />{:else}<ChevronsUpDown size={15} />{/if}
                <span class="hidden sm:inline">{fold.open ? "Fold all" : "Open all"}</span>
              </button>
            </nav>

            <section class="card p-5 sm:px-6" id="resume-you" data-resume-section="you">
              <h2 class="mb-4 text-[18px] font-bold">You</h2>
              <div class="grid gap-3.5 sm:grid-cols-2">
                <Field label="Full name" autocomplete="name" bind:value={doc.contact.name} oninput={touch} placeholder="Ada Lovelace" />
                <Field
                  label="Headline"
                  bind:value={() => doc.contact.headline ?? "", (v) => (doc.contact.headline = v.trim() ? v : null)}
                  oninput={touch}
                  placeholder="Software Engineer"
                />
                <Field
                  label="Email"
                  type="email"
                  autocomplete="email"
                  bind:value={doc.contact.email}
                  oninput={touch}
                  placeholder="you@example.com"
                />
                <Field
                  label="Phone"
                  type="tel"
                  autocomplete="tel"
                  bind:value={doc.contact.phone}
                  oninput={touch}
                  placeholder="+1 416 555 0100"
                />
                <Field label="Location" bind:value={doc.contact.location} oninput={touch} placeholder="Toronto, ON" />
              </div>

              <h3 class="mt-6 mb-2.5 text-[15px] font-bold">Links</h3>
              <div class="flex flex-col gap-2.5">
                {#each doc.contact.links as link, i (i)}
                  <div class="flex items-end gap-2">
                    <div class="w-32 shrink-0">
                      <Field label="Label" bind:value={link.label} oninput={touch} placeholder="GitHub" />
                    </div>
                    <div class="min-w-0 flex-1">
                      <Field
                        label="URL"
                        type="url"
                        autocomplete="off"
                        bind:value={link.url}
                        oninput={touch}
                        placeholder="https://github.com/you"
                      />
                    </div>
                    <button onclick={() => removeLink(i)} aria-label="Remove link" class="tap mb-0.5 h-10 w-10 hover:text-danger">
                      <Trash2 size={16} />
                    </button>
                  </div>
                {/each}
              </div>
              <button onclick={addLink} class="btn-soft mt-3">
                <Plus size={15} strokeWidth={2.5} />
                Add a link
              </button>
              <p class="mt-2.5 text-[12.5px] text-subtle">
                Printed without the <code>https://</code> — “github.com/you” — and clickable in the PDF.
              </p>
            </section>

            {#each doc.sections as section (section.id || section.kind)}
              {@const key = sectionKey(section)}
              {@const folded = foldedSections.has(key)}
              <section class="card p-5 sm:px-6" id="resume-{key}" data-resume-section={key}>
                <div class="flex items-center gap-2 {folded ? '' : 'mb-4'}">
                  <button
                    onclick={() => toggleSection(key)}
                    aria-expanded={!folded}
                    aria-label="{folded ? 'Open' : 'Fold'} {section.title || 'this section'}"
                    class="tap -ml-2 h-9 w-9 shrink-0"
                  >
                    <ChevronRight size={17} class="transition-transform {folded ? '' : 'rotate-90'}" />
                  </button>
                  <input
                    bind:value={section.title}
                    oninput={touch}
                    aria-label="Section name"
                    class="min-w-0 flex-1 rounded-xl border-0 bg-transparent px-2 py-1 font-display text-[18px] font-bold outline-none hover:bg-hover focus-visible:bg-hover focus-visible:outline-none"
                  />
                  <span class="chip shrink-0 bg-hover text-muted tabular-nums">
                    {section.entries.length}
                    {section.entries.length === 1 ? "entry" : "entries"}
                  </span>
                </div>

                {#if !folded}
                  {#if section.kind === "skills"}
                    <p class="mb-4 max-w-[62ch] text-[14px] text-muted">
                      Leave this empty and the skills line is built from the skills you picked in Settings, with
                      whatever the posting asks for leading. Add a line here to write it yourself instead.
                    </p>
                  {/if}

                  <div class="flex flex-col gap-2.5">
                    {#each section.entries as entry, i (entry.id || i)}
                      <EntryEditor
                        bind:entry={section.entries[i]}
                        kind={section.kind}
                        index={i}
                        count={section.entries.length}
                        onChange={touch}
                        onRemove={() => removeEntry(section, i)}
                        onMove={(d) => moveEntry(section, i, d)}
                        startOpen={added?.section === key && added.index === i}
                        {fold}
                      />
                    {/each}
                  </div>

                  <button
                    onclick={() => addEntry(section)}
                    class="mt-3 flex h-11 w-full items-center justify-center gap-2 rounded-2xl border-2 border-dashed border-line text-[13.5px] font-semibold text-muted transition-colors hover:border-brand hover:text-brand"
                  >
                    <Plus size={16} strokeWidth={2.5} />
                    Add {section.kind === "skills" ? "a skills line" : "an entry"}
                  </button>
                {/if}
              </section>
            {/each}
          {/if}
        </div>

        <!-- Right: the page. Sticky at lg: so it stays beside whatever is being
             edited, and a page viewer with its own height so every page is
             reachable from it. -->
        <aside class="flex flex-col gap-3 lg:sticky lg:top-6 lg:h-[calc(100dvh-7.5rem)]" aria-label="Preview">
          <div
            class="card h-[min(80dvh,860px)] shrink-0 overflow-hidden lg:h-auto lg:min-h-0 lg:flex-1 {view
              ? ''
              : 'flex items-center justify-center'}"
          >
            {#if view}
              <ResumePreview
                pages={view.pages}
                maxPages={resume.theme?.max_pages ?? 1}
                fill={view.fill}
                label="Your résumé"
              />
            {:else}
              <Loader size={20} class="animate-spin text-subtle" />
            {/if}
          </div>
          {#if view && overLimit}
            <p class="rounded-2xl bg-star-soft px-4 py-3 text-[13px] text-star">
              This runs to {view.pages.length} pages. Raise the page limit under Design, or trim a few bullets.
            </p>
          {/if}
          {#if !feed.needsSkillsSetup && doc.sections.some((s) => s.kind === "skills" && s.entries.length === 0)}
            <p class="px-1 text-[12.5px] text-subtle">
              Your skills line comes from the {feed.skills.length} skills on your profile.
            </p>
          {/if}
        </aside>
      </div>
    {/if}
  </div>
</div>

<style>
  /* The page column is as wide as the page needs to fill the preview card
     from top to bottom, so a taller window draws a larger page rather than
     a fixed strip with paper floating in it. A letter page is 0.773 as wide
     as it is tall; 216px is the chrome above and below the page (the top
     bar, the gaps, the preview's toolbar and padding) and 156px the chrome
     beside it (the thumbnail strip, the padding, the scrollbar). The editor
     takes what is left, up to 52rem — a form wider than that is harder to
     read, not easier — and the whole grid is centred. */
  .builder {
    --sheet: calc((100dvh - 216px) * 0.773 + 156px);
    max-width: max(1400px, calc(210px + 52rem + var(--sheet) + 6rem));
  }
</style>
