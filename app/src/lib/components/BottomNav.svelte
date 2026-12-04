<script lang="ts">
  import { page } from "$app/state";
  import { feed } from "$lib/feed.svelte";
  import { NAV } from "$lib/nav";

  // This ships on Android, where a bar of tabs at the top is out of thumb
  // reach. Phones and small tablets get this tab bar; md: and up switches to
  // the top bar, so the two navigations are never on screen together. Both
  // render the same `NAV`, so no destination exists on one size only.
  const savedCount = $derived(feed.status?.saved_count ?? 0);
</script>

<nav
  class="safe-bottom fixed inset-x-0 bottom-0 z-40 border-t border-line bg-background md:hidden"
  aria-label="Main"
>
  <div class="flex items-stretch justify-around px-1">
    {#each NAV as link (link.href)}
      {@const active = link.match(page.url.pathname)}
      <a
        href={link.href}
        aria-current={active ? "page" : undefined}
        class="flex flex-1 flex-col items-center gap-1 py-2 text-[11px] transition-colors
               {active ? 'font-bold text-brand-soft-fg' : 'font-medium text-subtle'}"
      >
        <!-- The lit tab is a soft pill behind its icon: easier to find at a
             glance on a phone than a colour change alone. -->
        <span
          class="relative flex h-8 w-14 items-center justify-center rounded-full transition-colors
                 {active ? 'bg-brand-soft' : ''}"
        >
          <link.icon size={21} strokeWidth={active ? 2.4 : 2} />
          {#if link.href === "/saved" && savedCount > 0}
            <span
              class="absolute -top-0.5 right-1.5 min-w-4 rounded-full bg-brand px-1 text-[9px] leading-4 font-bold text-brand-fg"
            >
              {savedCount > 99 ? "99+" : savedCount}
            </span>
          {/if}
        </span>
        {link.label}
      </a>
    {/each}
  </div>
</nav>
