import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";

import NightSky from "./NightSky";

afterEach(cleanup);

test("the moon ends a Night Watch turned on by hand", () => {
  const end = vi.fn();
  render(<NightSky onEnd={end} />);
  fireEvent.click(screen.getByRole("button", { name: "End Night Watch" }));
  expect(end).toHaveBeenCalledTimes(1);
});

test("on a scheduled night the moon is not a button", () => {
  render(<NightSky />);
  expect(screen.queryByRole("button")).not.toBeInTheDocument();
});
