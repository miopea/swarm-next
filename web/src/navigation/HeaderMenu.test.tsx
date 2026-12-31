import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";

import HeaderMenu from "./HeaderMenu";

afterEach(cleanup);

test("the tools are behind one button, and choosing one closes the menu", () => {
  const redraw = vi.fn();
  render(<HeaderMenu groups={[{ label: "Garden", items: [{ label: "Redraw terminal", run: redraw }] }, { label: "Swarm", items: [{ label: "Report a problem", run: vi.fn() }] }]} />);
  const button = screen.getByRole("button", { name: "Menu" });
  expect(screen.queryByRole("menuitem")).not.toBeInTheDocument();

  fireEvent.click(button);
  expect(button).toHaveAttribute("aria-expanded", "true");
  // Under the worker it acts on, not in one long list.
  fireEvent.click(within(screen.getByRole("group", { name: "Garden" })).getByRole("menuitem", { name: "Redraw terminal" }));
  expect(redraw).toHaveBeenCalledTimes(1);
  expect(screen.queryByRole("menu")).not.toBeInTheDocument();
});

test("a second press closes it, and a terminal scrolling behind it does not", () => {
  render(<HeaderMenu groups={[{ label: "Garden", items: [{ label: "Redraw terminal", run: vi.fn() }] }]} />);
  const button = screen.getByRole("button", { name: "Menu" });
  fireEvent.click(button);
  fireEvent.scroll(window);
  expect(screen.getByRole("menu")).toBeInTheDocument();

  fireEvent.pointerDown(button);
  fireEvent.click(button);
  expect(screen.queryByRole("menu")).not.toBeInTheDocument();
});
