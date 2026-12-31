// Vitest runs this file in Node even though the web TypeScript project does not
// otherwise expose Node types.
// @ts-expect-error Node's test-only filesystem module is intentionally untyped here.
import { readFileSync } from "node:fs";
import { describe, expect, test } from "vitest";

import type { TaskState } from "./api";

declare const process: { cwd(): string };

const stylesheet = readFileSync(`${process.cwd()}/src/styles.css`, "utf8");

test("every task state gives its card a state colour", () => {
  // A Record, so a new state fails to compile here until it has a colour.
  const states: Record<TaskState, true> = {
    draft: true, ready: true, active: true, blocked: true, review: true,
    awaiting_release: true, completed: true, abandoned: true,
  };
  for (const state of Object.keys(states)) {
    expect(stylesheet, state).toMatch(new RegExp(`\\.state-${state}\\s*\\{\\s*--state:`));
  }
});

/**
 * A task's state label is small uppercase text in its state's colour. The
 * light theme's state colours are tuned for the card edge, and five of them
 * measured under 4.5:1 as text (In progress 2.33). So the label reads its own
 * ink, and this resolves that ink per theme and measures it on every panel the
 * label sits on: a card, a hovered card, and the softer settings ground.
 */
test("every task state label clears 4.5:1 on every panel, in both themes", () => {
  const darkStart = stylesheet.indexOf(':root[data-theme="dark"]');
  const themes = {
    light: stylesheet.slice(0, darkStart),
    dark: stylesheet.slice(darkStart, stylesheet.indexOf("\n}", darkStart)),
  };
  const resolve = (block: string, name: string): string => {
    const value = block.match(new RegExp(`\\n  ${name}:\\s*([^;]+);`))?.[1].trim();
    if (value === undefined) {
      if (block === themes.dark) return resolve(themes.light, name);
      throw new Error(`${name} is not defined`);
    }
    const alias = value.match(/^var\((--[a-z0-9-]+)\)$/)?.[1];
    return alias ? resolve(block, alias) : value;
  };
  const luminance = (hex: string) => {
    const [r, g, b] = [1, 3, 5]
      .map((at) => Number.parseInt(hex.slice(at, at + 2), 16) / 255)
      .map((value) => (value <= 0.03928 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4));
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  const contrast = (a: string, b: string) => {
    const [x, y] = [luminance(a), luminance(b)];
    return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
  };

  expect(stylesheet).toMatch(/\.task-state\s*\{[^}]*color:\s*var\(--state-ink,/);
  const states: Record<TaskState, true> = {
    draft: true, ready: true, active: true, blocked: true, review: true,
    awaiting_release: true, completed: true, abandoned: true,
  };
  const labels = Object.keys(states).map((state) => [state, `\\.state-${state}`]);
  labels.push(["waiting draft", "\\.task-state\\.waiting"]);
  for (const [label, selector] of labels) {
    const ink = stylesheet.match(new RegExp(`\\n${selector}\\s*\\{[^}]*--state-ink:\\s*var\\((--[a-z0-9-]+)\\)`))?.[1];
    expect(ink, `${label} names its label ink`).toBeDefined();
    for (const [theme, block] of Object.entries(themes)) {
      for (const ground of ["--surface", "--surface-raised", "--soft"]) {
        expect(
          contrast(resolve(block, ink ?? ""), resolve(block, ground)),
          `${label} label on ${ground} in the ${theme} theme`,
        ).toBeGreaterThanOrEqual(4.5);
      }
    }
  }
});

/**
 * STATUS LABELS, LINKS AND QUIET TEXT, IN EVERY RULE.
 *
 * Each hue has a colour for borders, icons and fills, and a darker one for
 * text. Over 150 rules drew text in the first kind, down to 2.3:1. So this
 * reads every rule: none may colour text with a faint one, and one that also
 * sets its ground must clear 4.5:1 there.
 */
describe("text colours clear 4.5:1 in both themes", () => {
  const css = stylesheet.replace(/\/\*[\s\S]*?\*\//g, "");
  const darkStart = css.indexOf(':root[data-theme="dark"]');
  const themes = {
    light: css.slice(0, darkStart),
    dark: css.slice(darkStart, css.indexOf("\n}", darkStart)),
  };
  type Theme = keyof typeof themes;
  const channels = (hex: string) => [1, 3, 5].map((at) => Number.parseInt(hex.slice(at, at + 2), 16));
  const resolve = (theme: Theme, name: string): string => {
    // Dark inherits what it does not set, and an alias it inherits still
    // points at dark's own value.
    const written = (block: string) => block.match(new RegExp(`\\n  ${name}:\\s*([^;]+);`))?.[1].trim();
    const value = written(themes[theme]) ?? written(themes.light);
    if (value === undefined) throw new Error(`${name} is not defined`);
    const alias = value.match(/^var\((--[a-z0-9-]+)\)$/)?.[1];
    return alias ? resolve(theme, alias) : value;
  };
  const luminance = (hex: string) => {
    const [r, g, b] = channels(hex)
      .map((value) => value / 255)
      .map((value) => (value <= 0.03928 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4));
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  const contrast = (a: string, b: string) => {
    const [x, y] = [luminance(a), luminance(b)];
    return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
  };
  /** `--wash`: 45% of the accent's soft fill over the panel. */
  const wash = (theme: Theme) => {
    const [soft, panel] = ["--action-soft", "--surface"].map((name) => channels(resolve(theme, name)));
    return `#${soft.map((value, at) => Math.round(0.45 * value + 0.55 * panel[at]).toString(16).padStart(2, "0")).join("")}`;
  };
  const rules = [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map(([, selector, body]) => ({
    selector: selector.trim().replace(/\s+/g, " "),
    ink: body.match(/(?:^|[;\s])color:\s*var\((--[a-z0-9-]+)\)/)?.[1],
    ground: body.match(/(?:^|[;\s])background(?:-color)?:\s*var\((--[a-z0-9-]+)\)/)?.[1],
  }));
  /** A disabled control, glyph buttons and a list bullet: not text. */
  const notText = new Set([
    "button:disabled", ".worker-search-clear", ".worker-menu-trigger", ".worker-shell-close",
    ".task-menu-trigger", ".whats-new-notes li::marker",
  ]);

  test.each(["light", "dark"] as const)("each text colour, on every ground it is used over (%s)", (theme) => {
    const softs: Record<string, string | undefined> = {
      "--good-strong": "--good-soft", "--warn-strong": "--warn-soft", "--bad-strong": "--bad-soft",
      "--blocked-strong": "--blocked-soft", "--muted": "--action-soft", "--action-text": "--action-soft", "--quiet-strong": undefined,
    };
    for (const [ink, soft] of Object.entries(softs)) {
      const grounds = ["--ground", "--surface", "--surface-raised", "--soft", "--rail", ...(soft ? [soft] : [])];
      for (const ground of grounds) {
        expect(contrast(resolve(theme, ink), resolve(theme, ground)), `${ink} on ${ground}`).toBeGreaterThanOrEqual(4.5);
      }
      expect(contrast(resolve(theme, ink), wash(theme)), `${ink} on the honey wash`).toBeGreaterThanOrEqual(4.5);
    }
  });

  test("no rule draws text in a colour made for borders and icons", () => {
    const faint = ["--quiet", "--good", "--bad", "--warn", "--action", "--action-strong", "--blocked"]
      .map((name) => resolve("light", name));
    const drawn = rules.filter(({ selector, ink }) => ink && !notText.has(selector)
      && !ink.startsWith("--state") && faint.includes(resolve("light", ink)));
    expect(drawn.map(({ selector, ink }) => `${selector}: ${ink}`)).toEqual([]);
  });

  test("a rule that sets both its text and its ground is readable", () => {
    const measured = rules.filter(({ selector, ink, ground }) => ink && ground && !notText.has(selector)
      && (["light", "dark"] as const).every((theme) =>
        [ink, ground].every((name) => css.includes(`\n  ${name}:`) && resolve(theme, name).startsWith("#"))));
    expect(measured.length).toBeGreaterThan(50);
    const unreadable = measured.flatMap(({ selector, ink, ground }) => (["light", "dark"] as const)
      .map((theme) => ({ theme, ratio: contrast(resolve(theme, ink ?? ""), resolve(theme, ground ?? "")) }))
      .filter(({ ratio }) => ratio < 4.5)
      .map(({ theme, ratio }) => `${selector} (${theme}): ${ink} on ${ground} ${ratio.toFixed(2)}`));
    expect(unreadable).toEqual([]);
  });
});

test("Apiary management owns scrolling inside the fixed-height workspace", () => {
  const rule = stylesheet.match(/\.apiary-management\s*\{([^}]+)\}/)?.[1];
  expect(rule).toMatch(/flex:\s*1/);
  expect(rule).toMatch(/min-height:\s*0/);
  expect(rule).toMatch(/min-width:\s*0/);
  expect(rule).toMatch(/overflow-y:\s*auto/);
  expect(rule).toMatch(/overscroll-behavior:\s*contain/);
});

test("worker creation notices span the form instead of displacing repository fields", () => {
  const rule = stylesheet.match(/\.configure-worker-form > \.worker-form-notice, \.configure-worker-form > \[role="alert"\]\s*\{([^}]+)\}/)?.[1];
  expect(rule).toMatch(/grid-column:\s*1 \/ -1/);
  expect(rule).toMatch(/overflow-wrap:\s*anywhere/);
});

test("prerequisite editor reserves its third row for the full close confirmation", () => {
  // Unlike TaskDetailDialog, this dialog has no summary row: header, form,
  // footer. A four-row template places the footer in the shrinking scroll row,
  // making its multi-line confirmation overlap the form at phone widths.
  const rule = stylesheet.match(/\.task-prerequisite-dialog\s*\{([^}]+)\}/)?.[1];
  expect(rule).toMatch(/grid-template-rows:\s*auto minmax\(0, 1fr\) auto/);
});

test("worker editor guidance wraps without changing compact roster summaries", () => {
  const summary = stylesheet.match(/\.configured-worker small\s*\{([^}]+)\}/)?.[1];
  const editor = stylesheet.match(/\.configured-worker \.worker-preference-form small\s*\{([^}]+)\}/)?.[1];
  expect(summary).toMatch(/white-space:\s*nowrap/);
  expect(editor).toMatch(/white-space:\s*normal/);
  expect(editor).toMatch(/overflow:\s*visible/);
  expect(editor).toMatch(/overflow-wrap:\s*anywhere/);
});

