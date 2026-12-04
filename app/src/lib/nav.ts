import { Bookmark, Briefcase, CalendarDays, FileText, Home, Settings } from "./icons";

/**
 * Where you can go. The top bar (md: and up) and the phone's tab bar render the
 * same five destinations, so a view is never reachable on one size and not the
 * other. Settings is a tool you reach for and come back from, not a place you
 * spend time: an icon in the top bar, and a button in the phone's page header.
 *
 * `match` decides which entry is lit: a sub-route such as /resume/tailor lights
 * its parent rather than nothing.
 */
export const NAV = [
  { href: "/", label: "Home", icon: Home, match: (p: string) => p === "/" },
  { href: "/internships", label: "Roles", icon: Briefcase, match: (p: string) => p.startsWith("/internships") },
  { href: "/events", label: "Events", icon: CalendarDays, match: (p: string) => p.startsWith("/events") },
  { href: "/saved", label: "Saved", icon: Bookmark, match: (p: string) => p.startsWith("/saved") },
  { href: "/resume", label: "Résumé", icon: FileText, match: (p: string) => p.startsWith("/resume") },
] as const;

export const SETTINGS = { href: "/settings", label: "Settings", icon: Settings } as const;
