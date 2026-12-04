<script lang="ts">
  import { untrack } from "svelte";
  import type { ApplicationStatus, ScrapedItem } from "$lib/api";
  import { APPLICATION_STATUSES, PHASES, isInPlay, statusDotClass, statusLabel } from "$lib/applications";
  import { ago, exactDate, gap, shortDate, sinceApplied, sinceLastChange } from "$lib/elapsed";
  import { feed } from "$lib/feed.svelte";
  import { Check } from "$lib/icons";

  // Where your application to this role stands, how it got there, and a note
  // to yourself about it. Lives in the posting itself, because that is where
  // you are when you apply; the Applications view filters by it. Choosing a
  // status saves the role, and choosing the current one again clears it.
  let { item }: { item: ScrapedItem } = $props();

  const app = $derived(feed.application(item.url));
  const status = $derived(app?.status ?? null);
  const history = $derived(app?.history ?? []);

  let note = $state("");
  let noteTimer: ReturnType<typeof setTimeout> | undefined;
  /** Shown only once there is something to note, or the reader asks for it. */
  let noteOpen = $state(false);

  // A different posting: show what is stored for it. Keyed on the URL alone —
  // re-reading on every change to the tracker would close a note the reader
  // had just opened, and race the text they are typing into it.
  $effect(() => {
    const url = item.url;
    untrack(() => {
      note = feed.application(url)?.note ?? "";
      noteOpen = note !== "";
    });
  });

  function pick(next: ApplicationStatus) {
    void feed.setApplication(item, status === next ? null : next, note || null);
  }

  /** The write a pending note owes, bound to the posting it was typed for. */
  let pendingNote: (() => void) | null = null;

  function onNote(value: string) {
    note = value;
    clearTimeout(noteTimer);
    // Captured now, not read when the timer fires: by then the pane may be
    // showing another posting (j/k), and the note must not follow it there.
    const target = item;
    const stage = status;
    pendingNote = () => {
      pendingNote = null;
      void feed.setApplication(target, stage, value || null);
    };
    noteTimer = setTimeout(() => pendingNote?.(), 600);
  }

  // Leaving the posting mid-sentence (closing the modal, moving the
  // selection) writes what was typed rather than dropping it.
  $effect(() => () => {
    clearTimeout(noteTimer);
    pendingNote?.();
  });

  const groups = PHASES.map((p) => ({ ...p, statuses: APPLICATION_STATUSES.filter((s) => s.phase === p.phase) }));

  /**
   * One line on how long things have taken: since applying and since the last
   * change while it is in play ("12 days since you applied · No change in 9
   * days"), and when it was decided once it is not.
   */
  const summary = $derived.by(() => {
    const now = Date.now();
    if (isInPlay(status)) return [sinceApplied(history, now), sinceLastChange(history, now)].filter(Boolean).join(" · ");
    const last = history.at(-1);
    if (status && last) return `${statusLabel(status)} ${ago(last.at, now)}`;
    return "";
  });

  /** The history as it reads, oldest first: each step's date, age, and the wait before it. */
  const steps = $derived.by(() => {
    const now = Date.now();
    return history.map((e, i) => ({
      id: e.id,
      status: e.status,
      label: e.status ? statusLabel(e.status) : "Not applied",
      at: e.at,
      date: shortDate(e.at, now),
      exact: exactDate(e.at),
      ago: ago(e.at, now),
      after: i > 0 ? gap(history[i - 1].at, e.at) : null,
      backfilled: e.backfilled,
    }));
  });
</script>

<section class="rounded-[20px] bg-sidebar p-5" aria-labelledby="tracker-{item.url}">
  <div class="mb-3.5 flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1">
    <h3 id="tracker-{item.url}" class="font-display text-[17px] font-bold">Your application</h3>
    {#if summary}
      <p class="text-[12px] text-muted">{summary}</p>
    {/if}
  </div>

  <div class="flex flex-wrap items-center gap-1.5" role="group" aria-label="Application status">
    {#each groups as group, g (group.phase)}
      {#if g > 0}<span class="mx-0.5 h-4 w-px shrink-0 bg-line" aria-hidden="true"></span>{/if}
      {#each group.statuses as s (s.value)}
        {@const active = status === s.value}
        <button
          onclick={() => pick(s.value)}
          aria-pressed={active}
          title={active ? `${s.hint} — choose again to clear` : s.hint}
          class="inline-flex h-8 items-center gap-1 rounded-full px-3 text-[12.5px] font-semibold transition-colors
                 {active ? s.activeClass : 'border border-line bg-surface text-muted hover:border-subtle hover:text-foreground'}"
        >
          {#if active}<Check size={11} strokeWidth={3} />{/if}
          {s.label}
        </button>
      {/each}
    {/each}
    {#if !noteOpen}
      <button
        onclick={() => (noteOpen = true)}
        class="h-8 rounded-full px-2 text-[12.5px] font-semibold text-brand hover:underline"
      >
        Add note
      </button>
    {/if}
  </div>

  {#if steps.length > 0}
    <ol class="mt-4" aria-label="Status history">
      {#each steps as step, i (step.id)}
        {@const last = i === steps.length - 1}
        <li class="relative flex gap-3 {last ? '' : 'pb-3'}">
          {#if !last}
            <span class="absolute top-4 bottom-0 left-[4px] w-px bg-line" aria-hidden="true"></span>
          {/if}
          <span class="mt-1.5 h-[9px] w-[9px] shrink-0 rounded-full {statusDotClass(step.status)}" aria-hidden="true"
          ></span>
          <div class="min-w-0 flex-1">
            <div class="flex flex-wrap items-baseline justify-between gap-x-3">
              <span class="text-[13px] {last ? 'font-semibold' : 'font-medium text-muted'}">{step.label}</span>
              <span class="text-[12px] text-subtle tabular-nums">
                <time datetime={step.at} title={step.exact}>{step.date}</time>
                · {step.ago}
              </span>
            </div>
            {#if step.after}
              <p class="text-[11px] text-subtle">{step.after}</p>
            {/if}
            <!-- Backfilled past Applied: there were steps before it nobody wrote down. -->
            {#if step.backfilled && i === 0 && step.status !== "applied"}
              <p class="text-[11px] text-subtle">Tracked before history was kept — earlier steps weren't recorded</p>
            {/if}
          </div>
        </li>
      {/each}
    </ol>
  {/if}

  {#if noteOpen}
    <textarea
      value={note}
      oninput={(e) => onNote(e.currentTarget.value)}
      rows="2"
      maxlength="2000"
      placeholder="Referral, recruiter, interview dates, follow-ups…"
      aria-label="Note on this application"
      class="control control-focus mt-3 block w-full resize-y rounded-2xl border-transparent text-sm leading-relaxed shadow-card"
    ></textarea>
  {/if}
</section>
