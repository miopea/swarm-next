import { readSettingsSection } from "../settings/settingsNavigation";

export const SURFACE_STORAGE_KEY = "swarm-next.surface.v1";

export type Surface = "decisions" | "queues" | "tasks" | "workers" | "apiary" | "notices" | "settings";

const SURFACES: readonly string[] = ["decisions", "queues", "tasks", "workers", "apiary", "notices", "settings"];

export function isSurface(value: unknown): value is Surface {
  return typeof value === "string" && SURFACES.includes(value);
}

/**
 * Whether something asked for a specific surface, as opposed to this tab simply
 * being where it was.
 *
 * Links and hand-offs win over the opening preference. A valid remembered page
 * also wins on reload/history restoration, but not on a fresh navigation: an
 * installed PWA can reuse sessionStorage across launches. Capture this before
 * the initial render persists its fallback page.
 */
export function surfaceWasRequested(search: string = window.location.search): boolean {
  try {
    const parameters = new URLSearchParams(search);
    if (Boolean(readSettingsSection()) || parameters.has("jira") || parameters.has("surface")) return true;
    const navigation = window.performance.getEntriesByType?.("navigation")[0] as PerformanceNavigationTiming | undefined;
    return (navigation?.type === "reload" || navigation?.type === "back_forward")
      && isSurface(window.sessionStorage.getItem(SURFACE_STORAGE_KEY));
  } catch {
    return false;
  }
}

/**
 * The surface to render before the configured opening screen has been fetched.
 *
 * Deliberately still reads the remembered surface: showing where you were and
 * then correcting to the configured screen is less jarring than a flash of the
 * board on every load.
 */
export function readSavedSurface(search: string = window.location.search): Surface {
  try {
    if (readSettingsSection()) return "settings";
    const linked = new URLSearchParams(search).get("surface");
    if (isSurface(linked)) return linked;
    const saved = window.sessionStorage.getItem(SURFACE_STORAGE_KEY);
    return isSurface(saved) && saved !== "tasks" ? saved : "tasks";
  } catch {
    return "tasks";
  }
}

export function saveSurface(surface: Surface) {
  try {
    window.sessionStorage.setItem(SURFACE_STORAGE_KEY, surface);
    // A launch link must not keep sending this tab back to its original page
    // after the operator has navigated elsewhere and an update reloads it.
    const current = new URL(window.location.href);
    if (current.searchParams.has("surface") && current.searchParams.get("detached") !== "1") {
      current.searchParams.set("surface", surface);
      window.history.replaceState(window.history.state, "", current.toString());
    }
  } catch {
    /* Surface persistence is a non-critical convenience. */
  }
}

/** The card a tapped notification asked for (ADR 0360). */
export function readLinkedDecision(search: string = window.location.search): string | undefined {
  return new URLSearchParams(search).get("decision") || undefined;
}

/** Takes that card out of the address, so a later reload does not open it again. */
export function forgetLinkedDecision() {
  const current = new URL(window.location.href);
  if (!current.searchParams.has("decision")) return;
  current.searchParams.delete("decision");
  window.history.replaceState(window.history.state, "", current.toString());
}
