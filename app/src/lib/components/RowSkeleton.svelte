<script lang="ts">
  // Mirrors ItemRow's real geometry rather than showing a grey block, so the
  // page does not visibly reflow when the cards arrive.
  let { count = 6 }: { count?: number } = $props();
</script>

<div class="flex flex-col gap-2.5">
  {#each { length: count } as _, i (i)}
    <div class="flex animate-pulse flex-col gap-3 rounded-[18px] bg-surface p-4 shadow-card" style="animation-delay: {i * 60}ms">
      <div class="flex items-start gap-3">
        <div class="h-11 w-11 shrink-0 rounded-[13px] bg-line"></div>
        <div class="min-w-0 flex-1 pt-1">
          <div class="mb-2 h-3.5 w-3/5 rounded-full bg-line"></div>
          <div class="h-3 w-2/5 rounded-full bg-line-soft"></div>
        </div>
      </div>
      <div class="flex gap-1.5">
        <div class="h-5 w-24 rounded-full bg-line-soft"></div>
        <div class="h-5 w-20 rounded-full bg-line-soft"></div>
      </div>
    </div>
  {/each}
</div>
