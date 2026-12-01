/**
 * What the full-text index says about a query's words, for the postings whose
 * fetched description mentions one — the part of a search that list rows
 * cannot answer, since they carry no description. Shared by every page with a
 * search field over postings, so they all find the same things.
 *
 * Call during a component's setup: it owns an effect. The answer arrives a
 * beat after the rows' own matches, and a stale one (the query moved on while
 * it was in flight) is dropped by its key.
 */

import * as api from "./api";
import { indexableTerms, type DescriptionHits, type ParsedQuery } from "./query";

export function descriptionHits(query: () => ParsedQuery): { readonly hits: DescriptionHits | undefined } {
  let described = $state.raw<{ key: string; hits: DescriptionHits } | null>(null);
  const key = $derived(indexableTerms(query()).join(" "));

  $effect(() => {
    const asked = key;
    if (!asked) {
      described = null;
      return;
    }
    let live = true;
    api.searchDescriptions(asked.split(" ")).then(
      (raw) => {
        if (!live) return;
        const hits: DescriptionHits = new Map();
        for (const [term, urls] of Object.entries(raw)) hits.set(term, new Set(urls));
        described = { key: asked, hits };
      },
      () => {
        // The rows' own text still answers; the index is a bonus.
        if (live) described = null;
      },
    );
    return () => {
      live = false;
    };
  });

  return {
    get hits() {
      return described?.key === key ? described.hits : undefined;
    },
  };
}
