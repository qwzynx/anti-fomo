<script lang="ts">
  import type { IconComponent } from "$lib/icons";

  // One empty state for every list in the app: same shape whether the cause is
  // an over-tight filter, an empty cache, or a genuinely empty saved list.
  let {
    icon,
    title,
    body,
    actionLabel,
    onAction,
    busy = false,
  }: {
    icon: IconComponent;
    title: string;
    body?: string;
    actionLabel?: string;
    onAction?: () => void;
    busy?: boolean;
  } = $props();

  const Icon = $derived(icon);
</script>

<div class="flex flex-col items-center px-6 py-16 text-center">
  <div class="mb-4 flex h-14 w-14 items-center justify-center rounded-2xl bg-brand-soft text-brand-soft-fg">
    <Icon size={24} />
  </div>
  <p class="font-display text-[19px] font-bold">{title}</p>
  {#if body}
    <p class="mt-1.5 max-w-sm text-[14px] text-muted">{body}</p>
  {/if}
  {#if actionLabel && onAction}
    <button onclick={onAction} disabled={busy} class="btn-primary mt-5 h-10 px-5 text-[14px]">
      {busy ? "Working…" : actionLabel}
    </button>
  {/if}
</div>
