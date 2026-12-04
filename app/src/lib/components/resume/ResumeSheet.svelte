<script lang="ts">
  import { cssColor, type ResumePage, type ResumeFontStyle } from "$lib/api";

  /**
   * One page of the résumé, drawn from the same positioned boxes the PDF
   * writer draws.
   *
   * **SVG, not positioned divs.** An `<svg><text y>` puts the baseline exactly
   * at `y`, which is what PDF's `Tm` operator does too — so a box drawn here
   * and the same box drawn into the file land in the identical place. HTML
   * would mean reproducing CSS line-box maths (content area, half-leading,
   * the font's own ascent) just to work out where a baseline ends up, and
   * being a fraction of a point out on every line of a document whose whole
   * job is fitting one page.
   *
   * Nothing is measured here either. Rust already wrapped the text and
   * resolved every alignment to a left `x`, so the browser is only asked to
   * paint runs, never to lay them out. That is why there is no `text-anchor`
   * and why every string is a single unwrapped line.
   *
   * The page is deliberately **not** theme-aware. Paper is white and résumé
   * ink is dark whatever the app's theme is, so the surrounding chrome dims in
   * dark mode and the sheet itself does not.
   *
   * The same component draws the full-size page and the thumbnails beside it;
   * only `width` differs, and the viewBox does the scaling.
   */
  let {
    page,
    /** On-screen width in CSS pixels; the height follows the page's shape. */
    width,
    greek = false,
    class: klass = "",
  }: {
    page: ResumePage;
    width: number;
    /**
     * Each line of text as a grey bar, for a thumbnail. At 62px wide a line
     * of type is a pixel tall and cannot be read, but WebKit still shapes
     * every run of it: five thumbnails were four-fifths of the text on the
     * Résumé page, a quarter of a second of its first paint, and paid again
     * on every edit, since the preview redraws as you type.
     */
    greek?: boolean;
    class?: string;
  } = $props();

  /**
   * How long a run is, near enough for a bar a pixel tall. The layout knows
   * the exact advance but does not ship it, and the page beside the
   * thumbnails is the one that has to be exact.
   */
  function barWidth(item: { text: string; size: number; style: ResumeFontStyle; tracking: number }): number {
    const em = item.style === "bold" || item.style === "bolditalic" ? 0.55 : 0.5;
    return item.text.trimEnd().length * (item.size * em + (item.tracking || 0));
  }

  const FAMILY = {
    serif: '"Resume Serif", "Liberation Serif", "Times New Roman", serif',
    sans: '"Resume Sans", Inter, system-ui, sans-serif',
  } as const;

  function weight(style: ResumeFontStyle): number {
    return style === "bold" || style === "bolditalic" ? 700 : 400;
  }

  function slant(style: ResumeFontStyle): "italic" | "normal" {
    return style === "italic" || style === "bolditalic" ? "italic" : "normal";
  }
</script>

<svg
  viewBox="0 0 {page.width} {page.height}"
  width={width}
  height={(width * page.height) / page.width}
  class="block shrink-0 bg-white {klass}"
  xmlns="http://www.w3.org/2000/svg"
  aria-hidden="true"
>
  <!-- The sheet. Explicit rather than inherited: the app's dark mode must
       not tint the paper. -->
  <rect x="0" y="0" width={page.width} height={page.height} fill="#ffffff" />

  {#each page.items as item, i (i)}
    {#if item.kind === "rect"}
      <rect x={item.x} y={item.y} width={item.w} height={item.h} fill={cssColor(item.color)} />
    {:else if item.kind === "text" && greek}
      <rect
        x={item.x}
        y={item.y - item.size * 0.68}
        width={barWidth(item)}
        height={item.size * 0.6}
        fill={cssColor(item.color)}
        opacity="0.45"
      />
    {:else if item.kind === "text"}
      <text
        x={item.x}
        y={item.y}
        font-family={FAMILY[item.family]}
        font-size={item.size}
        font-weight={weight(item.style)}
        font-style={slant(item.style)}
        letter-spacing={item.tracking || null}
        fill={cssColor(item.color)}
        xml:space="preserve">{item.text}</text
      >
    {/if}
  {/each}
</svg>
