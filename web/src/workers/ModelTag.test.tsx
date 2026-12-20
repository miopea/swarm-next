import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";

import ModelTag, { costlyModelLabel } from "./ModelTag";

afterEach(cleanup);

test("a Fable model reads as its family and version, and no other model reads at all", () => {
  expect(costlyModelLabel("claude-fable-5-2")).toBe("Fable 5.2");
  expect(costlyModelLabel("claude-fable-5")).toBe("Fable 5");
  // A dated id names the same model.
  expect(costlyModelLabel("claude-fable-5-2-20261201")).toBe("Fable 5.2");
  expect(costlyModelLabel("claude-fable")).toBe("Fable");
  // The everyday model and the cheaper ones say nothing.
  expect(costlyModelLabel("claude-opus-5-5")).toBeUndefined();
  expect(costlyModelLabel("claude-sonnet-5-5")).toBeUndefined();
  expect(costlyModelLabel("claude-haiku-5-5")).toBeUndefined();
  expect(costlyModelLabel("<synthetic>")).toBeUndefined();
  expect(costlyModelLabel(undefined)).toBeUndefined();
});

test("the tag is the model in brackets, with why it is there, or nothing", () => {
  const { container } = render(<ModelTag model="claude-opus-5-5" />);
  expect(container).toBeEmptyDOMElement();
  cleanup();

  render(<ModelTag model="claude-fable-5-2" />);
  const tag = screen.getByText("(Fable 5.2)");
  expect(tag).toHaveClass("worker-model");
  expect(tag.getAttribute("title")).toContain("latest reply came from Fable 5.2");
});
