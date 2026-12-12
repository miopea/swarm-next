import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";

import PermissionPromptCard, { type PermissionPromptWorker } from "./PermissionPromptCard";

afterEach(cleanup);

const wren: PermissionPromptWorker = { id: "w-1", name: "Wren", permission_prompt: { tool: "Artifact", since: 1_796_600_000 } };
const lark: PermissionPromptWorker = { id: "w-2", name: "Lark", permission_prompt: { tool: null, since: 1_796_600_060 } };

test("no waiting worker shows no card", () => {
  const { container } = render(<PermissionPromptCard workers={[]} onOpenWorker={vi.fn()} />);
  expect(container).toBeEmptyDOMElement();
});

test("a waiting worker is named with the tool it asks about", () => {
  render(<PermissionPromptCard workers={[wren]} onOpenWorker={vi.fn()} />);
  expect(screen.getByRole("region", { name: "Wren is stopped at a permission dialog" })).toBeInTheDocument();
  expect(screen.getByText(/It asks to use Artifact\./)).toBeInTheDocument();
});

test("a dialog Swarm answers itself says when, and one it does not says nothing of it", () => {
  const noAt = 1_796_601_800;
  const ends = { ...wren, permission_prompt: { ...wren.permission_prompt, swarm_answers_no_at: noAt } };
  render(<PermissionPromptCard workers={[ends, lark]} onOpenWorker={vi.fn()} />);
  const clock = new Date(noAt * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  expect(screen.getByRole("region", { name: /^Wren/ })).toHaveTextContent(`If nobody answers by ${clock}, Swarm answers no and Wren goes on without it.`);
  expect(screen.getByRole("region", { name: /^Lark/ })).not.toHaveTextContent("Swarm answers no");
});

test("each waiting worker has its own card that opens its own terminal, and an unnamed tool says so", () => {
  const onOpenWorker = vi.fn();
  render(<PermissionPromptCard workers={[wren, lark]} onOpenWorker={onOpenWorker} />);
  expect(screen.getAllByRole("region")).toHaveLength(2);
  expect(screen.getByText(/Its engine did not name the tool\./)).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Open Lark" }));
  expect(onOpenWorker).toHaveBeenCalledWith("w-2");
});