test("queue task buttons use themed text before hover or focus", () => {
  const rule = stylesheet.match(/\.queue-group li button\s*\{([^}]+)\}/)?.[1];
  expect(rule).toBeDefined();
  expect(rule).toMatch(/color:\s*var\(--text\)/);
});

test("base button hover does not outrank component-owned surfaces", () => {
  expect(/button:where\(:hover:not\(:disabled\)\)\s*\{/.test(stylesheet)).toBe(true);
  expect(/^button:hover:not\(:disabled\)\s*\{/m.test(stylesheet)).toBe(false);
});

test("interview choices use readable text for both unselected and selected surfaces", () => {
  const option = stylesheet.match(/\.decision-option\s*\{([^}]+)\}/)?.[1];
  const selected = stylesheet.match(/\.decision-option\.selected\s*\{([^}]+)\}/)?.[1];
  expect(option).toMatch(/color:\s*var\(--text\)/);
  expect(selected).toMatch(/color:\s*var\(--on-action\)/);
});

test("defines every design token referenced by the application stylesheet", () => {
  const defined = new Set([...stylesheet.matchAll(/(--[a-z0-9-]+)\s*:/gi)].map((match) => match[1]));
  const referenced = new Set([...stylesheet.matchAll(/var\((--[a-z0-9-]+)/gi)].map((match) => match[1]));
  const missing = [...referenced].filter((token) => !defined.has(token)).sort();

  expect(missing).toEqual([]);
});

/**
 * SECONDARY TEXT MUST CLEAR AA ON EVERY GROUND IT LANDS ON, NOT JUST THE ONE
 * SOMEBODY CHECKED.
 *
 * `--muted` measured 4.98 on `--surface` and passed every casual inspection,
 * while failing on the two softer grounds it is used over just as often: 4.41
 * on `--soft` and 4.49 on the attention card's honey wash. A value that
 * is correct on the background you happen to test is the reason this survived.
 *
 * The wash is not a token — it is `color-mix(--action-soft 45%, --surface)` — so
 * it is recomputed here rather than read, which is also what makes this test
 * fail if either ingredient moves.
 */
test("muted secondary text clears 4.5:1 on every light ground it is used over", () => {
  const token = (name: string) => {
    const match = stylesheet.match(new RegExp(`\\n  ${name}:\\s*(#[0-9a-f]{6})`, "i"));
    if (!match) throw new Error(`${name} is not defined as a literal in :root`);
    return match[1];
  };
  const channels = (hex: string) =>
    [1, 3, 5].map((at) => Number.parseInt(hex.slice(at, at + 2), 16));
  const luminance = (hex: string) => {
    const [r, g, b] = channels(hex)
      .map((value) => value / 255)
      .map((value) => (value <= 0.03928 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4));
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  const contrast = (a: string, b: string) => {
    const [x, y] = [luminance(a), luminance(b)];
    return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
  };
  const mix = (a: string, b: string, share: number) =>
    `#${channels(a)
      .map((value, index) => Math.round(share * value + (1 - share) * channels(b)[index]))
      .map((value) => value.toString(16).padStart(2, "0"))
      .join("")}`;

  const muted = token("--muted");
  const panel = token("--surface");
  const grounds = {
    "--surface": panel,
    "--soft": token("--soft"),
    // The attention card's ground, as .apiary-attention-card composites it.
    "honey wash": mix(token("--action-soft"), panel, 0.45),
  };

  for (const [name, ground] of Object.entries(grounds)) {
    expect(
      contrast(muted, ground),
      `--muted on ${name} must clear 4.5:1`,
    ).toBeGreaterThanOrEqual(4.5);
  }
});

test("adapts task rows to the board width left by the resizable worker rail", () => {
  expect(stylesheet).toContain("container-name: task-board");
  expect(stylesheet).toContain("@container task-board (max-width: 920px)");
  expect(stylesheet).toContain('"assignment actions"');
});

/**
 * From 681px to about 1000px the side rail leaves a settings card as narrow as
 * a phone's while every viewport query still says desktop, and the roster form,
 * the Apiary summary and the runtime cards painted up to 270px past the card,
 * over the card beside it. Only a browser shows that; this pins the rule that
 * the browser check depends on.
 */
test("settings cards narrow on their own width, which the rail takes from the viewport", () => {
  expect(stylesheet).toMatch(/\.settings-card \{[^}]*container-name: settings-card; container-type: inline-size;/);
  const narrow = stylesheet.match(/@container settings-card \(max-width: 620px\) \{([\s\S]*?)\n\}/)?.[1] ?? "";
  for (const layout of [".configure-worker-form {", ".apiary-identity-summary {", ".runtime-subsystem-grid {"]) {
    expect(narrow).toContain(layout);
  }
  // A shrinkable pill let its nowrap label run over the card's edge.
  expect(stylesheet).toMatch(/\.queen-policy-settings \.queen-automation-toggle \{[^}]*flex: none;/);
});

test("keeps the mobile settings section rail flush with its scroll viewport", () => {
  expect(stylesheet).toContain(
    ".settings-workspace { width: 100%; min-width: 0; grid-template-columns: minmax(0, 1fr); padding: 0 12px 12px; overflow-x: hidden; }",
  );
  expect(stylesheet).toContain(".settings-section-nav { top: 0; margin-inline: -4px; padding: 7px; }");
});

test("gives the attention region no height of its own when it is empty", () => {
  // Item 48's second door reserved a card's height whether or not a card was in
  // it, so mounting one could not shove the list. That left a permanent blank
  // band above the queue on every card-free day, which is most of them, and the
  // operator asked for it to go. An appearing card shifts the list again; that
  // is the trade, made deliberately.
  expect(stylesheet).toContain(".decision-attention-cards:empty { display: none; }");
  expect(stylesheet).not.toContain(".decision-attention-cards.reserved { min-height");
});

test("keeps the worker-stopping update badge legible", () => {
  // --warn on --warn-soft measures 1.93:1 in the light theme, well under AA's
  // 4.5:1 for this badge's small uppercase text. --warn-strong is the text
  // colour; --warn stays a border and icon colour.
  expect(stylesheet).toContain(".runtime-status-badge.attention { color: var(--warn-strong); background: var(--warn-soft); }");
  expect(stylesheet).toContain("--warn-strong: #7d5a0d;");
});

test("lets a repository path be edited without stretching the worker editor", () => {
  // A worker is moved by typing a path, and a long one must not widen the row
  // past its column — the grid child needs min-width: 0 for that.
  const field = stylesheet.match(/\.worker-field\s*\{([^}]+)\}/)?.[1];
  expect(field).toMatch(/grid-template-columns:\s*minmax\(0, 1fr\)/);
  expect(field).toMatch(/min-width:\s*0/);
  expect(stylesheet).toContain(".worker-preference-form :is(.worker-field > input, select, textarea) { min-width: 0;");
});

test("the worker editor is one column at every width, so its fields are one width", () => {
  // It was two columns. Name and provider took the narrow one, repository and
  // description took both, and the activity checkbox floated at the right edge.
  const forms = [...stylesheet.matchAll(/^\s*\.worker-preference-form\s*\{([^}]+)\}/gm)].map((match) => match[1]);
  expect(forms).toHaveLength(1);
  expect(forms[0]).toMatch(/grid-template-columns:\s*minmax\(0, 1fr\);/);
});

