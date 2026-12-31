import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";

import HeaderMenu from "./HeaderMenu";

afterEach(cleanup);

const menu = (redraw = vi.fn(), theme = vi.fn()) => render(<HeaderMenu entries={[
  { label: "Garden", items: [{ label: "Tasks", run: vi.fn() }, null, { label: "Redraw terminal", run: redraw }] },
  { label: "Settings", items: [{ label: "Your Hive", run: vi.fn() }] },
  null,
  { label: "Dark theme", run: theme },
]} />);

test("the tools are behind one button, and choosing one closes the menu", () => {
  const theme = vi.fn();
  menu(undefined, theme);
  const button = screen.getByRole("button", { name: "Menu" });
  expect(screen.queryByRole("menuitem")).not.toBeInTheDocument();

  fireEvent.click(button);
  expect(button).toHaveAttribute("aria-expanded", "true");
  fireEvent.click(screen.getByRole("menuitem", { name: "Dark theme" }));
  expect(theme).toHaveBeenCalledTimes(1);
  expect(screen.queryByRole("menu")).not.toBeInTheDocument();
});

test("a second press closes it, and a terminal scrolling behind it does not", () => {
  menu();
  const button = screen.getByRole("button", { name: "Menu" });
  fireEvent.click(button);
  fireEvent.scroll(window);
  expect(screen.getByRole("menu")).toBeInTheDocument();

  fireEvent.pointerDown(button);
  fireEvent.click(button);
  expect(screen.queryByRole("menu")).not.toBeInTheDocument();
});

test("pointing at an entry opens its side menu, and a press keeps it open", () => {
  const redraw = vi.fn();
  menu(redraw);
  fireEvent.click(screen.getByRole("button", { name: "Menu" }));
  const garden = screen.getByRole("menuitem", { name: "Garden" });
  fireEvent.mouseEnter(garden);
  // A mouse always points before it presses, so the press must not close it.
  fireEvent.click(garden);
  expect(garden).toHaveAttribute("aria-expanded", "true");

  // One side menu at a time.
  fireEvent.mouseEnter(screen.getByRole("menuitem", { name: "Settings" }));
  expect(screen.queryByRole("menu", { name: "Garden" })).not.toBeInTheDocument();
  fireEvent.mouseEnter(screen.getByRole("menuitem", { name: "Garden" }));
  fireEvent.click(within(screen.getByRole("menu", { name: "Garden" })).getByRole("menuitem", { name: "Redraw terminal" }));
  expect(redraw).toHaveBeenCalledTimes(1);
  expect(screen.queryByRole("menu")).not.toBeInTheDocument();
});

test("the keyboard goes into a side menu, stays in it, and comes back out", () => {
  menu();
  fireEvent.click(screen.getByRole("button", { name: "Menu" }));
  const garden = screen.getByRole("menuitem", { name: "Garden" });
  expect(garden).toHaveFocus();
  fireEvent.keyDown(garden, { key: "ArrowRight" });
  const tasks = screen.getByRole("menuitem", { name: "Tasks" });
  expect(tasks).toHaveFocus();
  fireEvent.keyDown(tasks, { key: "ArrowDown" });
  const redraw = screen.getByRole("menuitem", { name: "Redraw terminal" });
  expect(redraw).toHaveFocus();
  // Round to its own first item, not on into the menu beside it.
  fireEvent.keyDown(redraw, { key: "ArrowDown" });
  expect(tasks).toHaveFocus();
  fireEvent.keyDown(tasks, { key: "ArrowLeft" });
  expect(garden).toHaveFocus();
  expect(screen.queryByRole("menu", { name: "Garden" })).not.toBeInTheDocument();
});
