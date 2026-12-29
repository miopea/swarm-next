import { expect, test } from "vitest";
import { cutToWords, noticeBlocks, noticeGist, noticeSections, splitLabel } from "./noticeText";

test("headings, bullets and numbers become structure, and no words are lost", () => {
  const body = "Intro line.\nIts second line.\n\n## Releases held\n\n- One\n- Two\n  goes on\n\n…and 3 more.\n\nWhat failed:\n- A run\n\nCHOICES I MADE\n1. First\n2. Second\nA line after.";
  expect(noticeBlocks(body)).toEqual([
    { kind: "paragraph", text: "Intro line.\nIts second line." },
    { kind: "heading", text: "Releases held" },
    { kind: "list", ordered: false, items: [{ text: "One", value: 1 }, { text: "Two goes on", value: 2 }] },
    { kind: "paragraph", text: "…and 3 more." },
    { kind: "heading", text: "What failed" },
    { kind: "list", ordered: false, items: [{ text: "A run", value: 1 }] },
    { kind: "heading", text: "CHOICES I MADE" },
    { kind: "list", ordered: true, items: [{ text: "First", value: 1 }, { text: "Second", value: 2 }] },
    { kind: "paragraph", text: "A line after." },
  ]);
});

test("a short line of its own right above a list names it", () => {
  expect(noticeBlocks("LIVE SINCE DEC 24, by your answers\n- One")[0]).toEqual({ kind: "heading", text: "LIVE SINCE DEC 24, by your answers" });
  expect(noticeBlocks("This is a sentence.\n- One")[0].kind).toBe("paragraph");
  expect(noticeBlocks("Text that runs\non to here\n- One")[0]).toEqual({ kind: "paragraph", text: "Text that runs\non to here" });
});

test("ordinary short lines and numbered sections apart keep their form", () => {
  expect(noticeBlocks("Two values flagged.\nOK.")).toEqual([{ kind: "paragraph", text: "Two values flagged.\nOK." }]);
  expect(noticeBlocks("1. One\nText.\n\n2. Two").filter(block => block.kind === "list")).toEqual([
    { kind: "list", ordered: true, items: [{ text: "One", value: 1 }] },
    { kind: "list", ordered: true, items: [{ text: "Two", value: 2 }] },
  ]);
});

test("a closed notice shows its sections, or its first sentence without Swarm's label", () => {
  expect(noticeGist("## Releases held\n\n- One\n\n## What failed\n\n- A run")).toBe("Releases held · What failed");
  expect(noticeGist("What broke, in the worker's words: checkout answers 500. It began at noon.")).toBe("checkout answers 500.");
  expect(splitLabel("What broke: nothing")).toEqual({ rest: "What broke: nothing" });
});

test("a notice's parts sit under their headings, and long text is cut at a word", () => {
  const { intro, sections } = noticeSections(noticeBlocks("Read this.\n\n## One\n\n- a\n\n## Two"));
  expect(intro).toEqual([{ kind: "paragraph", text: "Read this." }]);
  expect(sections.map(section => [section.heading, section.blocks.length])).toEqual([["One", 1], ["Two", 0]]);
  expect(cutToWords("a few words here", 12)).toBe("a few words…");
  expect(cutToWords("a few words here", 14)).toBe("a few words here");
});