test("keeps Queen autonomy explanations readable on phones", () => {
  const baseRule = ".queen-policy-explainer { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr));";
  const mobileRule = ".queen-policy-explainer { grid-template-columns: minmax(0, 1fr); }";

  expect(stylesheet.lastIndexOf(mobileRule)).toBeGreaterThan(stylesheet.lastIndexOf(baseRule));
});

test("keeps persistent phone navigation controls comfortably touchable", () => {
  expect(stylesheet).toContain(".surface-nav button { min-width: 0; min-height: 44px;");
  expect(stylesheet).toContain(".header-actions .icon-button { width: var(--pill-touch-height); height: var(--pill-touch-height); min-height: var(--pill-touch-height); }");
  expect(stylesheet).toContain(".header-actions .secondary-button { height: var(--pill-touch-height); min-height: var(--pill-touch-height);");
  expect(stylesheet).toContain(".attention-tabs button, .decision-actions button,");
  expect(stylesheet).toContain(".queen-autonomy-chip, .queen-automation-chip,");
  expect(stylesheet).toContain(".settings-section-nav button, .worker-edit-button,");
  expect(stylesheet).toContain(".task-entry-actions button, .task-control-heading button,");
  expect(stylesheet).toContain(".task-project-controls > button, .task-project-row > button,");
  expect(stylesheet).toContain(".task-project-row > a { display: grid; width: 44px; min-height: 44px;");
  expect(stylesheet).toContain(".task-jira-origin a { min-height: 44px; }");
  expect(stylesheet).toContain(".worker-order-actions button { width: 44px; min-height: 44px; }");
  expect(stylesheet).toContain(".mobile-terminal-keys button { min-width: 44px; min-height: 44px;");
  // The phone picker has no search field: it took focus on open and raised the
  // keyboard over the roster the operator had just asked to see.
  expect(stylesheet).not.toContain(".mobile-worker-search");
  expect(stylesheet).toContain(".mobile-worker-empty button { min-height: 44px;");
  expect(stylesheet).toContain('.settings-workspace input:not([type="checkbox"]):not([type="radio"]),');
  expect(stylesheet).toContain(".settings-workspace textarea { min-height: 44px; }");
  expect(stylesheet).toContain(".task-mobile-controls summary { display: flex; min-height: 44px;");
  expect(stylesheet).toContain(".task-mobile-controls input, .task-mobile-controls select { width: 100%; min-height: 44px;");
});

test("keeps the roster controls still while only the worker list scrolls", () => {
  expect(stylesheet).toContain(
    ".rail-context { display: flex; min-height: 0; flex: 1; flex-direction: column; padding-top: 17px; overflow: hidden; }",
  );
  expect(stylesheet).toContain(".rail-controls { flex: 0 0 auto; }");
  expect(stylesheet).toContain(
    ".rail-context .worker-list, .rail-context .empty-rail { min-height: 0; overflow-y: auto; overscroll-behavior: contain; }",
  );
  // Board view has no list under its controls, so there the controls scroll.
  expect(stylesheet).toContain(
    ".control-rail.surface-tasks .rail-controls { min-height: 0; flex: 1; overflow-y: auto; }",
  );
});

test("gives the phone terminal its row back when the toolbar has nothing to report", () => {
  expect(stylesheet).toContain(".terminal-toolbar-quiet { display: none; }");
  // The folded controls belong to the phone layout only.
  expect(stylesheet).toContain(".terminal-connection-dot, .terminal-sleep-button { display: none; }");
  expect(stylesheet).toContain(".terminal-sleep-button { display: inline-flex; color: var(--bad-strong); }");
});

test("keeps the phone terminal free of context chrome it does not need", () => {
  // The phone reclaimed a row of chrome, so the three-section header is a
  // desktop's (ADR 0356). A phone keeps its switcher, and beside it only what
  // it cannot deduce: that another device is driving this worker.
  const phone = stylesheet.slice(stylesheet.indexOf(".worker-header, .header-actions .header-menu-button, .header-actions .refresh-button { display: none; }"));
  expect(phone).toContain(".worker-context { display: flex; }");
  expect(phone).toContain(".header-actions .broadcast-button, .header-actions .feedback-button { display: grid; }");
  expect(stylesheet).toContain(".header-actions .popout-button { display: none; }");
});

test("reads worker state as a scale rather than a palette", () => {
  // Green is work happening, amber is work stopped and wanting the operator,
  // red is work that cannot proceed. Previously resting held the green and
  // buzzing the amber, and the two states most needing to differ — waiting on
  // the operator, and held by the operator — shared one colour.
  expect(stylesheet).toContain(".worker-state-buzzing { --worker-state: var(--busy); }");
  expect(stylesheet).toContain(".worker-state-awaiting_operator { --worker-state: var(--warn); }");
  expect(stylesheet).toContain(".worker-state-with_operator { --worker-state: var(--with-operator); }");
  expect(stylesheet).toContain(".worker-state-blocked { --worker-state: var(--bad); }");
  // Sleeping and resting are separated by fill, not hue, so the distinction
  // survives where colour does not.
  expect(stylesheet).toContain(
    ":is(.worker-row, .mobile-worker-choice).worker-state-sleeping .presence { background: transparent;",
  );
});

test("moves only the worker state that is actually doing something", () => {
  // ON A PSEUDO-ELEMENT SINCE 2026-09-02, and that is the point rather than a
  // detail. The rule animated `box-shadow` on the dot itself, which is not a
  // composited property, so every buzzing row repainted sixty times a second for
  // as long as the tab was open — measured by the operator at 15% CPU in Edge.
  // The ring is now its own element moved by transform and opacity, which the
  // compositor handles without painting. compositedAnimations.test.ts enforces
  // that for every looping animation; this asserts the pulse still exists.
  expect(stylesheet).toContain(":is(.worker-row, .mobile-worker-choice).worker-state-buzzing .presence::after {");
  expect(stylesheet).toContain("animation: worker-buzz 1.8s ease-in-out infinite;");
  // Motion is never the only signal, and never forced on someone who asked for less.
  expect(stylesheet).toContain(
    ":is(.worker-row, .mobile-worker-choice).worker-state-buzzing .presence::after { animation: none; }",
  );
});

