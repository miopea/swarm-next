import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";

import type { Worker } from "../api";
import WorkerRosterItem from "./WorkerRosterItem";

const queen: Worker = {
  id: "queen", hive_id: "hive-1", name: "Queen", role: "queen", provider: "claude_code", workspace: "/workspace/queen",
  autostart: true,
  board_read: false,
  system_access: "none", position: 0, active_session_id: "queen-session", running: true, attention_state: "buzzing", created_at: 1, updated_at: 1,
};

afterEach(cleanup);

test("right click opens the same accessible action menu and protects Queen", () => {
  const onOpen = vi.fn();
  render(<WorkerRosterItem worker={queen} selected detail="Always active" busy={false} onOpen={onOpen} onStart={vi.fn()} onStop={vi.fn()} />);

  fireEvent.contextMenu(screen.getByRole("button", { name: /Queen Buzzing.*Always active/ }));

  expect(screen.getByRole("menu", { name: "Queen actions" })).toBeInTheDocument();
  expect(screen.getByText("Queen is always active")).toBeInTheDocument();
  expect(screen.queryByRole("menuitem", { name: "Put worker to sleep" })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("menuitem", { name: "Open worker" }));
  expect(onOpen).toHaveBeenCalledOnce();
});

test("a running worker exposes stop through its visible menu", () => {
  const onStop = vi.fn();
  render(<WorkerRosterItem worker={{ ...queen, id: "worker", name: "Daisy", role: "worker" }} selected={false} detail="Running" busy={false} onOpen={vi.fn()} onStart={vi.fn()} onStop={onStop} />);

  fireEvent.click(screen.getByRole("button", { name: "Actions for Daisy" }));
  fireEvent.pointerDown(document.body);
  expect(screen.queryByRole("menu", { name: "Daisy actions" })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Actions for Daisy" }));
  fireEvent.click(screen.getByRole("menuitem", { name: "Put worker to sleep" }));

  expect(onStop).toHaveBeenCalledOnce();
  expect(screen.queryByRole("menu", { name: "Daisy actions" })).not.toBeInTheDocument();
});

test("shows operator engagement as a distinct scannable state", () => {
  render(<WorkerRosterItem worker={{ ...queen, attention_state: "with_operator", engagement_expires_at: Math.floor(Date.now() / 1000) + 300 }} selected detail="Direct steering" busy={false} onOpen={vi.fn()} onStart={vi.fn()} onStop={vi.fn()} />);

  expect(screen.getByText("With you")).toBeInTheDocument();
  expect(screen.getByTitle("With you")).toHaveClass("engaged");
});

test("shows terminal state separately from assigned work state", () => {
  render(<WorkerRosterItem worker={{ ...queen, attention_state: "resting" }} selected detail="Repair the release" workSummary="1 active · 2 ready" busy={false} onOpen={vi.fn()} onStart={vi.fn()} onStop={vi.fn()} />);

  expect(screen.getByText("Resting")).toBeInTheDocument();
  const work = screen.getByText("1 active").parentElement;
  expect(work).toHaveTextContent("1 active · 2 ready");
  expect(work).toHaveAttribute("title", "Open work: 1 active · 2 ready");
});

test("a worker with shells running reads as buzzing, with the count under its name", () => {
  // The whole label in the pill cut the name beside it to "Or…" in the rail.
  render(<WorkerRosterItem worker={{ ...queen, attention_state: "resting", background_work: true, background_shells: 2 }} selected detail="orchard-api" busy={false} onOpen={vi.fn()} onStart={vi.fn()} onStop={vi.fn()} />);

  expect(screen.getByText("Buzzing")).toBeInTheDocument();
  expect(screen.getByText("2 shells running")).toBeInTheDocument();
  expect(screen.queryByText("Resting")).not.toBeInTheDocument();
});

// The operator, 2026-12-28: "Real truth is taking up three lines ... when there
// is room to put things on a singe line." The stylesheet wraps the group.
test("the title, both counts and what still runs sit in one wrapping group", () => {
  render(<WorkerRosterItem worker={{ ...queen, attention_state: "resting", background_work: true, background_shells: 1 }} selected detail="Nothing waiting" workSummary="1 active · 3 waiting" sharedWork={{ ready: 0, waiting: 5, waitingDetail: "5 on a date", repository: "shop" }} busy={false} onOpen={vi.fn()} onStart={vi.fn()} onStop={vi.fn()} />);

  const group = screen.getByText("Nothing waiting").parentElement;
  expect([...group!.children].map((part) => part.textContent)).toEqual(["Nothing waiting", "1 active · 3 waiting", "Shared: 5 waiting", "1 shell running"]);
});

test("shows a durable operator decision as awaiting you", () => {
  render(<WorkerRosterItem worker={{ ...queen, attention_state: "awaiting_operator" }} selected={false} detail="Decision requested" busy={false} onOpen={vi.fn()} onStart={vi.fn()} onStop={vi.fn()} />);

  expect(screen.getByText("Awaiting you")).toBeInTheDocument();
  expect(screen.getByTitle("Awaiting you")).toHaveClass("waiting");
});

test("offers an explicit retry after a worker launch failure", () => {
  const onStart = vi.fn();
  render(<WorkerRosterItem worker={{ ...queen, active_session_id: null, running: false, attention_state: "blocked", runtime_error: "Worker exited again before recovery was stable. Retry when ready." }} selected={false} detail="Worker exited again before recovery was stable. Retry when ready." busy={false} onOpen={vi.fn()} onStart={onStart} onStop={vi.fn()} />);

  expect(screen.getByText("Blocked")).toBeInTheDocument();
  expect(screen.getByText(/Retry when ready/)).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Actions for Queen" }));
  fireEvent.click(screen.getByRole("menuitem", { name: "Retry worker" }));
  expect(onStart).toHaveBeenCalledOnce();
});

test("returns to resting when the operator engagement lease expires", () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date(100_000));
  const { container } = render(<WorkerRosterItem worker={{ ...queen, attention_state: "with_operator", engagement_expires_at: 101 }} selected detail="Direct steering" busy={false} onOpen={vi.fn()} onStart={vi.fn()} onStop={vi.fn()} />);
  const item = within(container);

  expect(item.getByText("With you")).toBeInTheDocument();
  act(() => vi.advanceTimersByTime(1_000));
  expect(item.getByText("Resting")).toBeInTheDocument();
  expect(item.getByTitle("Resting")).toHaveClass("online");
  vi.useRealTimers();
});

