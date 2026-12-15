import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";

import WorkerCannotRunCard from "./WorkerCannotRunCard";

afterEach(cleanup);

const worker = (over: Partial<{ id: string; name: string; runtime_error?: string; idle_workspace_fault?: boolean }> = {}) => ({
  id: "worker-1", name: "Queen", ...over,
});

/**
 * ⚠️ THE OPERATOR FOUND A DEAD QUEEN BY NOTICING A CHIP AND ASKING WHAT IT MEANT.
 *
 * When automatic recovery gives up, the worker records a runtime error and stays
 * down. That used to appear only as a Blocked chip on the roster and a WARN in
 * the journal — nothing that reaches someone not already looking. With Queen it
 * means routing, review and dispatch have all stopped.
 */
test("a worker that cannot run says so, and says nobody is retrying it", () => {
  render(
    <WorkerCannotRunCard
      workers={[worker({ runtime_error: "Worker exited again before recovery was stable." })]}
      onOpen={vi.fn()}
    />,
  );

  expect(screen.getByRole("region", { name: "A worker cannot run" })).toBeInTheDocument();
  expect(screen.getByText(/exited again before recovery was stable/)).toBeInTheDocument();
  // The difference between "it will come back" and "it will not" is the whole point.
  expect(screen.getByText(/stay down until you start them/)).toBeInTheDocument();
});

test("a healthy fleet renders nothing at all", () => {
  const { container } = render(
    <WorkerCannotRunCard workers={[worker(), worker({ id: "worker-2", name: "Scout" })]} onOpen={vi.fn()} />,
  );

  expect(container).toBeEmptyDOMElement();
});

/**
 * Two workers the operator stood down on purpose had their checkouts removed,
 * and this card held them as "cannot run" with nothing to clear it but opening
 * them. Nothing needed them to run, so they are not Needs you's.
 */
test("a stood-down worker whose workspace is gone is not listed, and the card stays away", () => {
  const missing = "Workspace /projects/fictional-orchard-2 does not exist, so this worker cannot start.";
  const { container } = render(
    <WorkerCannotRunCard
      workers={[worker({ id: "worker-2", name: "Orchard 2", runtime_error: missing, idle_workspace_fault: true })]}
      onOpen={vi.fn()}
    />,
  );

  expect(container).toBeEmptyDOMElement();
});

test("one whose work waits on it is still listed beside the stood-down one", () => {
  const missing = "Workspace /projects/fictional-orchard-3 does not exist, so this worker cannot start.";
  render(
    <WorkerCannotRunCard
      workers={[
        worker({ id: "worker-2", name: "Orchard 2", runtime_error: missing, idle_workspace_fault: true }),
        worker({ id: "worker-3", name: "Orchard 3", runtime_error: missing }),
      ]}
      onOpen={vi.fn()}
    />,
  );

  expect(screen.getByRole("heading", { name: "A worker cannot run" })).toBeInTheDocument();
  expect(screen.getByText("Orchard 3")).toBeInTheDocument();
  expect(screen.queryByText("Orchard 2")).not.toBeInTheDocument();
});
