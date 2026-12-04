<script lang="ts">
  import type { ScrapedItem } from "$lib/api";

  // The posting as the employer wrote it, once the enrichment pass has fetched
  // it. Every field is optional, so this renders what it has and the caller
  // keeps its placeholder for the postings that came back with nothing.
  //
  // Nothing here is folded away by default. This *is* the posting — it is what
  // the reader opened the item to read — and a collapsed panel labelled "About
  // the role" hid the whole description behind a click nobody knew to make.
  // Perks stay last because they are the nice-to-know, not because they are
  // worth less than a fold.
  let { item }: { item: ScrapedItem } = $props();

  type Section = {
    key: string;
    label: string;
    lines: string[];
    /** Paragraphs rather than a bulleted list. */
    prose?: boolean;
  };

  /** The stored fields are newline-joined lines; split them back apart. */
  function lines(text: string | null | undefined): string[] {
    if (!text) return [];
    return text
      .split("\n")
      .map((l) => l.trim())
      .filter(Boolean);
  }

  const sections = $derived(
    (
      [
        {
          key: "about",
          label: "About the role",
          lines: lines(item.description),
          prose: true,
        },
        { key: "req", label: "Requirements", lines: lines(item.requirements) },
        {
          key: "resp",
          label: "Responsibilities",
          lines: lines(item.responsibilities),
        },
        { key: "perks", label: "Perks & benefits", lines: lines(item.perks) },
      ] satisfies Section[]
    ).filter((s) => s.lines.length > 0),
  );
</script>

{#if sections.length > 0}
  <div class="flex flex-col gap-6">
    {#each sections as section (section.key)}
      <section class="max-w-[72ch]">
        <h3 class="flex items-baseline gap-2 font-display text-[18px] font-bold">
          {section.label}
          {#if !section.prose}
            <span class="font-sans text-[13px] font-medium text-subtle tabular-nums">{section.lines.length}</span>
          {/if}
        </h3>
        {#if section.prose}
          <div class="mt-2 flex flex-col gap-2.5">
            {#each section.lines as line, i (i)}
              <p class="text-[15px] leading-relaxed text-muted">{line}</p>
            {/each}
          </div>
        {:else}
          <ul class="mt-2 flex list-none flex-col gap-2">
            {#each section.lines as line, i (i)}
              <li class="flex gap-2.5 text-[15px] leading-relaxed text-muted">
                <span class="mt-[0.6rem] h-1.5 w-1.5 shrink-0 rounded-full bg-brand/50" aria-hidden="true"></span>
                {line}
              </li>
            {/each}
          </ul>
        {/if}
      </section>
    {/each}
  </div>
{/if}