test("separates a working worker from a resting one by more than a shade", () => {
  // Raised as: buzzing and resting look almost alike, impossible to notice a
  // difference when scanning. Measured at the time: 14.6 dE apart in light and
  // 13.3 in dark, on uppercase text at .58rem inside a 12% tint.
  //
  // --good is a soft success tone that sits right next to the resting grey, so
  // buzzing gets its own colour rather than borrowing it.
  expect(stylesheet).toContain(".worker-state-buzzing { --worker-state: var(--busy); }");
  expect(stylesheet).toContain("--busy: #2f6b2a;");
  expect(stylesheet).toContain("--busy: #7fd070;");

  // And the difference does not rest on hue alone, for the same reason sleeping
  // is a hollow dot rather than another shade.
  expect(stylesheet).toContain(
    ":is(.worker-row, .mobile-worker-choice).worker-state-buzzing .worker-attention-label { color: var(--surface); background: var(--busy); }",
  );
});

/**
 * Operator, 2026-09-12, second half of the same report: "when a worker is
 * working or in a different state, visually it's very subtle on both desktop
 * and mobile, and there needs to be a better way to make it easy to scan to see
 * state status."
 *
 * The roster had it backwards. Buzzing — which wants nothing from the operator
 * — carried a filled label, while awaiting_operator and blocked, the only two
 * states that want them, carried tinted text at .58rem. So the list shouted
 * about rows you can ignore and whispered about rows you cannot.
 */
test("the states that want the operator are the loudest, not the quietest", () => {
  // Filled, the same treatment buzzing already had, so the difference between
  // them is hue rather than weight.
  expect(stylesheet).toContain(
    ":is(.worker-row, .mobile-worker-choice).worker-state-awaiting_operator .worker-attention-label { color: var(--on-action); background: var(--warn); }",
  );
  expect(stylesheet).toContain(
    ":is(.worker-row, .mobile-worker-choice).worker-state-blocked .worker-attention-label { color: var(--surface); background: var(--bad-strong); }",
  );
  // ⚠️ AND IT MUST NOT SILENTLY GO BACK. The old rule stated awaiting_operator
  // as tinted text; if that returns, the quiet-when-it-matters bug is back.
  expect(stylesheet).not.toContain(
    ".worker-row.worker-state-awaiting_operator .worker-attention-label { color: var(--warn); font-weight: 600; }",
  );
  // An edge down the side of the row, because a 9px uppercase label is not a
  // scan target however it is coloured. Only these two get one, so it stays
  // rare enough to mean something.
  expect(stylesheet).toContain(
    ":is(.worker-row, .mobile-worker-choice).worker-state-awaiting_operator,\n:is(.worker-row, .mobile-worker-choice).worker-state-blocked { box-shadow: inset 3px 0 var(--worker-state); }",
  );
});

/**
 * Operator, emailed from a phone 2026-09-13: "As you can see on mobile, it's
 * still incredibly difficult to be able to see what the state of the worker is.
 * We may have fixed the state reporting issue, but what workers are doing is
 * still not obvious on mobile. You have to look specifically at the word buzzing
 * or idle or resting or whatnot. Visually it should be distinct."
 *
 * The rail's rows do not exist on a phone — `.rail-context` is display:none
 * below 680px — so the picker dialog IS the roster there, and it had none of
 * this. Every state rule above now names `.mobile-worker-choice` beside
 * `.worker-row`, which is what these assert; this test exists so a future edit
 * cannot quietly drop the picker out of one of them and leave it a state
 * behind again.
 */
test("the phone picker speaks the rail's state language, not a reduced one", () => {
  const covered = [
    ":is(.worker-row, .mobile-worker-choice) .presence {",
    ":is(.worker-row, .mobile-worker-choice).worker-state-sleeping .presence {",
    ":is(.worker-row, .mobile-worker-choice).worker-state-buzzing .presence {",
    ":is(.worker-row, .mobile-worker-choice).worker-state-buzzing .presence::after {",
    ":is(.worker-row, .mobile-worker-choice).worker-state-buzzing .worker-attention-label {",
    ":is(.worker-row, .mobile-worker-choice).worker-state-awaiting_operator .worker-attention-label {",
    ":is(.worker-row, .mobile-worker-choice).worker-state-blocked .worker-attention-label {",
  ];
  for (const selector of covered) expect(stylesheet).toContain(selector);
  // ⚠️ AND THE OLD TWO-VALUE DOT MUST NOT COME BACK. The picker painted its dot
  // from `running`, so buzzing, blocked and resting all drew the same green and
  // the word was the only channel left.
  expect(stylesheet).not.toMatch(/\.mobile-worker-choice \.presence \{[^}]*background:/);
});

test("the phone picker's dot is sized for a phone, with room for its ring", () => {
  // 7px is the desk measurement. Here the dot is the row's fastest signal, and
  // the buzzing ring scales to 1.9 — it clipped against the old 9px column.
  const row = stylesheet.match(/^\.mobile-worker-choice \{([^}]+)\}/m)?.[1];
  expect(row).toMatch(/grid-template-columns:\s*42px minmax\(0, 1fr\) 12px/);
  expect(stylesheet).toContain(".mobile-worker-choice .presence { width: 10px; height: 10px; }");
});

/**
 * Task 01a09fe4, resolved by the operator's own words in decision 01a09ff1:
 * "Pin the name, ellipse the repository first."
 *
 * The row for the worker you are STANDING ON was the one row that could not
 * name it: "H…" beside "h…" for a worker called Hedgerow. Flexbox shrank the
 * name and the repository in proportion to their own base size, so the longer
 * a name was the more of it went — and a short one (Queen) hid the defect
 * completely, which is how it survived.
 *
 * ⚠️ MEASURED, NOT REASONED, and the numbers are why the exception below
 * exists. Read off the live page at 390x844: the selected row's line is 168px
 * (narrower than the rest — the Sleep button sits beside it), the name needs
 * 81px, and the "You're here" pill is 91px. With the name pinned and the
 * repository already ellipsed to nothing that is 188px into 168px, so on that
 * ONE row the ruling cannot be obeyed on a single line.
 *
 * jsdom has no layout, so no rendering test can assert any of this and this
 * file is the honest instrument. It pins the rules, not the pixels.
 */
test("the picker pins the worker name and ellipses the repository first", () => {
  // The name does not shrink at all. `max-width: 100%` is the single limit on
  // that: a name longer than the whole line has nothing to yield to it, so it
  // ellipses inside the row rather than pushing out of it — checked on the page
  // at 275px of name rendering in 168px with the row's scrollWidth unchanged.
  expect(stylesheet).toContain(
    ".mobile-worker-choice-copy > span > strong { flex: 0 0 auto; min-width: 0; max-width: 100%; }",
  );
  // 999, so "first" means first rather than merely sooner: the repository
  // carries the whole reduction and ELLIPSES rather than vanishing, which is
  // the distinction the ruling names. "orchar…" still says which repository.
  expect(stylesheet).toContain(
    ".mobile-worker-choice-copy > span > small { flex: 0 999 auto; min-width: 0; }",
  );
});

