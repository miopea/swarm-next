import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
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

const toggle = (item: HTMLElement) => within(item).getByRole("button", { expanded: false });

test("a notice is one line until opened, which marks it read and shows its text and task", async () => {
  const props = page();
  const [unread, read] = screen.getAllByRole("listitem");
  expect(within(unread).getByRole("heading", { name: /Proofing digest/ })).toBeInTheDocument();
  expect(unread).toHaveAttribute("data-unread");
  expect(within(unread).getByText(/Unread ·/)).toBeInTheDocument();
  expect(unread.querySelector(".notice-body")).toBeNull();
  expect(unread).not.toHaveTextContent("Everything else ships");
  fireEvent.click(toggle(unread));
  // Read raw: the default matcher collapses the very line break being checked.
  expect(unread.querySelector(".notice-body")?.textContent).toBe("Two values flagged.\nEverything else ships as written.");
  await vi.waitFor(() => expect(props.onMarkRead).toHaveBeenCalledExactlyOnceWith("n1"));
  fireEvent.click(within(unread).getByRole("button", { name: "Proof the German strings" }));
  expect(props.onOpenTask).toHaveBeenCalledWith("t1");
  expect(read).not.toHaveAttribute("data-unread");
  fireEvent.click(toggle(read));
  expect(props.onMarkRead).toHaveBeenCalledTimes(1);
  expect(within(read).getByText(/A worker no longer on the roster/)).toBeInTheDocument();
  expect(screen.getByText("2 shown of 2 kept · up to 1,000 for 90 days.")).toBeInTheDocument();
});

test("a problem says in words whether it is still one, and opening it does not mark it read", async () => {
  const [first, second] = list().notices;
  const props = page({ list: { ...list(), notices: [{ ...first, problem: "open" }, { ...second, problem: "over" }] } });
  const open = within(screen.getByRole("region", { name: "Not fixed yet" })).getByRole("listitem");
  const over = screen.getAllByRole("listitem")[1];
  expect(within(open).getByText(/Problem, not fixed yet ·/)).toBeInTheDocument();
  expect(open).toHaveAttribute("data-problem", "open");
  expect(within(over).getByText(/Problem, now over ·/)).toBeInTheDocument();
  expect(within(over).queryByText(/not fixed yet/)).not.toBeInTheDocument();
  fireEvent.click(toggle(open));
  expect(props.onMarkRead).not.toHaveBeenCalled();
  fireEvent.click(within(open).getByRole("button", { name: "Mark read" }));
  await vi.waitFor(() => expect(props.onMarkRead).toHaveBeenCalledExactlyOnceWith("n1"));
});

test("a failure to mark read stays on that notice and can be tried again", async () => {
  const onMarkRead = vi.fn().mockRejectedValueOnce(new Error("offline")).mockResolvedValueOnce(undefined);
  page({ onMarkRead });
  const unread = screen.getAllByRole("listitem")[0];
  fireEvent.click(toggle(unread));
  expect(await within(unread).findByRole("alert")).toHaveTextContent("Could not mark this read");
  fireEvent.click(within(unread).getByRole("button", { name: "Mark read" }));
  await vi.waitFor(() => expect(within(unread).queryByRole("alert")).not.toBeInTheDocument());
  expect(onMarkRead).toHaveBeenCalledTimes(2);
  expect(onMarkRead).toHaveBeenLastCalledWith("n1");
});

test("two notices opened together both stay open", async () => {
  const props = page();
  const [one, two] = screen.getAllByRole("listitem").map(toggle);
  act(() => { one.click(); two.click(); });
  expect(screen.getAllByRole("button", { expanded: true })).toHaveLength(2);
  await vi.waitFor(() => expect(props.onMarkRead).toHaveBeenCalledTimes(1));
});

test("a long notice opens as its headings, with its short parts open and long lines cut", () => {
  const long = `The reason starts here ${"and goes on ".repeat(100)}to its end.`;
  const [first] = list().notices;
  page({ list: { ...list(), notices: [{ ...first, body: `## Waiting on you\n\n- Sign it\n\n## Releases held\n\n- ${long}` }] } });
  const item = screen.getAllByRole("listitem")[0];
  fireEvent.click(toggle(item));
  const [waiting, held] = [...item.querySelectorAll("details")];
  expect(waiting.open).toBe(true);
  expect(held.open).toBe(false);
  expect(held).not.toHaveTextContent("to its end.");
  fireEvent.click(within(held).getByText("more"));
  expect(held).toHaveTextContent("to its end.");
});

test("a long list shows its first three items until asked for the rest", () => {
  const [first] = list().notices;
  page({ list: { ...list(), notices: [{ ...first, body: "- a\n- b\n- c\n- d\n- e" }] } });
  const item = screen.getAllByRole("listitem")[0];
  fireEvent.click(toggle(item));
  expect(within(item).getAllByRole("listitem")).toHaveLength(3);
  fireEvent.click(within(item).getByRole("button", { name: "Show 2 more" }));
  expect(within(item).getAllByRole("listitem")).toHaveLength(5);
});

test("notices sit under the day they were posted", () => {
  const now = Math.floor(Date.now() / 1000);
  const [first, second] = list().notices;
  page({ list: { ...list(), notices: [{ ...first, posted_at: now }, second] } });
  expect(within(screen.getByRole("region", { name: "Today" })).getAllByRole("listitem")).toHaveLength(1);
  expect(screen.getAllByRole("region").length).toBeGreaterThan(2);
});

test("an unavailable list is never shown as an empty one", () => {
  page({ list: undefined, unavailable: true });
  expect(screen.getByRole("status")).toHaveTextContent("Notices are unavailable");
  expect(screen.queryByText(/No notices/)).not.toBeInTheDocument();
  cleanup();
  page({ list: { ...list(), notices: [], retained_count: 0, unread_count: 0 } });
  expect(screen.getByText(/No notices\. Workers post here/)).toBeInTheDocument();
});