test("keeps the row on the three columns its grid defines", () => {
  // The row grid is `34px minmax(0, 1fr) 8px`. A fourth direct child wraps onto
  // an implicit second row and drags the presence dot with it, which is how the
  // unconfirmed-delivery mark first broke the roster layout.
  render(
    <WorkerRosterItem
      worker={{ ...queen, id: "worker", name: "Daisy", role: "worker", unconfirmed_delivery: true }}
      selected={false}
      detail="Running"
      busy={false}
      onOpen={vi.fn()}
      onStart={vi.fn()}
      onStop={vi.fn()}
    />,
  );

  const row = document.querySelector(".worker-button");
  expect(row?.children).toHaveLength(3);
});

test("a worker on a costly model shows it beside its name, and one on the everyday model does not", () => {
  // The operator: "It would be good if workers had the model next to their
  // name when expensive models like Fable so like .. Member Services 2 (Fable 5.2)"
  const card = (reply_model: string) => render(
    <WorkerRosterItem worker={{ ...queen, id: "worker", name: "Member Services 2", role: "worker", reply_model }} selected={false} detail="Running" busy={false} onOpen={vi.fn()} onStart={vi.fn()} onStop={vi.fn()} />,
  );
  card("claude-fable-5-2");
  const name = screen.getByText("Member Services 2");
  expect(name.parentElement).toHaveTextContent(/^Member Services 2\(Fable 5\.2\)$/);
  // Still the row's three columns: the tag rides beside the name.
  expect(document.querySelector(".worker-button")?.children).toHaveLength(3);
  cleanup();

  card("claude-opus-5-5");
  expect(screen.getByText("Member Services 2").parentElement).toHaveTextContent(/^Member Services 2$/);
  expect(document.querySelector(".worker-model")).toBeNull();
});

test("marks a worker whose briefing Swarm could not confirm", () => {
  render(
    <WorkerRosterItem
      worker={{ ...queen, id: "worker", name: "Daisy", role: "worker", unconfirmed_delivery: true }}
      selected={false}
      detail="Running"
      busy={false}
      onOpen={vi.fn()}
      onStart={vi.fn()}
      onStop={vi.fn()}
    />,
  );

  expect(
    screen.getByRole("img", { name: "Swarm could not confirm this worker received its briefing" }),
  ).toBeInTheDocument();
});