test("only the row that cannot obey the ruling on one line gets a second", () => {
  // ⚠️ A DELIBERATE, CONFINED EXCEPTION to 01a09ff1 — see the arithmetic above.
  // Wrapping was briefly unconditional and that was wrong in a way worth
  // keeping a test for: with the name pinned, an unpinned wrap made EVERY row
  // drop its repository to a second line instead of ellipsing it, which is the
  // opposite of what was ruled. Orchard Web measured "orchard-web" on its own
  // line rather than "orchar…" beside the name.
  const base = stylesheet.match(/\.mobile-worker-choice-copy > span \{([^}]+)\}/)?.[1];
  expect(base).toBeDefined();
  expect(base).not.toMatch(/flex-wrap/);
  // Only the row carrying the pill, which is only ever the row you are on.
  expect(stylesheet).toContain(
    '.mobile-worker-choice-copy > span:has(.mobile-worker-here) { flex-wrap: wrap; }',
  );
});

test("the phone's switcher trigger carries state without taking a column", () => {
  // Decision 01a04edb ruled this row down to the name and Work here, so state
  // rides the control's own border and edge rather than adding an element. It
  // earns the space because on the terminal screen this is the only worker the
  // phone draws — the rail is tucked and the picker is closed.
  expect(stylesheet).toContain(
    ".mobile-worker-switcher-trigger { border-color: color-mix(in srgb, var(--worker-state, var(--line)) 55%, var(--line)); box-shadow: inset 3px 0 var(--worker-state, transparent); }",
  );
});

/**
 * The same defect as the task-card-panel rule below, in a different card, and
 * found on a real Hive rather than in review: a wrapper added so something
 * could be hidden without unmounting quietly became the grid item, and the span
 * declared inside it was addressed to nobody. Measured at 157px of roster
 * hanging past its own card.
 */
test("the worker roster spans both columns from its wrapper, not from its card", () => {
  expect(stylesheet).toContain(
    ".settings-workspace > .settings-crew-slot { grid-column: 1 / -1; min-width: 0; }",
  );
});

/**
 * Measured at 768px: the workspace beside the rail is 482px wide, two 280px
 * columns need 626px, and the second column was clipped rather than wrapped.
 * The phone rule only takes over at 680px, so the gap between is the grid's to
 * handle.
 */
test("settings fall to one column wherever two would not fit", () => {
  expect(stylesheet).toContain(
    ".settings-workspace { display: grid; grid-template-columns: repeat(auto-fill, minmax(max(280px, calc((100% - 15px) / 2)), 1fr));",
  );
  expect(stylesheet).not.toContain("grid-template-columns: repeat(2, minmax(280px, 1fr))");
});

test("spans a revealed task panel across the card instead of into a column", () => {
  // The Original report and Step 1 of 2 panels drew on top of each other and
  // clipped at the card's right edge. Both are wrapped in a plain div so they
  // can be hidden without unmounting, and that wrapper is the grid item — the
  // span declared on the panel inside it does nothing, so the wrapper was
  // auto-placed into one of the card's named columns.
  expect(stylesheet).toContain(".task-card-panel { grid-column: 1 / -1; min-width: 0; }");
});

test("keeps with-you and awaiting-you from reading as the same state", () => {
  // Raised as: "with you" needs another colour, right now it is the same as
  // waiting. It was — both were amber, 12.5 dE apart in light and 5.0 in dark,
  // which is close to no difference at all. They mean opposite things: one is
  // the operator being present, the other is a worker stopped waiting for them.
  expect(stylesheet).toContain("--with-operator: #6f4bb8;");
  expect(stylesheet).toContain("--with-operator: #b79bf0;");
  // Borrowing the accent is what put it next to the warning tone.
  expect(stylesheet).not.toContain(".worker-state-with_operator { --worker-state: var(--action-strong); }");
});

test("gives the worker picker as many rows as it has children, so its footer survives", () => {
  // Reported from a phone: "The bottom 'Manage Workers' is cut off and I can't
  // scroll up to see the button."
  //
  // The dialog has four children — heading, toolbar, list, footer button — and
  // the template declared five rows. The list therefore landed in an `auto`
  // row, which sizes to content and will not shrink, so a long roster grew past
  // the dialog's max-height and pushed the footer out of a box that clips its
  // overflow. The list's own `overflow-y: auto` never engaged because the row
  // gave it all the height it asked for.
  const dialog = /\.mobile-worker-dialog \{[^}]*\}/.exec(stylesheet)?.[0] ?? "";
  const rows = /grid-template-rows:\s*([^;]+);/.exec(dialog)?.[1].trim();

  expect(rows).toBe("auto auto minmax(0, 1fr) auto");
  // The list is the row that gives way, and it scrolls rather than clipping.
  expect(stylesheet).toContain(".mobile-worker-dialog-list { display: grid; min-height: 0; overflow-y: auto;");
});

test("renders every header pill at one height, and lets the chrome yield before the selector", () => {
  // Measured against the deployed stylesheet in a real layout engine, at real
  // phone widths, before this rule existed:
  //
  //   heights >=768px : 21, 26, 34, 38, 39  — five different pills
  //   header-actions  : a rigid 252px at 360, 390, 414, 600 and 680
  //   selector width  : 84px at 360px, with the worker name AND the task clipped
  //
  // So "the selector gets bumped over by the open pill" is the wrong element
  // being inflexible. The chrome beside it — presence, four icon buttons, Lock
  // — never gave way, and the one control the screen exists for absorbed all
  // of the loss.
  const pillHeight = /--pill-height:\s*([^;]+);/.exec(stylesheet)?.[1].trim();
  expect(pillHeight).toBeTruthy();

  // Every pill-shaped control is sized by the token rather than by its content.
  for (const pill of [".worker-claim", ".operator-presence-chip"]) {
    expect(stylesheet).toMatch(
      new RegExp(`${pill.replace(".", "\\.")}[^{]*\\{[^}]*min-height:\\s*var\\(--pill-height\\)`),
    );
  }

  // Same height for the buttons sharing that row, which is what the operator
  // was pointing at.
  expect(stylesheet).toMatch(
    /\.header-actions \.icon-button, \.header-actions \.secondary-button \{[^}]*height:\s*var\(--pill-height\)/,
  );

  // The selector takes the room; the chrome never squeezes to give it. Making
  // the row shrinkable was tried and measured: it took the icon buttons from
  // 44px to 15px wide, which is a worse defect than the crowding it relieved.
  expect(stylesheet).toMatch(/\.header-actions > \* \{[^}]*flex:\s*0 0 auto/);
  expect(stylesheet).toMatch(/\.mobile-worker-switcher-trigger \{[^}]*flex:\s*1 1 auto/);
});

/**
 * Reported 2026-09-24 against a phone screenshot: "Notice when there is a
 * briefing and the terminal is not showing correctly it completely crashes the
 * selector option". The warning was a sentence that would neither shrink nor
 * wrap, and measured at 393px it took 290px of the row: the switcher dropped
 * from 120px to 16px and the header actions ended at 567px.
 */
test("an unconfirmed briefing cannot crush the phone's worker switcher", () => {
  const mark = stylesheet.match(/\.worker-context \.worker-unconfirmed-detail \{([^}]+)\}/)?.[1];
  expect(mark).toMatch(/width:\s*24px/);
  const sentence = stylesheet.match(/\.worker-context \.worker-unconfirmed-text \{([^}]+)\}/)?.[1];
  // Hidden from sight, not from a screen reader: the sentence is the warning.
  expect(sentence).toMatch(/clip:\s*rect\(0, 0, 0, 0\)/);
  expect(sentence).not.toMatch(/display:\s*none/);
  expect(stylesheet).toMatch(/\.mobile-worker-switcher-trigger \{\s*min-width:\s*96px;\s*\}/);
});

/**
 * Reported 2026-09-27 against a screenshot: the Updates card's buttons ran off
 * the card. The action group was sized to its content (flex 0 0 auto), so it
 * never wrapped — three buttons already overflowed a phone, a fourth a laptop.
 */
