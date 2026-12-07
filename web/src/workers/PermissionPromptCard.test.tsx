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

test("each waiting worker has its own card that opens its own terminal, and an unnamed tool says so", () => {
  const onOpenWorker = vi.fn();
  render(<PermissionPromptCard workers={[wren, lark]} onOpenWorker={onOpenWorker} />);
  expect(screen.getAllByRole("region")).toHaveLength(2);
  expect(screen.getByText(/Its engine did not name the tool\./)).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Open Lark" }));
  expect(onOpenWorker).toHaveBeenCalledWith("w-2");
});