test("stays quiet when the briefing was confirmed", () => {
  render(
    <WorkerRosterItem
      worker={{ ...queen, id: "worker", name: "Daisy", role: "worker" }}
      selected={false}
      detail="Running"
      busy={false}
      onOpen={vi.fn()}
      onStart={vi.fn()}
      onStop={vi.fn()}
    />,
  );

  expect(screen.queryByRole("img", { name: /could not confirm/ })).not.toBeInTheDocument();
});

/**
 * The shell is offered on the worker, but it is not a worker ACTION.
 *
 * Opening one must not wake, stop, or otherwise touch the worker — it borrows
 * the workspace path and nothing else. Asserting the other handlers stay
 * untouched is the real content here; that a click calls its own callback is
 * the trivial half.
 */
test("a shell can be opened from a worker without touching that worker", () => {
  const onOpenShell = vi.fn();
  const onStart = vi.fn();
  const onStop = vi.fn();
  render(
    <WorkerRosterItem
      worker={{ ...queen, id: "worker", name: "Daisy", role: "worker" }}
      selected={false}
      detail="Running"
      busy={false}
      onOpen={vi.fn()}
      onStart={onStart}
      onStop={onStop}
      onOpenShell={onOpenShell}
    />,
  );

  fireEvent.click(screen.getByRole("button", { name: "Actions for Daisy" }));
  fireEvent.click(screen.getByRole("menuitem", { name: "Open a shell here" }));

  expect(onOpenShell).toHaveBeenCalledTimes(1);
  expect(onStart).not.toHaveBeenCalled();
  expect(onStop).not.toHaveBeenCalled();
});

/** A caller with nowhere to put a terminal is not offered one. */
test("no shell entry appears when the caller cannot show one", () => {
  render(<WorkerRosterItem worker={{ ...queen, id: "worker", name: "Daisy", role: "worker" }} selected={false} detail="Running" busy={false} onOpen={vi.fn()} onStart={vi.fn()} onStop={vi.fn()} />);

  fireEvent.click(screen.getByRole("button", { name: "Actions for Daisy" }));

  expect(screen.queryByRole("menuitem", { name: "Open a shell here" })).toBeNull();
});

/**
 * A temporary worker offers Adopt and Release; a permanent one offers neither.
 *
 * The operator chose "Adopt into the Hive" or "Release" as the only two ways a
 * temporary worker ends — nothing auto-dismisses. Release rather than Kill
 * because its board writes survive it either way, and a name that implies
 * erasure would be wrong about what happens.
 */
test("a temporary worker can be adopted or released", () => {
  const onAdopt = vi.fn();
  const onRelease = vi.fn();
  render(
    <WorkerRosterItem
      worker={{ ...queen, id: "temp", name: "Daisy · Codex", role: "worker", provider: "codex", ephemeral: true }}
      selected={false}
      detail="Temporary"
      busy={false}
      onOpen={vi.fn()}
      onStart={vi.fn()}
      onStop={vi.fn()}
      onAdopt={onAdopt}
      onRelease={onRelease}
      onSpawnTemporary={vi.fn()}
    />,
  );

  fireEvent.click(screen.getByRole("button", { name: "Actions for Daisy · Codex" }));
  expect(screen.getByRole("menuitem", { name: "Adopt into the Hive" })).toBeTruthy();
  fireEvent.click(screen.getByRole("menuitem", { name: "Release" }));

  expect(onRelease).toHaveBeenCalledTimes(1);
  expect(onAdopt).not.toHaveBeenCalled();
});

/** A permanent worker is offered the other providers, not its own. */
test("a permanent worker is offered providers other than the one it runs", () => {
  const onSpawnTemporary = vi.fn();
  render(
    <WorkerRosterItem
      worker={{ ...queen, id: "worker", name: "Daisy", role: "worker", provider: "claude_code" }}
      selected={false}
      detail="Running"
      busy={false}
      onOpen={vi.fn()}
      onStart={vi.fn()}
      onStop={vi.fn()}
      onSpawnTemporary={onSpawnTemporary}
      onAdopt={vi.fn()}
      onRelease={vi.fn()}
    />,
  );

  fireEvent.click(screen.getByRole("button", { name: "Actions for Daisy" }));

  // Its own provider is not offered: spawning a Claude sibling beside a Claude
  // worker is a second session, which is the thing this deliberately is not.
  expect(screen.queryByRole("menuitem", { name: /Try this with Claude/ })).toBeNull();
  fireEvent.click(screen.getByRole("menuitem", { name: /Try this with Codex/ }));
  expect(onSpawnTemporary).toHaveBeenCalledWith("codex");

  // And a permanent worker is never offered Adopt or Release.
  expect(screen.queryByRole("menuitem", { name: "Adopt into the Hive" })).toBeNull();
  expect(screen.queryByRole("menuitem", { name: "Release" })).toBeNull();
});