test("the Updates card's actions wrap inside the card and its setting is legible", () => {
  const actions = stylesheet.match(/\.release-check-footer \.settings-actions \{([^}]+)\}/)?.[1];
  expect(actions).toMatch(/flex:\s*1 1 100%/);
  expect(actions).toMatch(/min-width:\s*0/);
  // The global `label span` rule paints label text --quiet, about 3.5:1 here.
  const text = stylesheet.match(/\.release-auto-install > span \{([^}]+)\}/)?.[1];
  expect(text).toMatch(/color:\s*var\(--text\)/);
});

test("keeps the age legible on a state that paints its own pill", () => {
  // Reported: "when buzzing the time is hard to read." The age was written in a
  // fixed --quiet grey, which is chosen against the panel — but buzzing fills
  // the pill with --busy and writes on it in --surface. Grey on green measured
  // 1.65:1 in light and 1.71:1 in dark, against the 4.5:1 this text size needs.
  //
  // A tint of the actual foreground is legible on every state by construction,
  // because it is always a shade of whatever is already readable there.
  expect(stylesheet).toContain(".worker-silence { color: inherit; opacity: .85;");
  expect(stylesheet).not.toMatch(/\.worker-silence \{ color: var\(--quiet\)/);
});

test("pins the runtime footer to the bottom of the rail on every surface", () => {
  // It sat under whatever happened to be above it, so on surfaces with no rail
  // context it floated partway up the column and the runtime lived somewhere
  // different depending on which screen you were on.
  expect(stylesheet).toMatch(/\.rail-footer \{[^}]*margin-top:\s*auto/);
});

test("keeps settings navigable on a phone once its own bar is gone", () => {
  // Settings sections moved into the rail to match every other surface. The
  // rail context is hidden at phone width, so without this the only way to
  // reach a settings section on a phone would have disappeared with the bar.
  // Queues and Apiary open from that list since 2026-12-03, so their screens
  // keep it too, or a phone could reach them and never leave them for Settings.
  expect(stylesheet).toMatch(/\.control-rail\.surface-settings \.rail-context,\s*\.control-rail\.surface-queues \.rail-context,\s*\.control-rail\.surface-apiary \.rail-context \{ display: flex;/);
  expect(stylesheet).toMatch(/\.rail-settings-sections \{[^}]*overflow-x:\s*auto/);
});

test("lets a long task status wrap in its own cell instead of crossing the next one", () => {
  // Reported as the finished-unverified row being "a mess". Measured against the
  // deployed stylesheet in a real layout engine: "Finished · unverified" is 151px
  // of text that white-space: nowrap forbids breaking, inside a 59px cell, so it
  // overlapped the Priority label by 36px and its value by 42px — at every panel
  // width, and it spilled past the panel too. After: zero overlaps at 160 to 320.
  expect(stylesheet).toContain(".task-state, .task-priority { min-width: 0; white-space: normal; overflow-wrap: anywhere; }");
  expect(stylesheet).toContain(".task-state::before { flex: 0 0 auto; }");
});

test("offers no detaching on a phone, and keeps the header's own text centred", () => {
  // Two regressions from giving these controls a fixed height and a touch size.
  //
  // A phone cannot usefully open a second window, so the pop-out controls do
  // not belong in its navigation row — making them permanently visible because
  // touch has no hover was the wrong answer to the right observation.
  // Scoped to the nav, and that scoping is the point rather than a detail:
  // this control is a button inside `.surface-nav`, whose own rule sets display
  // at higher specificity. The unscoped version lost to it at every width, so
  // the pop-out kept showing on phones and the rule looked correct in the file.
  expect(stylesheet).toContain(".surface-nav .surface-nav-popout { display: none; }");

  // And a fixed height on a block button leaves its text wherever the padding
  // put it: Lock's label measured 3.5px below the centre of its own box.
  expect(stylesheet).toContain(".header-actions .secondary-button { display: inline-flex; align-items: center; justify-content: center; }");
});

test("a detached window on a phone is the whole width", () => {
  // Measured against the deployed stylesheet: a popped-out window at 390px gave
  // its rail 260px and the workspace 130px — a third of the screen, with the
  // rail empty because its context is hidden at that width. The rail earns its
  // place on a desktop, where it carries the worker picker; on a phone that
  // picker is already in the header, so the rail is only cost.
  expect(stylesheet).toContain(".app-shell.detached-surface { grid-template-columns: minmax(0, 1fr); }");
  expect(stylesheet).toContain(".control-rail.detached-rail { display: none; }");
});

/**
 * The held-work card has no bee, so it cannot inherit the three-column grid its
 * siblings use. Without its own track list the text was laid into the 44px icon
 * column and wrapped one word per line, which is what the operator saw on the
 * "Needs you" page.
 */
test("gives the held-work card a track list matching its two children", () => {
  expect(stylesheet).toContain(".held-delivery-card { grid-template-columns: minmax(0, 1fr) auto; }");
  expect(stylesheet).toContain(".held-delivery-card { grid-template-columns: minmax(0, 1fr); }");
});

/**
 * The Needs-you count must be legible, which is a stricter bar than AA.
 *
 * It sat at 5.25:1 — over the 4.5:1 AA bar for normal text — and the operator
 * still reported it as hard to read. The ratio was never the whole story: the
 * count rendered at .7rem, and .63rem in the narrow rail, so it was an ~11px bold
 * numeral whose ink and ground share a hue. WCAG's formula does not model that,
 * and a badge nobody can read is a badge that stops being checked, which
 * defeats the one thing this queue has to do.
 *
 * So this asserts 7:1 rather than 4.5:1, in BOTH themes. The second half
 * matters independently: the previous pairing was 5.25:1 in light and 10:1 in
 * dark, leaving one theme half as legible as the other with nothing to say so.
 */
test("the Needs-you count clears a small-text bar in both themes, not merely AA", () => {
  const channel = (value: number) => {
    const c = value / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  };
  const luminance = (hex: string) => {
    const value = hex.replace("#", "");
    const [r, g, b] = [0, 2, 4].map((at) => parseInt(value.slice(at, at + 2), 16));
    return 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
  };
  const contrast = (a: string, b: string) => {
    const [high, low] = [luminance(a), luminance(b)].sort((first, second) => second - first);
    return (high + 0.05) / (low + 0.05);
  };
  const token = (name: string, from: string) => {
    const found = from.match(new RegExp(`--${name}:\\s*(#[0-9a-fA-F]{6})`));
    if (!found) throw new Error(`--${name} must be a literal colour so its contrast can be checked`);
    return found[1];
  };
  // This app stamps the theme explicitly rather than reading the OS, so the
  // dark palette lives under a selector, not a media query.
  const darkAt = stylesheet.indexOf(':root[data-theme="dark"]');
  expect(darkAt).toBeGreaterThan(0);
  const lightBlock = stylesheet.slice(0, darkAt);
  const darkBlock = stylesheet.slice(darkAt);

  const light = contrast(token("on-action", lightBlock), token("attention-badge", lightBlock));
  const dark = contrast(token("on-action", darkBlock), token("attention-badge", darkBlock));

  expect(light).toBeGreaterThanOrEqual(7);
  expect(dark).toBeGreaterThanOrEqual(7);
  // Neither theme may be markedly worse than the other. The old pairing passed
  // AA in both and was still twice as legible in one as in the other.
  expect(Math.min(light, dark) / Math.max(light, dark)).toBeGreaterThan(0.6);
});

// THE WIDTH RULE HAS TO WIN, NOT MERELY EXIST. `.whats-new { width: min(760px,
// 100%) }` sat above `.dialog { width: min(440px, 100%) }` with the same
// specificity, so the later rule won and the panel rendered at 440px for its
// whole life. Nothing failed: the rule was present, correct, and dead.
test("gives the What's New panel a width that outranks the base dialog", () => {
  const widthOf = (selector: string) =>
    stylesheet
      .split("\n")
      .find((line: string) => line.trimStart().startsWith(`${selector} {`))
      ?.match(/width:\s*([^;]+);/)?.[1]
      ?.trim();

  const base = widthOf(".dialog");
  const panel = widthOf(".dialog.whats-new");
  expect(base).toBeDefined();
  expect(panel).toBeDefined();

  // Qualified with .dialog, so it does not depend on where it sits in the file.
  // The bare single-class form is what lost; if it returns, so does the bug.
  expect(stylesheet).not.toMatch(/^\.whats-new\s*\{[^}]*width:/m);

  const pixels = (rule: string) => Number(rule.match(/(\d+)px/)?.[1]);
  expect(pixels(panel as string)).toBeGreaterThan(pixels(base as string));
});

// <strong> WAS NOT ENOUGH. 1.0.0's bullets rendered real <strong> elements that
// looked exactly like body text, because the global reset sets strong to 500
// against a 400 body. A test asserting the TAG passes while the screen is
// unchanged -- this asserts the weight that makes it visible.
test("makes emphasis in What's New heavier than the global strong reset", () => {
  const globalStrong = stylesheet.match(/^h1, h2, h3, h4, strong, button \{[^}]*font-weight:\s*(\d+)/m)?.[1];
  const panelStrong = stylesheet.match(/^\.dialog\.whats-new strong \{[^}]*font-weight:\s*(\d+)/m)?.[1];
  expect(globalStrong).toBeDefined();
  expect(panelStrong).toBeDefined();
  expect(Number(panelStrong)).toBeGreaterThan(Number(globalStrong));
});

/**
 * ⚠️ ANYTHING BELOW THE FOLD ON QUEUES WAS UNREACHABLE. The surface is a
 * fixed-height grid cell, so a child without `min-height: 0` and its own
 * overflow grows past the viewport and is CLIPPED rather than scrolled. The task
 * board carries both and scrolls; queues carried neither, and the operator found
 * it by trying to scroll.
 *
 * Asserted against the stylesheet because jsdom does not lay out — a render
 * based check would pass whatever the CSS said, which is the shape of test this
 * repository keeps deleting.
 */
test("presence has a visible fallback and phone decision titles are not squeezed by urgency", () => {
  expect(stylesheet).toContain(".operator-presence-chip .state-dot { background: var(--quiet); }");
  expect(stylesheet).toContain(".decision-card > header { flex-direction: column; gap: 8px; }");
  expect(stylesheet).toContain(".decision-card > header .decision-urgency { order: -1; align-self: flex-end; }");
});

test("queue explanations wrap and phone rows give the title its own line", () => {
  expect(stylesheet).toMatch(/\.queue-group li > \.queue-task-meta\s*\{[^}]*white-space: normal;[^}]*overflow-wrap: anywhere;/);
  const phone = stylesheet.slice(stylesheet.indexOf("@media (max-width: 640px)", stylesheet.indexOf(".queue-task-meta {")));
  expect(phone).toMatch(/\.queue-group li button\s*\{[^}]*flex-wrap: wrap;[^}]*min-height: 44px;/);
  expect(phone).toMatch(/\.queue-task-title\s*\{[^}]*flex-basis: 100%;[^}]*white-space: normal;/);
});

