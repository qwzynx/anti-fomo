<script lang="ts">
  import { goto } from "$app/navigation";
  import { listResumes } from "$lib/api";
  import { feed } from "$lib/feed.svelte";
  import { FileText, Hash, Pencil, UserRound } from "$lib/icons";
  import { roles } from "$lib/roles.svelte";

  // Home's left rail: what the ranking knows about you, and the searches you
  // come back to. Everything the feed's "n of m skills" and "matches your
  // interests" lines are computed from is on this card, one tap from changing.
  // There are no accounts, so there is no name or photo — just what you told it.

  let resumes = $state<number | null>(null);

  $effect(() => {
    let live = true;
    listResumes().then(
      (list) => live && (resumes = list.length),
      () => live && (resumes = null),
    );
    return () => {
      live = false;
    };
  });

  const skills = $derived(feed.skills);
  const interests = $derived(feed.interests);
  const SKILLS_SHOWN = 12;

  async function openSearch(id: string) {
    await roles.apply(id);
    await goto("/internships");
  }
</script>

<section class="card overflow-hidden" aria-labelledby="profile-title">
  <!-- The band: a quiet field of the accent, with a little geometry so it reads
       as a cover rather than a coloured bar. Decoration only. -->
  <div class="relative h-[72px] overflow-hidden bg-brand-soft" aria-hidden="true">
    <span class="absolute -top-9 -right-6 h-24 w-24 rounded-full bg-brand/15"></span>
    <span class="absolute top-10 right-16 h-14 w-14 rounded-full bg-brand/10"></span>
    <span class="absolute -top-6 left-6 h-12 w-12 rounded-full bg-brand/10"></span>
  </div>
  <div class="flex flex-col gap-4 px-5 pb-5">
    <span
      class="relative -mt-9 flex h-[72px] w-[72px] items-center justify-center rounded-full border-4 border-surface bg-hover text-muted"
      aria-hidden="true"
    >
      <UserRound size={30} strokeWidth={1.8} />
    </span>
    <div>
      <h2 id="profile-title" class="text-[19px] leading-tight font-bold">Your profile</h2>
      <a href="/resume" class="mt-0.5 flex items-center gap-1.5 text-[13px] text-subtle hover:text-foreground">
        <FileText size={13} class="shrink-0" />
        {#if resumes === null}
          Résumé builder
        {:else if resumes === 0}
          No résumé yet — start one
        {:else}
          {resumes} {resumes === 1 ? "résumé" : "résumés"}
        {/if}
      </a>
    </div>

    <div class="flex flex-col gap-2">
      <div class="flex items-center justify-between">
        <span class="text-[12px] font-bold text-muted">Skills</span>
        <button
          onclick={() => feed.openSkillsForm()}
          aria-label="Edit skills"
          class="tap h-7 w-7"
        >
          <Pencil size={13} />
        </button>
      </div>
      {#if skills.length > 0}
        <div class="flex flex-wrap gap-1.5">
          {#each skills.slice(0, SKILLS_SHOWN) as skill (skill)}
            <span class="chip bg-brand-soft text-brand-soft-fg">{skill}</span>
          {/each}
          {#if skills.length > SKILLS_SHOWN}
            <button onclick={() => feed.openSkillsForm()} class="chip bg-hover text-muted">
              +{skills.length - SKILLS_SHOWN} more
            </button>
          {/if}
        </div>
      {:else}
        <button
          onclick={() => feed.openSkillsForm()}
          class="rounded-2xl bg-hover px-3 py-2.5 text-left text-[13px] text-muted hover:text-foreground"
        >
          Add what you can build, and every role shows how much of it you cover.
        </button>
      {/if}
    </div>

    <div class="flex flex-col gap-2">
      <div class="flex items-center justify-between">
        <span class="text-[12px] font-bold text-muted">Interests</span>
        <a href="/settings" aria-label="Edit interests" class="tap h-7 w-7"><Pencil size={13} /></a>
      </div>
      {#if interests.length > 0}
        <div class="flex flex-wrap gap-1.5">
          {#each interests as interest (interest)}
            <span class="chip bg-hover font-medium text-muted">{interest}</span>
          {/each}
        </div>
      {:else}
        <a href="/settings" class="rounded-2xl bg-hover px-3 py-2.5 text-[13px] text-muted hover:text-foreground">
          Pick interests to rank everything around what you care about.
        </a>
      {/if}
    </div>
  </div>
</section>

<section class="card flex flex-col gap-2 p-5" aria-labelledby="searches-title">
  <h2 id="searches-title" class="text-[16px] font-bold">Saved searches</h2>
  {#if roles.saved.length > 0}
    <div class="-mx-2 flex flex-col">
      {#each roles.saved as s (s.id)}
        <button
          onclick={() => void openSearch(s.id)}
          class="flex h-9 items-center gap-2 rounded-full px-2 text-left text-[13px] font-medium text-muted hover:bg-hover hover:text-foreground"
        >
          <Hash size={14} class="shrink-0 text-subtle" />
          <span class="min-w-0 flex-1 truncate">{s.name}</span>
        </button>
      {/each}
    </div>
  {:else}
    <p class="text-[13px] text-subtle">
      None yet. Save a search on Roles and it shows up here.
    </p>
    <a href="/internships" class="text-[13px] font-semibold text-brand">Go to Roles</a>
  {/if}
</section>