test("a worker that shares a repository shows its shared Ready number and opens the list", () => {
  const onOpenReady = vi.fn();
  const daisy: Worker = { ...queen, id: "worker", name: "Daisy", role: "worker", running: false, active_session_id: null, attention_state: "sleeping" };
  render(<WorkerRosterItem worker={daisy} selected={false} detail="Sleeping" workSummary="9 waiting · 2 ready" workDetail="Open work: 9 waiting · 2 ready. 9 waiting: 9 on another task." sharedWork={{ ready: 70, waiting: 7, waitingDetail: "5 on another task · 2 not yet routed", repository: "shop" }} busy={false} onOpen={vi.fn()} onStart={vi.fn()} onStop={vi.fn()} onOpenReady={onOpenReady} />);

  // Beside its own count, which keeps the work it has started.
  const own = screen.getByText("9 waiting").parentElement;
  expect(own).toHaveTextContent("9 waiting · 2 ready");
  expect(own).toHaveAttribute("title", expect.stringContaining("9 on another task"));
  // Each part stays whole, so a narrow rail wraps between them and never hides one.
  expect(screen.getByText("2 ready").tagName).toBe("SPAN");
  // The shared line says whose, in the same words (2026-12-13).
  expect(screen.getByText("70 ready").parentElement).toHaveTextContent("Shared: 70 ready · 7 waiting");
  expect(screen.getByText("70 ready")).toHaveAttribute("title", expect.stringContaining("every worker of shop"));
  expect(screen.getByText("7 waiting")).toHaveAttribute("title", expect.stringContaining("5 on another task · 2 not yet routed"));
  expect(screen.queryByText(/no worker$/)).not.toBeInTheDocument();
  // Without the operator's switch, nothing says it is kept out (ADR 0330).
  expect(screen.queryByText("Kept out of shared work")).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Actions for Daisy" }));
  fireEvent.click(screen.getByRole("menuitem", { name: "Show its Ready tasks" }));
  expect(onOpenReady).toHaveBeenCalledOnce();
});

// The operator, Dec 20: "I turned off shared work for P3, but the worker shows
// this. It should be clear it isn't taking shared work."
test("a worker kept out of shared work says so in place of the shared counts", () => {
  const daisy: Worker = { ...queen, id: "worker", name: "Daisy", role: "worker", running: true, no_shared_work: true };
  render(<WorkerRosterItem worker={daisy} selected={false} detail="Resting" workSummary="1 active · 3 ready" sharedWork={{ ready: 0, waiting: 8, waitingDetail: "8 on a date", repository: "shop" }} busy={false} onOpen={vi.fn()} onStart={vi.fn()} onStop={vi.fn()} />);

  const line = screen.getByText("Kept out of shared work").parentElement;
  expect(line).toHaveAttribute("title", expect.stringContaining("Swarm hands it no shared task"));
  expect(line).toHaveAttribute("title", expect.stringContaining("The shared work of shop, 8 waiting, goes to its other workers."));
  expect(screen.queryByText(/Shared:/)).not.toBeInTheDocument();
  expect(screen.queryByText("8 waiting")).not.toBeInTheDocument();
  // Its own work is counted as before.
  expect(screen.getByText("3 ready")).toBeInTheDocument();
});

test("a worker with no shared Ready work has no such line", () => {
  render(<WorkerRosterItem worker={queen} selected detail="Always active" busy={false} onOpen={vi.fn()} onStart={vi.fn()} onStop={vi.fn()} />);
  expect(screen.queryByText(/Shared:/)).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Actions for Queen" }));
  expect(screen.queryByRole("menuitem", { name: "Show its Ready tasks" })).not.toBeInTheDocument();
});
