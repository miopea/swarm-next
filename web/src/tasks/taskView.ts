import { useCallback, useEffect, useState } from "react";

import type { TaskPriority } from "../api";
import { OPEN_PARTS } from "./openParts";
import { TASK_TABS, type TaskBoardQuery, type TaskBoardSort, type TaskBoardSource, type TaskTab } from "./taskBoardModel";

/**
 * What the Tasks page shows: its tab, order, filters and the one card open.
 * Kept in the address, so a reload or a shared link shows the same view
 * (ADR 0211).
 */
export type TaskView = TaskBoardQuery & {
  /** The task whose full card is open, or null. */
  open: string | null;
};

export const DEFAULT_TASK_VIEW: TaskView = {
  tab: "ready",
  text: "",
  source: "all",
  sort: "default",
  project: "all",
  worker: "all",
  repository: "all",
  priority: "all",
  recent: false,
  shared: false,
  waitingOnYou: false,
  part: "all",
  open: null,
};

/** The filters, which a reset clears; the tab, order and open card stay. */
export const TASK_VIEW_FILTERS = ["text", "source", "project", "worker", "repository", "priority", "recent", "shared", "waitingOnYou", "part"] as const;

/** Whether any filter is on, the search included. */
export function isFiltered(view: TaskView): boolean {
  return TASK_VIEW_FILTERS.some((key) => view[key] !== DEFAULT_TASK_VIEW[key]);
}

/** The change that turns every filter off. */
export const CLEARED_FILTERS: Partial<TaskView> = Object.fromEntries(TASK_VIEW_FILTERS.map((key) => [key, DEFAULT_TASK_VIEW[key]]));

const SORTS: readonly TaskBoardSort[] = ["default", "queue", "newest", "oldest", "in_state", "returns", "updated", "priority", "worker", "project"];
const SOURCES: readonly TaskBoardSource[] = ["all", "jira", "email", "local"];
const PRIORITIES: readonly (TaskPriority | "all")[] = ["all", "urgent", "high", "normal", "low"];

/** The address parameter each part of the view is kept under. */
const PARAMETERS: Record<keyof TaskView, string> = {
  tab: "tab",
  text: "q",
  source: "source",
  sort: "sort",
  project: "project",
  worker: "worker",
  repository: "repo",
  priority: "priority",
  recent: "new",
  shared: "shared",
  waitingOnYou: "you",
  part: "part",
  open: "task",
};

function oneOf<T extends string>(value: string | null, allowed: readonly T[], fallback: T): T {
  return allowed.find((candidate) => candidate === value) ?? fallback;
}

/** The view an address asks for. Anything it does not name, or names wrongly, is the default. */
export function readTaskView(search: string): TaskView {
  const parameters = new URLSearchParams(search);
  const text = (key: keyof TaskView, fallback: string) => parameters.get(PARAMETERS[key])?.slice(0, 500) || fallback;
  const flag = (key: keyof TaskView) => parameters.get(PARAMETERS[key]) === "1";
  return {
    tab: oneOf(parameters.get(PARAMETERS.tab), TASK_TABS.map((tab) => tab.id), DEFAULT_TASK_VIEW.tab),
    text: text("text", ""),
    source: oneOf(parameters.get(PARAMETERS.source), SOURCES, "all"),
    sort: oneOf(parameters.get(PARAMETERS.sort), SORTS, "default"),
    project: text("project", "all"),
    worker: text("worker", "all"),
    repository: text("repository", "all"),
    priority: oneOf(parameters.get(PARAMETERS.priority), PRIORITIES, "all"),
    recent: flag("recent"),
    shared: flag("shared"),
    waitingOnYou: flag("waitingOnYou"),
    part: oneOf(parameters.get(PARAMETERS.part), ["all", ...OPEN_PARTS.map((part) => part.id)], "all"),
    open: parameters.get(PARAMETERS.open) || null,
  };
}

/**
 * The address with this view in it. Defaults are left out, so a plain board
 * keeps a plain address, and every other parameter is kept as it was.
 */
export function withTaskView(href: string, view: TaskView): string {
  const url = new URL(href);
  for (const key of Object.keys(PARAMETERS) as (keyof TaskView)[]) {
    const value = view[key];
    const name = PARAMETERS[key];
    if (value === DEFAULT_TASK_VIEW[key] || value === null || value === false) url.searchParams.delete(name);
    else url.searchParams.set(name, value === true ? "1" : value);
  }
  return url.toString();
}

/**
 * The view, read from the address once and written back to it on every
 * change, replacing the history entry so Back leaves the page rather than
 * stepping through filters.
 */
export function useTaskView(): readonly [TaskView, (change: Partial<TaskView>) => void] {
  const [view, setView] = useState<TaskView>(() => readTaskView(window.location.search));
  useEffect(() => {
    try {
      const next = withTaskView(window.location.href, view);
      if (next !== window.location.href) window.history.replaceState(window.history.state, "", next);
    } catch {
      /* Keeping the view in the address is a convenience; the board works without it. */
    }
  }, [view]);
  const change = useCallback((patch: Partial<TaskView>) => setView((current) => ({ ...current, ...patch })), []);
  return [view, change] as const;
}