test("a scrolling surface declares both halves of the scroll", () => {
  for (const selector of [".queues {", ".task-board {"]) {
    const rule = stylesheet.split("\n").find((line: string) => line.startsWith(selector)) ?? "";
    expect(rule, `${selector} must still exist to be checked`).not.toBe("");
    expect(rule, `${selector} needs overflow-y to scroll at all`).toContain("overflow-y: auto");
    expect(
      rule,
      `${selector} needs min-height: 0 — without it the grid cell refuses to shrink and the overflow never engages`,
    ).toContain("min-height: 0");
  }
});

/**
 * ⚠️ THE CLASS, NOT THE ONE SELECTOR THAT WAS REPORTED.
 *
 * A `<button>` does not inherit `color` — the UA stylesheet sets
 * `color: ButtonText`, which beats inheritance. Absent a `color-scheme`, the UA
 * resolves that against a LIGHT scheme, so every control setting a background
 * and no colour draws near-black text. On the dark panel that is invisible,
 * which is what issue #71 reported: "very hard to read the items in the queue
 * in dark mode unless I hover over them."
 *
 * Hover only adds `border-color`, so it never made the text readable — it made
 * the row locatable. fcb4f174 gave `.queue-group li button` an explicit colour
 * and fixed that one instance; a scan then found twelve more rules with the
 * same shape waiting.
 *
 * Declaring color-scheme is what closes the class, so it is asserted on BOTH
 * palettes. Losing either one silently reopens every unstyled control.
 */
test("each palette declares its color-scheme, so unstyled controls follow the theme", () => {
  const light = stylesheet.match(/:root\s*\{([\s\S]*?)\n\}/)?.[1];
  expect(light, ":root must exist").toBeDefined();
  expect(light).toMatch(/color-scheme:\s*light/);

  const dark = stylesheet.match(/:root\[data-theme="dark"\]\s*\{([\s\S]*?)\n\}/)?.[1];
  expect(dark, ':root[data-theme="dark"] must exist').toBeDefined();
  expect(dark).toMatch(/color-scheme:\s*dark/);
});

/**
 * The phone tucks its navigation on the terminal screen, and nowhere else.
 *
 * ⚠️ THE SAVING IS THE WHOLE RAIL, NOT A SWAPPED ROW. On a phone the brand is
 * already hidden, so the rail on a terminal screen IS the navigation row — 44px
 * of buttons plus its padding and border, 61px measured at 390x844 against a
 * terminal that had 329px. Putting a hamburger where the navigation sat would
 * have traded a 44px row for a 44px button and saved seven pixels, so the
 * control lives in header-actions, a row that already exists on that screen.
 *
 * Operator, emailed 2026-09-08 from a phone: "With the tools open and the
 * navigation, there's very little view of the terminal." Asked where it should
 * hide, they chose the terminal screen alone over every phone screen.
 */
test("tucks the phone navigation only where a terminal is on screen", () => {
  // BOTH classes required. terminal-focus alone would hide the rail on every
  // worker screen; nav-tucked alone would hide it on Tasks and Settings too,
  // where nothing gave the operator a way back.
  expect(stylesheet).toContain(".control-rail.terminal-focus.nav-tucked { display: none; }");
  // And the way back is only offered where the rail can actually be hidden.
  // ⚠️ grid, NOT inline-flex, and this assertion is the guard on that. Operator,
  // 2026-09-13: "The hamburger menu is not centered." .icon-button centres its
  // glyph with `display: grid; place-items: center`, and place-items cannot
  // centre horizontally on a flex container — the glyph sat 1px from the left
  // edge with 25px to its right. Matching the base display keeps the centring
  // the button already had.
  expect(stylesheet).toContain(".header-actions .nav-menu-button { display: grid; }");
  expect(stylesheet).not.toContain(".header-actions .nav-menu-button { display: inline-flex; }");
  expect(stylesheet).toContain(".header-actions .nav-menu-button { display: none; }");
  // The phone rule must come after the default that hides it.
  expect(stylesheet.lastIndexOf(".header-actions .nav-menu-button { display: grid; }"))
    .toBeGreaterThan(stylesheet.indexOf(".header-actions .nav-menu-button { display: none; }"));
});

/**
 * Below 360px the worker screen's header row measured 369px and nothing in it
 * shrinks, so the chevron that brings the navigation back ended 37px past a
 * 320px screen, with body overflow hidden. Quick navigation's 44px and its gap
 * are the 49px over, and a phone reaches what it lists from the navigation and
 * the switcher. Only where the chevron is: on every other screen it stays.
 */
