import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import type { NoticeList } from "../api/notices";
import NoticesPage from "./NoticesPage";

afterEach(cleanup);

function list(): NoticeList {
  return {
    retention_days: 90, max_retained: 1000, retained_count: 2, unread_count: 1,
    notices: [
      { id: "n1", title: "Proofing digest", body: "Two values flagged.\nEverything else ships as written.",
        task_id: "t1", task_title: "Proof the German strings", posted_by: "w1", posted_by_name: "Platform",
        posted_at: 1_796_600_000, read_at: null, problem: null },
      { id: "n2", title: "Heads-up", body: "Nothing to do.", task_id: null, task_title: null,
        posted_by: "w2", posted_by_name: null, posted_at: 1_796_500_000, read_at: 1_796_550_000, problem: null },
    ],
  };
}

function page(overrides: Partial<Parameters<typeof NoticesPage>[0]> = {}) {
  const props = { list: list(), unavailable: false, onMarkRead: vi.fn(async () => undefined), onOpenTask: vi.fn(), onRefresh: vi.fn(), ...overrides };
  render(<NoticesPage {...props} />);
  return props;
}

test("an unread notice says so in words, keeps its line breaks, and links its task", () => {
  const props = page();
  const [unread, read] = screen.getAllByRole("listitem");
  expect(within(unread).getByRole("heading", { name: "Proofing digest" })).toBeInTheDocument();
  expect(unread).toHaveAttribute("data-unread");
  expect(within(unread).getByText(/Unread ·/)).toBeInTheDocument();
  // Read raw: the default matcher collapses the very line break being checked.
  expect(unread.querySelector(".notice-body")?.textContent).toBe("Two values flagged.\nEverything else ships as written.");
  fireEvent.click(within(unread).getByRole("button", { name: "Proof the German strings" }));
  expect(props.onOpenTask).toHaveBeenCalledWith("t1");
  expect(read).not.toHaveAttribute("data-unread");
  expect(within(read).queryByRole("button", { name: "Mark read" })).not.toBeInTheDocument();
  expect(within(read).getByText(/^Read /)).toBeInTheDocument();
  expect(within(read).getByText(/A worker no longer on the roster/)).toBeInTheDocument();
  expect(screen.getByText(/Nothing waits on them; what needs you is in Needs you/)).toBeInTheDocument();
  expect(screen.getByText("2 shown of 2 kept · up to 1,000 for 90 days.")).toBeInTheDocument();
});

test("a problem says in words whether it is still one", () => {
  const [first, second] = list().notices;
  page({ list: { ...list(), notices: [{ ...first, problem: "open" }, { ...second, problem: "over" }] } });
  const [open, over] = screen.getAllByRole("listitem");
  expect(within(open).getByText(/Problem, not fixed yet ·/)).toBeInTheDocument();
  expect(open).toHaveAttribute("data-problem", "open");
  expect(within(over).getByText(/Problem, now over ·/)).toBeInTheDocument();
  expect(within(over).queryByText(/not fixed yet/)).not.toBeInTheDocument();
});

test("marking read calls through once, and a failure stays on that notice", async () => {
  const onMarkRead = vi.fn().mockRejectedValueOnce(new Error("offline")).mockResolvedValueOnce(undefined);
  page({ onMarkRead });
  const unread = screen.getAllByRole("listitem")[0];
  fireEvent.click(within(unread).getByRole("button", { name: "Mark read" }));
  expect(await within(unread).findByRole("alert")).toHaveTextContent("Could not mark this read");
  fireEvent.click(within(unread).getByRole("button", { name: "Mark read" }));
  await vi.waitFor(() => expect(within(unread).queryByRole("alert")).not.toBeInTheDocument());
  expect(onMarkRead).toHaveBeenCalledTimes(2);
  expect(onMarkRead).toHaveBeenLastCalledWith("n1");
});

test("an unavailable list is never shown as an empty one", () => {
  page({ list: undefined, unavailable: true });
  expect(screen.getByRole("status")).toHaveTextContent("Notices are unavailable");
  expect(screen.queryByText(/No notices/)).not.toBeInTheDocument();
  cleanup();
  page({ list: { ...list(), notices: [], retained_count: 0, unread_count: 0 } });
  expect(screen.getByText(/No notices\. Workers post here/)).toBeInTheDocument();
});
