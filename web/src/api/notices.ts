import { authenticatedFetch } from "./request";

/** A read-later notice a worker posted (ADR 0209). Nothing waits on it. */
export type Notice = {
  id: string;
  title: string;
  body: string;
  task_id: string | null;
  // Null when the task or worker no longer exists.
  task_title: string | null;
  posted_by: string;
  posted_by_name: string | null;
  posted_at: number;
  read_at: number | null;
  // Set when something broke and was not undone (ADR 0345).
  problem: "open" | "over" | null;
};
export type NoticeList = {
  notices: Notice[];
  unread_count: number;
  retained_count: number;
  max_retained: number;
  retention_days: number;
};

export async function fetchNotices(token: string, signal: AbortSignal): Promise<NoticeList> {
  const response = await authenticatedFetch(token, "/api/v1/notices?limit=100", { signal });
  return response.json() as Promise<NoticeList>;
}

export async function markNoticeRead(token: string, id: string): Promise<void> {
  await authenticatedFetch(token, `/api/v1/notices/${encodeURIComponent(id)}/read`, { method: "POST" });
}
