import { fireEvent, render, screen } from "@testing-library/react";
import { expect, test, vi } from "vitest";

import OpenWorkLine from "./OpenWorkLine";
import { emptyParts } from "./openParts";

const props = { total: 5, counts: { ...emptyParts(), can_start: 5 }, chosen: "all" as const, onChoose: vi.fn() };

test("checks are a number of their own, outside the open total", () => {
  const onToggleChecks = vi.fn();
  render(<OpenWorkLine {...props} checks={24} checksOpen={false} onToggleChecks={onToggleChecks} />);
  expect(screen.getByText("5 open")).toBeInTheDocument();
  const button = screen.getByRole("button", { name: "24 checks kept with finished work" });
  expect(button).toHaveAttribute("aria-expanded", "false");
  fireEvent.click(button);
  expect(onToggleChecks).toHaveBeenCalledOnce();
});

test("no open work still says what checks are left, and neither says nothing", () => {
  const nothing = { ...props, total: 0, counts: emptyParts() };
  const { container, rerender } = render(<OpenWorkLine {...nothing} checks={1} checksOpen={false} onToggleChecks={vi.fn()} />);
  expect(screen.getByRole("button", { name: "1 check kept with finished work" })).toBeInTheDocument();
  rerender(<OpenWorkLine {...nothing} checks={0} checksOpen={false} onToggleChecks={vi.fn()} />);
  expect(container).toBeEmptyDOMElement();
});