test("below 360px the worker screen gives up quick navigation so the navigation chevron fits", () => {
  const narrow = stylesheet.indexOf("@media (max-width: 359px) {");
  expect(narrow).toBeGreaterThan(-1);
  const block = stylesheet.slice(narrow, stylesheet.indexOf("}", stylesheet.indexOf("{", narrow) + 1) + 1);
  expect(block).toContain(".header-actions:has(.nav-menu-button) .command-button { display: none; }");
  // Never the chevron, and never the button on screens where it is the way in.
  expect(block).not.toContain(".nav-menu-button { display: none; }");
  expect(stylesheet).not.toMatch(/^\s*\.header-actions \.command-button \{ display: none; \}/m);
});

/**
 * Operator, 2026-09-13: "Can we fit the arrow keys where it says terminal
 * tools? Then we don't need to show extra keys."
 *
 * The arrows moved out of the collapsible panel and into the tools row, which
 * only fits on one line at a width budget. Two equal-specificity rules decide
 * their size, so ORDER is the whole of it: written before
 * `.mobile-terminal-key-heading button`, the arrows silently keep the 10px
 * side padding meant for text pills — 53px each instead of 40, 224px for four,
 * and the row breaks to two lines. That is a 52px loss of terminal on the one
 * screen the operator was asking to make taller, and nothing about it looks
 * broken enough to notice in a diff.
 */
test("the arrow keys win the cascade against the tool row's text pills", () => {
  expect(stylesheet).toContain(".terminal-arrow-row button");
  expect(stylesheet.indexOf(".terminal-arrow-row button"))
    .toBeGreaterThan(stylesheet.indexOf(".mobile-terminal-key-heading button {"));
});

/**
 * Hiding the rail must also collapse the track it occupied.
 *
 * ⚠️ THIS SHIPPED BROKEN TO THE OPERATOR'S PHONE AND I MEASURED IT AFTERWARDS.
 * The phone shell is `grid-template-rows: auto minmax(0, 1fr)` — the rail in
 * row 1, the surface in row 2. `display: none` takes the rail out of the grid
 * FLOW, so the surface auto-placed into row 1 and was sized to its content
 * while the 1fr row below it stayed empty. Measured at 432x950: rows became
 * "18px 932px" and the surface got 18px, leaving 932px of blank page under the
 * composer. The operator's words were "this looks bad", and they were right.
 *
 * The test that passed while this was broken asserted the display rule and
 * nothing about the track, which is the whole lesson: a stylesheet assertion
 * cannot see layout, so the invariant has to be stated as a PAIR. Hide the
 * rail, collapse the row.
 */
test("collapses the shell to one row wherever the rail is hidden", () => {
  const hide = ".control-rail.terminal-focus.nav-tucked { display: none; }";
  const collapse = ".app-shell:has(> .control-rail.terminal-focus.nav-tucked) { grid-template-rows: minmax(0, 1fr); }";
  expect(stylesheet).toContain(hide);
  expect(stylesheet).toContain(collapse);
  // Same selector on both, so one cannot be narrowed without the other.
  expect(stylesheet.indexOf(collapse)).toBeGreaterThan(stylesheet.indexOf(hide));
});

/**
 * The handoff banner must not eat the phone terminal.
 *
 * ⚠️ MEASURED IN THE terminal-handoff FIXTURE AT 390x844, both before and after:
 *   control=owned      toolbar  0px  terminal 370px   (unchanged by this rule)
 *   control=elsewhere  toolbar 97px  terminal 273px   BEFORE
 *   control=elsewhere  toolbar 37px  terminal 333px   AFTER
 *
 * The operator photographed the before on 2026-09-12 — "the bottom's cut off and
 * I can't scroll down anymore". 97px is most of what the keys grid and the
 * navigation tuck recovered earlier that same night (329px -> 370px), handed
 * straight back the moment a SECOND VIEW exists, which is their ordinary
 * phone-plus-desktop pattern rather than an edge case.
 *
 * The cost was wrapping: the connected chip, Session details, the status
 * sentence and Resume Here each claimed a row at this width.
 */
test("keeps the terminal handoff banner to one row on a phone", () => {
  // nowrap is the whole mechanism: without it the row count, not the heights,
  // is what costs the terminal its space.
  expect(stylesheet).toContain(".terminal-toolbar:has(.terminal-resume-here) { flex-wrap: nowrap;");
  // Resume Here must survive the compaction — it is the only way back.
  expect(stylesheet).toContain(".terminal-toolbar .terminal-resume-here {");
  // And the two identifiers that were dropped must be dropped DELIBERATELY,
  // scoped to the banner, never to the ordinary toolbar.
  expect(stylesheet).toContain(".terminal-toolbar:has(.terminal-resume-here) .terminal-session-details { display: none; }");
  const scoped = stylesheet.indexOf(".terminal-toolbar:has(.terminal-resume-here)");
  expect(scoped).toBeGreaterThan(-1);
});

/**
 * One scale and one name each. There were 54 text sizes, half of them under
 * 12 pixels, and 17 colours went by two or three names.
 */
describe("text sizes and colour names", () => {
  const rules = stylesheet.replace(/\/\*[\s\S]*?\*\//g, "");

  test("every text size comes from the scale, and none is under 12 pixels", () => {
    const typed = [...rules.matchAll(/(?<![\w-])font-size:\s*([^;}]+)/g)]
      .map((match) => match[1].trim())
      .filter((size) => !/^(inherit|var\(--size-(xs|sm|md|lg|xl|hero)\)( !important)?)$/.test(size));
    expect(typed).toEqual([]);
    const scale = [...rules.matchAll(/--size-[a-z]+:\s*(?:clamp\()?([\d.]+)rem/g)].map((match) => Number(match[1]) * 16);
    expect(scale).toHaveLength(6);
    expect(Math.min(...scale)).toBe(12);
    // The browser draws an unstyled <small> under its parent's size.
    expect(rules).toContain("\nsmall { font-size: var(--size-xs); }");
  });

  test("no colour or corner is another name for one that exists", () => {
    const aliases = [...rules.matchAll(/^ {2}(--[a-z-]+):\s*var\((--[a-z-]+)\);/gm)].map((match) => match[1]);
    // The badge's ring follows honey in light and has its own value in dark.
    expect(aliases).toEqual(["--attention-badge-ring"]);
    const undefinedNames = [...rules.matchAll(/var\((--[a-z-]+)\)/g)].map((match) => match[1])
      .filter((name) => !new RegExp(`${name}:`).test(rules));
    expect([...new Set(undefinedNames)]).toEqual([]);
  });
});

/**
 * On a real Hive (2026-12-30) the state label kept its width and the name broke
 * anywhere to make room: "Arc / hite / ctur / e", and beside "Buzzing · decision
 * pending" no name at all and a list that scrolled sideways. The `worker-names`
 * harness surface shows the pixels; this pins the rules.
 */
test("a worker's state drops under its name rather than cutting it", () => {
  expect(stylesheet).toMatch(/\.worker-copy-heading \{[^}]*flex-wrap: wrap;/);
  expect(stylesheet).toMatch(/\.worker-copy-heading > \.worker-attention-label \{[^}]*flex: 0 1 auto;[^}]*max-width: 100%;/);
  expect(stylesheet).toMatch(/\.worker-name-line strong \{[^}]*overflow-wrap: break-word;/);
  expect(stylesheet).toMatch(/\.worker-list \{[^}]*grid-template-columns: minmax\(0, 1fr\);/);
});

/**
 * The terminal takes whatever the header leaves, so a header that grew by a
 * line would resize the worker's own screen each time the operator moved to
 * another worker (ADR 0356).
 */
test("the desktop worker header is one height whatever it says", () => {
  expect(stylesheet).toContain(".workspace-header:has(.worker-header) { height: 124px;");
  expect(stylesheet).toMatch(/\.worker-header-text \{[^}]*-webkit-line-clamp: 2;/);
  // What passes lies over the terminal instead of pushing it down.
  expect(stylesheet).toMatch(/\.terminal-toolbar-over \{ position: absolute;/);
});
