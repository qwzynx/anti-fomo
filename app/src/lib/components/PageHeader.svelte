<script lang="ts">
  import { page } from "$app/state";
  import { feed } from "$lib/feed.svelte";
  import { RefreshCw, Search, Square } from "$lib/icons";
  import { SETTINGS } from "$lib/nav";
  import { search } from "$lib/search.svelte";

  // The bar across the top of a view: what you are looking at, how much of it
  // there is, and the view's own controls. It is chrome, not a page title —
  // one line, fixed, with the content scrolling in a pane beneath it.
  //
  // On a phone there is no top bar, so search, refresh and Settings live here
  // too. A view whose content opens with its own heading (Home, Events) passes
  // `desktop={false}`: at md: and up the top bar already says where you are.
  let {
    title,
    subtitle,
    actions,
    children,
    desktop = true,
  }: {
    title: string;
    subtitle?: string;
    /** Controls on the right edge. */
    actions?: import("svelte").Snippet;
    /** Controls that fill the middle, e.g. a search field. */
    children?: import("svelte").Snippet;
    /** Shown at md: and up as well as on a phone. */
    desktop?: boolean;
  } = $props();
</script>

<header class="toolbar {desktop ? '' : 'md:hidden'}">
  <div class="flex min-w-0 items-baseline gap-2.5 {children ? 'shrink-0' : 'flex-1'}">
    <h1 class="shrink-0 text-[18px] font-bold">{title}</h1>
    {#if subtitle}
      <p class="hidden min-w-0 truncate text-[13px] text-subtle sm:block">{subtitle}</p>
    {/if}
  </div>

  {#if children}
    <div class="flex min-w-0 flex-1 items-center gap-2">{@render children()}</div>
  {/if}

  <div class="flex shrink-0 items-center gap-1">
    {#if actions}{@render actions()}{/if}

    <!-- md: and up has all three of these in the top bar. -->
    <button onclick={() => search.show()} aria-label="Search" class="tool h-9 w-9 md:hidden">
      <Search size={17} />
    </button>
    {#if feed.refreshing}
      <button
        onclick={() => feed.stop()}
        disabled={feed.phase === "stopping"}
        aria-label="Stop scraping"
        class="tool h-9 w-9 md:hidden"
      >
        <Square size={14} class="fill-current" />
      </button>
    {:else}
      <button
        onclick={() => feed.refresh(true)}
        aria-label="Refresh all sources"
        class="tool h-9 w-9 md:hidden"
      >
        <RefreshCw size={16} />
      </button>
    {/if}
    {#if !page.url.pathname.startsWith(SETTINGS.href)}
      <a href={SETTINGS.href} aria-label={SETTINGS.label} class="tool h-9 w-9 md:hidden">
        <SETTINGS.icon size={17} />
      </a>
    {/if}
  </div>
</header>
