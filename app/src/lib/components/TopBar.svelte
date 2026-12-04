<script lang="ts">
  import { page } from "$app/state";
  import { timeAgo } from "$lib/api";
  import { feed } from "$lib/feed.svelte";
  import { Monitor, Moon, Radar, RefreshCw, Search, Square, Sun } from "$lib/icons";
  import { NAV, SETTINGS } from "$lib/nav";
  import { modKey } from "$lib/platform";
  import { search } from "$lib/search.svelte";
  import { theme } from "$lib/theme.svelte";

  // The app's chrome on a desktop: one bar across the top with search on the
  // left, the five destinations as icon-over-label tabs, and the sync state on
  // the right. It replaced a 232px sidebar, which spent a fifth of the window
  // on navigation the reader uses a few times a session.
  //
  // Below md: there is no top bar; the tab bar at the bottom carries the same
  // destinations and each page's own header carries search and refresh.

  const path = $derived(page.url.pathname);
  const ThemeIcon = $derived(theme.value === "light" ? Sun : theme.value === "dark" ? Moon : Monitor);

  const counts = $derived<Record<string, number | null>>({
    "/internships": feed.internships.length || null,
    "/saved": feed.status?.saved_count || null,
  });

  const synced = $derived(
    feed.refreshing
      ? feed.phase === "stopping"
        ? "Stopping…"
        : "Syncing…"
      : feed.status?.last_refresh
        ? `Synced ${timeAgo(feed.status.last_refresh)}`
        : "Never synced",
  );

  /** A badge, not a figure: "8.7k" fits beside an icon where "8,727" sits on top of it. */
  function format(n: number): string {
    if (n < 1000) return String(n);
    return n < 10_000 ? `${(n / 1000).toFixed(1).replace(/\.0$/, "")}k` : `${Math.round(n / 1000)}k`;
  }
</script>

<header
  class="hidden shrink-0 border-b border-line bg-background/90 backdrop-blur-md md:block"
  aria-label="App"
>
  <div class="mx-auto flex h-[68px] max-w-[1400px] items-center gap-4 px-5">
    <a href="/" class="flex shrink-0 items-center gap-2.5" aria-label="Anti-FOMO home">
      <span class="flex h-[34px] w-[34px] items-center justify-center rounded-[11px] bg-brand text-brand-fg">
        <Radar size={18} strokeWidth={2.4} />
      </span>
      <span class="hidden font-display text-[18px] font-bold tracking-tight lg:inline">Anti-FOMO</span>
    </a>

    <button
      onclick={() => search.show()}
      class="flex h-[42px] w-full max-w-[300px] min-w-0 items-center gap-2.5 rounded-full bg-surface pr-2 pl-4 text-left text-[13px] text-subtle shadow-card transition-colors hover:text-muted"
    >
      <Search size={16} class="shrink-0" />
      <span class="min-w-0 flex-1 truncate">Search roles, companies, events</span>
      <span class="kbd shrink-0">{modKey}K</span>
    </button>

    <div class="flex-1"></div>

    <nav class="flex items-center gap-0.5" aria-label="Main">
      {#each NAV as link (link.href)}
        {@const active = link.match(path)}
        {@const count = counts[link.href]}
        <a
          href={link.href}
          aria-current={active ? "page" : undefined}
          class="relative flex h-[52px] min-w-[68px] flex-col items-center justify-center gap-px rounded-2xl px-2 text-[12px] transition-colors
                 {active
            ? 'bg-brand-soft font-bold text-brand-soft-fg'
            : 'font-medium text-muted hover:bg-hover hover:text-foreground'}"
        >
          <link.icon size={20} strokeWidth={active ? 2.3 : 1.9} />
          {link.label}
          {#if count}
            <span
              class="absolute top-1 left-[calc(50%+6px)] rounded-full px-1.5 text-[10px] leading-4 font-semibold tabular-nums
                     {active ? 'bg-brand text-brand-fg' : 'bg-hover text-subtle'}"
              aria-label="{count} {link.label.toLowerCase()}"
            >
              {format(count)}
            </span>
          {/if}
        </a>
      {/each}
    </nav>

    <div class="flex shrink-0 items-center gap-1">
      {#if feed.refreshing}
        <button
          onclick={() => feed.stop()}
          disabled={feed.phase === "stopping"}
          title="Stop — what was found stays"
          class="flex h-10 items-center gap-2 rounded-full bg-surface px-3.5 text-[13px] font-medium text-muted shadow-card hover:text-foreground disabled:opacity-60"
        >
          <Square size={11} class="shrink-0 fill-current" />
          <span class="hidden xl:inline">{synced}</span>
        </button>
      {:else}
        <button
          onclick={() => feed.refresh(true)}
          title="{synced} — refresh all sources"
          class="flex h-10 items-center gap-2 rounded-full bg-surface px-3.5 text-[13px] font-medium text-muted shadow-card hover:text-foreground"
        >
          <span
            class="h-2 w-2 shrink-0 rounded-full {feed.status?.stale ? 'bg-star' : 'bg-job'}"
            aria-hidden="true"
          ></span>
          <span class="hidden xl:inline">{synced}</span>
          <RefreshCw size={13} class="shrink-0" />
        </button>
      {/if}
      <button
        onclick={() => theme.cycle()}
        aria-label="Switch theme (currently {theme.value})"
        title="Theme: {theme.value}"
        class="tap h-10 w-10"
      >
        <ThemeIcon size={17} />
      </button>
      <a
        href={SETTINGS.href}
        aria-label={SETTINGS.label}
        aria-current={path.startsWith(SETTINGS.href) ? "page" : undefined}
        title={SETTINGS.label}
        class="tap h-10 w-10 {path.startsWith(SETTINGS.href) ? 'bg-brand-soft text-brand-soft-fg' : ''}"
      >
        <SETTINGS.icon size={18} />
      </a>
    </div>
  </div>
</header>
