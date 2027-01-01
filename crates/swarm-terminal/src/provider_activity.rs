use serde::{Deserialize, Serialize};
use swarm_engine_types::ProviderKind;

use crate::TerminalSnapshot;

/// Provider activity derived from the canonical visible terminal surface.
///
/// This is deliberately separate from operator attention. The API combines this
/// provider-owned evidence with durable engagement and decision state.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderActivity {
    Active,
    Resting,
    AwaitingOperator,
    Unknown,
}

#[must_use]
pub fn classify_provider_activity(
    provider: ProviderKind,
    snapshot: &TerminalSnapshot,
) -> ProviderActivity {
    let mut parser = vt100::Parser::new(snapshot.rows, snapshot.columns, 0);
    parser.process(&snapshot.bytes);
    classify_visible_text(provider, &parser.screen().contents())
}

fn classify_visible_text(provider: ProviderKind, visible: &str) -> ProviderActivity {
    // A provider this build cannot launch has no screen worth reading, and
    // guessing from another provider's glyphs would be worse than admitting it.
    // Unknown is the honest answer and it already exists for exactly this.
    if provider == ProviderKind::Unsupported {
        return ProviderActivity::Unknown;
    }
    let normalized = visible.to_lowercase();

    // ⚠️ THE LIVE MENU IS CHECKED BEFORE active_signal, and the order is the
    // whole fix. Operator, 2026-09-12: "Rcg network was on a askuser prompt and
    // says buzzing. Still state detection problems on Mobile."
    //
    // A worker sitting on an AskUserQuestion read as ACTIVE, because a footer
    // still carrying an interrupt hint matched first and returned before the
    // menu was ever looked at. Buzzing is what the roster shows for Active, so
    // a worker waiting on the operator advertised itself as busy.
    //
    // ⚠️ AND WHY THIS ONE IS ANCHORED AT THE START OF THE LINE. A narrow
    // terminal truncates the END. Measured across this Hive's own journals, the
    // menu footer really does arrive cut:
    //     "Enter to select · Tab/Arrow keys to navigate · Esc to cancel"  26
    //     "Enter to select · Tab/Arrow keys to navigate · "                3
    //     "Enter to select · ↑/↓ to navigate · n to add "                  3
    //     "Enter to select ·↑/↓ to navigate · ctrl+g to "                  2
    // Every existing Claude branch keyed on "Esc to cancel", which is the part
    // truncation removes first, so on a phone they matched nothing. "Enter to
    // select" is at the start and survives all four.
    if provider == ProviderKind::ClaudeCode && claude_menu_is_open(visible) {
        return ProviderActivity::AwaitingOperator;
    }

    if active_signal(&normalized) {
        return ProviderActivity::Active;
    }
    if provider == ProviderKind::ClaudeCode
        && normalized.contains("esc to cancel")
        && (normalized.contains("enter to confirm")
            || visible
                .lines()
                .any(|line| is_choice_cursor('❯', line.trim())))
    {
        return ProviderActivity::AwaitingOperator;
    }

    let recent = visible
        .lines()
        .rev()
        .filter_map(|line| {
            let line = line.trim();
            (!line.is_empty()).then_some(line)
        })
        .take(10)
        .collect::<Vec<_>>();

    // A long Claude AskUser menu can scroll its selected first option off
    // screen. Require its current navigation footer and both numbered escape
    // options, rather than inventing a selected cursor or treating it as idle.
    // A returned composer below historical menu text does not satisfy this.
    if provider == ProviderKind::ClaudeCode
        && recent.first().is_some_and(|line| {
            line.starts_with("Enter to select")
                && line.contains("to navigate")
                && line.ends_with("Esc to cancel")
        })
        && recent
            .iter()
            .any(|line| is_numbered_choice(line) && line.ends_with("Type something."))
        && recent
            .iter()
            .any(|line| is_numbered_choice(line) && line.ends_with("Chat about this"))
    {
        return ProviderActivity::AwaitingOperator;
    }

    // A MENU, NOT A FOOTER. Codex renders at least three different prompts —
    // a command approval, an edit approval and an update notice — and their
    // wording does not agree: two end "Press enter to confirm or esc to
    // cancel" and the third ends "Press enter to continue". Keying on that
    // sentence would have matched the first two and silently missed the third.
    //
    // What every one of them shares is the SHAPE: a cursored numbered option
    // with siblings. A resting composer has the same leading glyph and no
    // numbered options at all, which is what keeps this from swallowing it.
    if let Some(cursor) = choice_cursor(provider)
        && recent.iter().any(|line| is_choice_cursor(cursor, line))
        && recent
            .iter()
            .filter(|line| is_numbered_choice(line))
            .count()
            >= 2
    {
        return ProviderActivity::AwaitingOperator;
    }

    // ⚠️ THE SPINNER LINE, BECAUSE THE FOOTER HINT CAN BE TRUNCATED AWAY. With
    // auto mode on, Claude's footer grows to "⏵⏵ auto mode on (shift+tab to
    // cycle) · esc to interrupt", and on an ordinary terminal width the right
    // edge cuts it to "· esc …" — before the "to" that `active_signal` needs.
    // Every worker running in auto mode therefore read as RESTING while it was
    // working. Operator, 2026-09-22, photographing the roster: "you're obviously
    // working and so is Scout. Yet what we're seeing is no state updates or
    // reflecting reality." Read off this Hive's own live screen at the moment
    // the roster said Resting: "✽ Baking… (8m 38s · ↓ 23.5k tokens)" above
    // "⏵⏵ auto mode on (shift+tab to cycle) · esc …".
    //
    // The spinner line is anchored at the LEFT, so the truncation that ate the
    // footer cannot remove the part that identifies it. Checked AFTER the menus,
    // so an open question still reads as waiting on the operator, and BEFORE
    // the idle prompt, because Claude keeps its input box on screen while it
    // works.
    //
    // ⚠️ AND THE FOOTER, BECAUSE THE SPINNER IS NOT ALWAYS ON SCREEN. The live
    // screen that proved the first version of this fix insufficient (a 48-column
    // phone, 2026-09-22) had no spinner in view at all: a menu left over from a
    // `/model` filled the top and the operator's queued message filled the
    // bottom. The one busy signal still showing was the footer, "⏵⏵ auto mode on
    // (shift+tab to cycle) · esc …". Measured across two days of this Hive's
    // terminal history, the segment after "cycle) ·" reads "esc to interrupt"
    // 14,687 times, "esc…" 8,050 and "esc …" 4,051 when working, and "← for
    // agents" or a truncation of it when not. No idle form begins with "esc".
    if provider == ProviderKind::ClaudeCode
        && (below_input_box(&recent).any(claude_footer_says_interruptible)
            || claude_spinner_on_screen(visible))
    {
        return ProviderActivity::Active;
    }

    if recent.iter().any(|line| idle_prompt(provider, line))
        || recent.iter().any(|line| idle_footer(provider, line))
    {
        // A resting prompt outranks a background shell. The turn has ended;
        // something it started has not.
        return ProviderActivity::Resting;
    }

    if background_work_on_screen(provider, visible).is_running() {
        return ProviderActivity::Active;
    }

    ProviderActivity::Unknown
}

/// What a finished turn left running, as the provider's own screen counts it.
///
/// The classifier deliberately lets a resting prompt outrank a background
/// shell — the turn HAS ended, and treating the worker as busy stalled the
/// whole Hive. But that collapses two situations an operator needs to tell
/// apart: a worker with nothing to do, and one that finished while a `gh run
/// watch` it started is still going. Both read "Resting", and the operator
/// reported exactly that confusion.
///
/// Reported separately rather than as another activity, so nothing that routes
/// work on activity has to learn a new case. Counted rather than flagged,
/// because the roster names what is running: "Buzzing · 2 shells".
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct BackgroundWork {
    pub shells: u16,
    pub monitors: u16,
    /// A dynamic workflow, which the provider names without a count.
    pub workflow: bool,
    /// Subagents, teammates and other kinds Claude lists in its own turn
    /// report (ADR 0123). The screen counts these only from a footer that
    /// totals its tasks, "2 background tasks", as what that total leaves over.
    pub others: u16,
}

impl BackgroundWork {
    #[must_use]
    pub fn is_running(self) -> bool {
        self.shells > 0 || self.monitors > 0 || self.workflow || self.others > 0
    }
}

impl From<crate::ProviderTurnBackground> for BackgroundWork {
    fn from(reported: crate::ProviderTurnBackground) -> Self {
        Self {
            shells: reported.shells,
            // Monitor tool watches: the "1 monitor still running" Claude shows.
            monitors: reported.watches,
            workflow: reported.workflows > 0,
            others: reported.others,
        }
    }
}

#[must_use]
pub fn background_work(provider: ProviderKind, snapshot: &TerminalSnapshot) -> BackgroundWork {
    let mut parser = vt100::Parser::new(snapshot.rows, snapshot.columns, 0);
    parser.process(&snapshot.bytes);
    background_work_on_screen(provider, &parser.screen().contents())
}

/// The provider is working on the operator's turn and must not be interrupted.
/// Whether a Claude choice menu is currently open and waiting.
///
/// The footer must be the BOTTOM-MOST content, which is what separates a live
/// menu from an answered one still scrolled up the screen: once answered,
/// Claude draws its composer below and this line is no longer last.
fn claude_menu_is_open(visible: &str) -> bool {
    ask_panel(visible).is_some() || framed_menu_is_open(visible)
}

/// The rows of Claude's question panel, from its question to its last option,
/// and its header, as Claude Code 2.1.358 draws it (ADR 0363):
///
/// ```text
/// ────────────────
///   Ask · Jar
///
///   Which jar?
///   ❯ 1. Amber
///        A warm one
///     2. Teal
///     3. Type something else
///
///   enter to select · esc to cancel
/// ```
///
/// A question of several rows has a `│` before each; one of a single row has
/// none. Its footer drops hints from the front as the terminal narrows, and
/// "esc to cancel" stays. Claude's other dialogs end the same way, so the
/// "Ask" header under the lowest rule is what makes it a question. That footer
/// is the last row only while the panel is open.
fn ask_panel(visible: &str) -> Option<(&str, Vec<&str>)> {
    let lines = visible.lines().map(str::trim).collect::<Vec<_>>();
    let footer = lines.iter().rposition(|line| !line.is_empty())?;
    if !lines[footer].ends_with("esc to cancel") {
        return None;
    }
    let header = lines[..footer].iter().rposition(|line| is_rule(line))? + 1;
    let named = lines[header].strip_prefix("Ask")?;
    let rows = lines[header + 1..footer]
        .iter()
        .copied()
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    ((named.starts_with(" · ") || named.starts_with("  "))
        && rows
            .iter()
            .any(|row| is_numbered_choice(without_cursor(row))))
    .then_some((lines[header], rows))
}

fn without_cursor(line: &str) -> &str {
    line.strip_prefix('❯').map_or(line, str::trim_start)
}

/// The same menu as Claude Code drew it before 2.1.358.
///
/// COMPATIBILITY: owned by this reader. It goes, with `open_menu_options` and
/// `open_menu_question`, once no Hive runs a Claude Code that draws it.
fn framed_menu_is_open(visible: &str) -> bool {
    let mut lines = visible
        .lines()
        .rev()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let footer_is_last = lines
        .next()
        .is_some_and(|line| line.starts_with("Enter to select") && line.contains("to navigate"));
    // ⚠️ A FOOTER ALONE IS NOT A MENU, and an existing test says so — the
    // options have to be there too. Numbered options are start-anchored like
    // the footer, so they survive the same truncation; the selected option and
    // its cursor may be scrolled off a short screen, which is why one numbered
    // sibling is enough and a cursor is not required.
    footer_is_last && lines.take(12).any(is_numbered_choice)
}

/// Claude's choice menu as one read of the screen showed it, kept so it can be
/// compared with a card (ADR 0134, ADR 0307).
///
/// Swarm presses Esc on the strength of a match, and hides a worker's
/// permission banner on it, so every doubt reads as no: a menu that is not
/// live, a question or an option scrolled off the screen, and a block that is
/// not this menu's own all fail to match. The cost of a false no is an answer
/// that waits and a banner that shows, which is what happened before.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClaudeMenu {
    visible: String,
}

impl ClaudeMenu {
    /// The live Claude choice menu on this screen, or nothing.
    #[must_use]
    pub fn read(snapshot: &TerminalSnapshot) -> Option<Self> {
        let mut parser = vt100::Parser::new(snapshot.rows, snapshot.columns, 0);
        parser.process(&snapshot.bytes);
        let visible = parser.screen().contents();
        claude_menu_is_open(&visible).then_some(Self { visible })
    }

    /// Whether the menu asks exactly `question`.
    ///
    /// THE WORDS, NOT THE LAYOUT (ADR 0134). Claude draws an `AskUserQuestion`
    /// question as a bordered block of "│ text" rows above its options, wrapped
    /// to the terminal's width, and wrapping drops the space at each break. The
    /// rows are rejoined and compared word for word, so the same question
    /// matches at any width and a reworded one never does.
    #[must_use]
    pub fn asks(&self, question: &str) -> bool {
        let shown = match ask_panel(&self.visible) {
            Some((_, rows)) => Some(
                rows.iter()
                    .take_while(|row| !is_numbered_choice(without_cursor(row)))
                    .map(|row| row.strip_prefix('│').unwrap_or(row))
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            None => open_menu_question(&self.visible),
        };
        shown.is_some_and(|shown| shown.split_whitespace().eq(question.split_whitespace()))
    }

    /// Whether the menu offers exactly `labels`, in their order, and nothing
    /// else but Claude's own "Type something" row (ADR 0307).
    ///
    /// An approval card has buttons and no question text. A worker that also
    /// asks it in its terminal words the question its own way and copies the
    /// buttons as the options, so the buttons are what identify it. Each
    /// option's words must be exactly its label's: a label that is only the
    /// start of an option, an option missing, one more, or the same ones in
    /// another order is a different question. A label wrapped over several
    /// rows is read across them; the text Claude draws under it starts on a
    /// row of its own.
    #[must_use]
    pub fn offers(&self, labels: &[String]) -> bool {
        let options = match ask_panel(&self.visible) {
            // Several questions draw a tab for each, and only one tab's options.
            Some((header, rows)) if header.starts_with("Ask · ") => {
                let first = rows
                    .iter()
                    .position(|row| is_numbered_choice(without_cursor(row)));
                first.and_then(|first| numbered_options(&rows[first..]))
            }
            Some(_) => None,
            None => open_menu_options(&self.visible),
        };
        let Some(options) = options else {
            return false;
        };
        if labels.is_empty() || options.len() < labels.len() {
            return false;
        }
        let (offered, rest) = options.split_at(labels.len());
        offered
            .iter()
            .zip(labels)
            .all(|(rows, label)| option_reads(rows, label))
            && match rest {
                [] => true,
                [free] => free
                    .first()
                    .is_some_and(|row| row.starts_with("Type something")),
                _ => false,
            }
    }
}

/// The live menu's options, each as its rows, numbered from 1 with none
/// missing, and only when the menu asks one question.
///
/// Read upward from the rule above "Chat about this" to the question's
/// bordered block. A menu of several questions draws a tab for each, and its
/// options are only the one tab's, so it is not read at all.
fn open_menu_options(visible: &str) -> Option<Vec<Vec<&str>>> {
    let lines = visible.lines().map(str::trim).collect::<Vec<_>>();
    let rule = lines.iter().rposition(|line| is_rule(line))?;
    let chat = lines[rule + 1..].iter().find(|line| !line.is_empty())?;
    if !(is_numbered_choice(chat) && chat.ends_with("Chat about this")) {
        return None;
    }
    let question = lines[..rule]
        .iter()
        .rposition(|line| line.starts_with('│'))?;
    let first_row = lines[..=question]
        .iter()
        .rposition(|line| !line.starts_with('│'))?;
    let tabs = lines[first_row];
    if tabs.matches(['☐', '☒', '✔']).count() > 1 || tabs.contains("Submit") {
        return None;
    }
    numbered_options(&lines[question + 1..rule])
}

/// Options numbered from 1 with none missing, each with the rows under it.
fn numbered_options<'a>(rows: &[&'a str]) -> Option<Vec<Vec<&'a str>>> {
    let mut options: Vec<Vec<&str>> = Vec::new();
    for line in rows {
        let line = without_cursor(line);
        if line.is_empty() {
            continue;
        }
        if is_numbered_choice(line) {
            let (number, text) = line.split_once('.')?;
            if number.parse::<usize>().ok()? != options.len() + 1 {
                return None;
            }
            options.push(vec![text.trim()]);
        } else {
            options.last_mut()?.push(line);
        }
    }
    Some(options)
}

fn is_rule(line: &str) -> bool {
    !line.is_empty() && line.chars().all(|glyph| glyph == '─')
}

/// Whether an option's first rows say exactly `label`, word for word.
fn option_reads(rows: &[&str], label: &str) -> bool {
    let label = label.split_whitespace().collect::<Vec<_>>();
    let mut read = Vec::new();
    for row in rows {
        read.extend(row.split_whitespace());
        if read == label {
            return true;
        }
        if read.len() >= label.len() {
            return false;
        }
    }
    false
}

/// The bordered question block nearest above the menu's footer, rejoined.
///
/// The search stops at the second rule above the footer: the first separates
/// the options from "Chat about this", the second is the menu's top border.
/// A block beyond it belongs to the transcript, not to this menu.
fn open_menu_question(visible: &str) -> Option<String> {
    let mut rows = Vec::new();
    let mut rules = 0;
    for line in visible.lines().rev().map(str::trim) {
        if let Some(text) = line.strip_prefix('│') {
            rows.push(text.trim());
        } else if !rows.is_empty() {
            break;
        } else if !line.is_empty() && line.chars().all(|glyph| glyph == '─') {
            rules += 1;
            if rules == 2 {
                return None;
            }
        }
    }
    if rows.is_empty() {
        return None;
    }
    rows.reverse();
    Some(rows.join(" "))
}

/// ⚠️ A PREFIX, because a narrow terminal truncates the END of the line.
///
/// Measured across this Hive's journals: "esc to interrupt" 4486, but also
/// "esc to interrup…" 104, "esc to interru…" 35, "esc to inter" 18,
/// "esc to interr…" 16, "esc to inte" 13, "esc to int" 8, "esc to inter…" 6,
/// "esc to int…" 5, "esc to interrup" 2. The old list matched the full phrase
/// and exactly one truncation, so 202 observations of a WORKING provider read
/// as not working — the same phone-width truncation, failing the other way.
fn active_signal(normalized: &str) -> bool {
    normalized.contains("esc to int")
        || normalized.contains("esc to sto")
        || normalized.contains("esc to …")
}

/// The rows beneath the input box's lower border, bottom first.
///
/// ⚠️ THIS IS WHERE THE FOOTER LIVES, AND WHY IT IS FOUND STRUCTURALLY. The
/// first version read only the bottom line, and a live 48-column screen had
/// "0% until auto-compact" UNDER the footer — so a working worker at phone width
/// would have been read from the wrong line. Everything Claude prints into the
/// transcript, including a quoted footer, sits ABOVE the input box; what is
/// below its last border is Claude's own chrome. Stopping at that border is what
/// keeps a worker that discusses the busy footer from being called busy.
fn below_input_box<'a>(recent: &'a [&'a str]) -> impl Iterator<Item = &'a str> {
    recent
        .iter()
        .copied()
        .take_while(|line| !line.starts_with('─'))
}

/// Whether a line of Claude's footer carries the interrupt hint, however cut.
fn claude_footer_says_interruptible(line: &str) -> bool {
    let Some((_, after)) = line.split_once("cycle)") else {
        return false;
    };
    let Some(hint) = after.trim_start().strip_prefix('·') else {
        return false;
    };
    hint.trim_start().to_lowercase().starts_with("esc")
}

/// Whether a spinner line is anywhere in the lower part of the screen.
///
/// ⚠️ AT COLUMN ZERO ONLY. Claude draws its spinner flush left; everything it
/// prints into the transcript — its own prose, quoted text, tool output — is
/// indented under a bullet or a gutter. Trimming leading space before looking
/// would let a transcript that QUOTES a spinner line read as one.
fn claude_spinner_on_screen(visible: &str) -> bool {
    visible
        .lines()
        .rev()
        .map(str::trim_end)
        .filter(|line| !line.is_empty())
        .take(24)
        .any(claude_spinner_is_running)
}

/// Claude's own working indicator: a spinner glyph, a verb in progress, then
/// the parenthesised elapsed time — "✽ Baking… (8m 38s · ↓ 23.5k tokens)".
///
/// ⚠️ THE ELLIPSIS AND THE PARENTHESIS ARE BOTH REQUIRED, and each rules out a
/// real line that is not work. A finished turn leaves "✻ Cogitated for 1s" or
/// "✻ Brewed for 3s · done 11:33 AM" — a past-tense verb with no ellipsis. Tool
/// progress inside the transcript looks like "⎿  Waiting…" — the right verb
/// shape, but under a different glyph and with no elapsed time after it. A
/// match on either would pin a finished worker Active, which the roster shows
/// as Buzzing and which defers every delivery to it.
///
/// The glyph set is Claude's spinner frames. A line that merely begins with
/// ordinary punctuation is not one.
fn claude_spinner_is_running(line: &str) -> bool {
    const SPINNER_FRAMES: [char; 7] = ['·', '✢', '✳', '✶', '✻', '✽', '*'];
    let mut characters = line.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    if !SPINNER_FRAMES.contains(&first) {
        return false;
    }
    let rest = characters.as_str().trim_start();
    let Some((verb, after)) = rest.split_once('…') else {
        return false;
    };
    !verb.is_empty() && verb.chars().all(char::is_alphabetic) && after.trim_start().starts_with('(')
}

/// Something the provider started is still running in the background.
///
/// Not the same as the provider being busy, and treating it as the same was
/// costly: a `gh run watch` left behind by a finished turn kept Queen reading
/// as active for as long as the run took. She showed as buzzing beside an idle
/// terminal, and every delivery to her was deferred the whole time.
///
/// It still counts as active when nothing says the prompt is resting, because
/// then there is no evidence the turn has ended.
///
/// ⚠️ THE FOOTER AS WELL AS THE BANNER. This read only the banner a turn ends
/// with, "✻ Worked for 34s · 1 shell still running", which belongs to the
/// moment the turn ended and need not be on screen. The footer under the input
/// box, "⏵⏵ auto mode on · 1 shell · ↓ to manage", is redrawn for as long as
/// the shell runs. Operator, 2026-10-22: "State shows resting when there are
/// shells running on a worker."
fn background_work_on_screen(provider: ProviderKind, visible: &str) -> BackgroundWork {
    match provider {
        ProviderKind::ClaudeCode => {
            let normalized = visible.to_lowercase();
            let recent = normalized
                .lines()
                .rev()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .take(10)
                .collect::<Vec<_>>();
            // Below the input box only, so a transcript that quotes a footer is
            // not read as one. With no border on screen there is no footer.
            let footer = if recent.iter().any(|line| line.starts_with('─')) {
                below_input_box(&recent).collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            // The larger of the two, not the sum: both count the same shells.
            let counted = |noun: &str| {
                let banner = normalized
                    .lines()
                    .filter_map(|line| still_running_count(line, noun))
                    .max();
                let in_footer = footer
                    .iter()
                    .filter_map(|line| footer_count(line, noun))
                    .max();
                banner.max(in_footer).unwrap_or(0)
            };
            let shells = counted("shell");
            let monitors = counted("monitor");
            // Running more than one kind, the footer gives a total instead:
            // "2 background tasks · ← 1 agent". The agent is one of the two.
            let total = footer
                .iter()
                .filter_map(|line| footer_total(line))
                .max()
                .unwrap_or(0);
            BackgroundWork {
                shells,
                monitors,
                workflow: normalized.contains("running dynamic workflow")
                    || normalized.contains(" background dynamic workflow")
                    || normalized.contains(" remote dynamic workflow"),
                others: total.saturating_sub(shells.saturating_add(monitors)),
            }
        }
        // Codex prints no background-work banner, and an unrecognised provider
        // emits nothing this build knows how to read. Unsupported is also
        // unreachable here via the early return in classify_visible_text, but
        // the arm is required for exhaustiveness.
        //
        // THE ALPHA THREE ARE UNCLASSIFIED ON PURPOSE, NOT UNFINISHED. None of
        // gemini, grok or opencode is installed on this machine, so every glyph
        // written here would be a guess at a TUI nobody has watched redraw. The
        // file already argues the case in classify_visible_text: guessing from
        // another provider's glyphs is worse than admitting ignorance.
        //
        // Falling through costs less than being wrong. With all three of these
        // functions false, classify_visible_text returns Unknown -- and Unknown
        // is handled correctly end to end: delivery treats it as deliverable and
        // the attention flags surface it, both settled deliberately in c53b5ab.
        // A WRONG arm has no such safety net: it pins a worker Active forever
        // and defers every delivery to it, invisibly.
        //
        // The generic active_signal above is provider-independent and still
        // catches the busy case for these three, because "esc to interrupt" and
        // "esc to stop" are near-universal among agent TUIs. So what is lost is
        // the resting/idle half, not the whole classification. That gap IS what
        // the alpha label in the UI is pointing at.
        //
        // To finish one: install its CLI, capture a real snapshot at rest and
        // mid-turn, and add the arms with a test built from that capture rather
        // than from documentation.
        ProviderKind::Codex
        | ProviderKind::Gemini
        | ProviderKind::Grok
        | ProviderKind::OpenCode
        | ProviderKind::Unsupported => BackgroundWork::default(),
    }
}

/// "2 shells still running", the banner a turn ends with, wherever it sits.
/// A count the banner spells out in words reads as one.
fn still_running_count(line: &str, noun: &str) -> Option<u16> {
    let words = line.split_whitespace().collect::<Vec<_>>();
    words.windows(4).find_map(|window| {
        let named = window[1];
        (window[2] == "still"
            && window[3].starts_with("running")
            && named.strip_suffix('s').unwrap_or(named) == noun)
            .then(|| window[0].parse().unwrap_or(1))
    })
}

/// "· 1 shell ·", one segment of the footer under the input box.
fn footer_count(line: &str, noun: &str) -> Option<u16> {
    line.split('·').find_map(|segment| {
        let words = segment.split_whitespace().collect::<Vec<_>>();
        let [count, named] = words.as_slice() else {
            return None;
        };
        (named.strip_suffix('s').unwrap_or(named) == noun)
            .then(|| count.parse().ok())
            .flatten()
    })
}

/// "· 2 background tasks ·", the footer's total of every kind running.
fn footer_total(line: &str) -> Option<u16> {
    line.split('·').find_map(|segment| {
        let words = segment.split_whitespace().collect::<Vec<_>>();
        let [count, kind, named] = words.as_slice() else {
            return None;
        };
        (*kind == "background" && named.strip_suffix('s').unwrap_or(named) == "task")
            .then(|| count.parse().ok())
            .flatten()
    })
}

fn idle_prompt(provider: ProviderKind, line: &str) -> bool {
    match provider {
        ProviderKind::ClaudeCode => line == "❯" || line.starts_with("❯ "),
        ProviderKind::Codex => line == "›" || line.starts_with("› "),
        // Unclassified rather than guessed -- see background_work_signal.
        ProviderKind::Gemini
        | ProviderKind::Grok
        | ProviderKind::OpenCode
        | ProviderKind::Unsupported => false,
    }
}

fn idle_footer(provider: ProviderKind, line: &str) -> bool {
    let line = line.to_lowercase();
    match provider {
        ProviderKind::ClaudeCode => {
            line.contains("? for shortcuts")
                || line.contains("← for agents")
                || line.contains("auto mode on")
                || line.contains("manual mode on")
        }
        ProviderKind::Codex => line.contains("? for shortcuts"),
        // Unclassified rather than guessed -- see background_work_signal.
        // "? for shortcuts" is tempting because two providers print it, and
        // that is exactly the reasoning that would pin a third one wrong.
        ProviderKind::Gemini
        | ProviderKind::Grok
        | ProviderKind::OpenCode
        | ProviderKind::Unsupported => false,
    }
}

/// The glyph a provider draws against the SELECTED item of a choice menu.
///
/// Returned per provider rather than matched globally because it is also the
/// composer prompt for at least one of them: Codex draws `›` both in front of
/// the input line and in front of the highlighted option. Only the second is a
/// question, and telling them apart is what [`is_choice_cursor`] is for.
///
/// `None` for the alpha providers because nobody has watched one draw a menu.
/// Their CLIs are not installed on this machine, so a glyph here would be a
/// guess wearing the same shape as a measurement.
fn choice_cursor(provider: ProviderKind) -> Option<char> {
    match provider {
        ProviderKind::ClaudeCode => Some('❯'),
        ProviderKind::Codex => Some('›'),
        ProviderKind::Gemini
        | ProviderKind::Grok
        | ProviderKind::OpenCode
        | ProviderKind::Unsupported => None,
    }
}

fn is_choice_cursor(cursor: char, line: &str) -> bool {
    line.strip_prefix(cursor)
        .is_some_and(|tail| is_numbered_choice(tail.trim_start()))
}

fn is_numbered_choice(line: &str) -> bool {
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    digits > 0 && line[digits..].starts_with('.')
}

/// Whether Claude has answered `/restart` as a command it does not have, which
/// is how it answers while the command is switched off (ADR 0125).
///
/// The line Claude draws, not the words anywhere on screen. A worker talking
/// about this very failure has them in its own prose, and reading that as
/// Claude's answer would turn in-place updates off for the whole Hive.
#[must_use]
pub fn claude_restart_unknown(snapshot: &TerminalSnapshot) -> bool {
    let mut parser = vt100::Parser::new(snapshot.rows, snapshot.columns, 0);
    parser.process(&snapshot.bytes);
    parser
        .screen()
        .contents()
        .lines()
        .any(|line| line.trim() == "● Unknown command: /restart")
}

#[cfg(test)]
mod tests {

    /// Operator, 2026-09-12: "Rcg network was on a askuser prompt and says
    /// buzzing. Still state detection problems on Mobile."
    ///
    /// A worker WAITING ON THE OPERATOR advertised itself as working, because a
    /// footer still carrying an interrupt hint matched `active_signal` and
    /// returned before the menu was ever considered. Buzzing is the roster's
    /// rendering of Active, so the one state that should shout for attention
    /// looked like the one that wants none.
    #[test]
    fn an_open_menu_beats_a_leftover_interrupt_hint() {
        let menu = concat!(
            "Do you want to proceed?\r\n",
            "❯ 1. Yes\r\n",
            "  2. No\r\n\r\n",
            "Enter to select · Tab/Arrow keys to navigate · Esc to cancel",
        );
        assert_eq!(
            classify_provider_activity(ProviderKind::ClaudeCode, &snapshot(menu)),
            ProviderActivity::AwaitingOperator,
        );
        // The reported screen: the same menu with an interrupt hint still on it.
        let with_hint = format!("esc to interrupt\r\n{menu}");
        assert_eq!(
            classify_provider_activity(ProviderKind::ClaudeCode, &snapshot(&with_hint)),
            ProviderActivity::AwaitingOperator,
            "a live menu is what the worker is doing; the stale hint is not"
        );
    }

    /// ⚠️ THE MOBILE HALF, and the reason the operator sees this on a phone and
    /// not on a desktop. A narrow terminal truncates the END of a line, so every
    /// check keyed on "Esc to cancel" — the part that goes first — matched
    /// nothing. These four footers are REAL, taken from this Hive's journals.
    #[test]
    fn a_truncated_menu_footer_is_still_a_menu() {
        for footer in [
            "Enter to select · Tab/Arrow keys to navigate · Esc to cancel",
            "Enter to select · Tab/Arrow keys to navigate · ",
            "Enter to select · ↑/↓ to navigate · n to add ",
            "Enter to select ·↑/↓ to navigate · ctrl+g to ",
        ] {
            let screen = format!("Pick one:\r\n❯ 1. First\r\n  2. Second\r\n\r\n{footer}");
            assert_eq!(
                classify_provider_activity(ProviderKind::ClaudeCode, &snapshot(&screen)),
                ProviderActivity::AwaitingOperator,
                "a phone-width footer is the same menu: {footer:?}"
            );
        }
    }

    /// The same truncation, failing the other way: a provider that IS working
    /// read as not working, because `active_signal` knew one truncated spelling
    /// out of ten. All of these are real observations from this Hive.
    #[test]
    fn a_truncated_interrupt_hint_still_means_working() {
        for hint in [
            "esc to interrupt",
            "esc to interrup…",
            "esc to interru…",
            "esc to interr…",
            "esc to inter…",
            "esc to int…",
            "esc to inter",
            "esc to inte",
            "esc to int",
        ] {
            assert_eq!(
                classify_provider_activity(
                    ProviderKind::ClaudeCode,
                    &snapshot(&format!("Working on it\r\n{hint}"))
                ),
                ProviderActivity::Active,
                "a working provider must not read as idle because its footer was cut: {hint:?}"
            );
        }
    }
    use super::*;

    /// An alpha provider reads Unknown, and Unknown is the safe answer.
    ///
    /// This is the assertion that keeps the "do not guess glyphs" decision
    /// honest. The danger of leaving the arms unwritten would be a worker pinned
    /// ACTIVE forever, because that defers every delivery to it invisibly. The
    /// classifier falls through to Unknown instead, which delivery and the
    /// attention flags both handle.
    #[test]
    fn an_alpha_provider_reads_unknown_rather_than_busy_forever() {
        // Another provider's resting prompt on screen. If any alpha arm
        // borrowed a glyph from Claude or Codex, this would read Resting.
        for provider in [
            ProviderKind::Gemini,
            ProviderKind::Grok,
            ProviderKind::OpenCode,
        ] {
            assert_eq!(
                classify_visible_text(provider, "❯\n› \n? for shortcuts"),
                ProviderActivity::Unknown,
                "{provider} must not borrow another provider's glyphs"
            );
            assert_eq!(
                classify_visible_text(provider, "some output nobody can classify"),
                ProviderActivity::Unknown,
                "{provider} is unclassified, which is Unknown rather than Active"
            );
        }
    }

    /// The generic busy signal still works for an alpha provider.
    ///
    /// So what the missing arms cost is the RESTING half, not the whole
    /// classification — "esc to interrupt" is near-universal among agent TUIs
    /// and is matched before any provider-specific branch.
    #[test]
    fn an_alpha_provider_is_still_seen_working_by_the_generic_signal() {
        for provider in [
            ProviderKind::Gemini,
            ProviderKind::Grok,
            ProviderKind::OpenCode,
        ] {
            assert_eq!(
                classify_visible_text(provider, "thinking... esc to interrupt"),
                ProviderActivity::Active,
                "{provider} mid-turn must not read as idle"
            );
        }
    }

    /// Measured 2026-10-26 on six workers asked onto 2.1.311: Claude drew this
    /// line, and the same text in a worker's own words is not Claude's answer.
    #[test]
    fn claudes_unknown_command_line_is_its_answer_and_prose_is_not() {
        assert!(super::claude_restart_unknown(&snapshot(
            "  you restart.\r\n\r\n✻ Churned for 1m 21s\r\n\r\n● Unknown command: /restart\r\n\r\n❯ "
        )));
        assert!(!super::claude_restart_unknown(&snapshot(
            "● Each ask got \"Unknown command: /restart\" back.\r\n\r\n❯ "
        )));
        assert!(!super::claude_restart_unknown(&snapshot(
            "❯ /restart\r\n  ⎿  Can't restart while Remote Control is connected.\r\n❯ "
        )));
    }

    fn snapshot(text: &str) -> TerminalSnapshot {
        let mut state = crate::CanonicalTerminalState::new(
            crate::JournalLimits::new(64, 64 * 1024),
            crate::TerminalSize::new(24, 100),
        );
        state.push(text.as_bytes().to_vec());
        state.snapshot()
    }

    const JAR: &str = "Which fictional jar should hold the spare buttons this week?";

    /// A question's rows drawn the way Claude draws them: a dim border, each
    /// word placed with a cursor move, wrapped at `width` columns.
    fn drawn_question(question: &str, width: usize) -> String {
        use std::fmt::Write as _;

        let mut rows: Vec<Vec<&str>> = vec![Vec::new()];
        let mut used = 0;
        for word in question.split_whitespace() {
            if used > 0 && used + 1 + word.len() > width {
                rows.push(Vec::new());
                used = 0;
            }
            used += usize::from(used > 0) + word.len();
            rows.last_mut().unwrap().push(word);
        }
        let mut drawn = String::new();
        for row in rows {
            drawn.push_str("\x1b[2m│\x1b[3G\x1b[22m");
            let mut column = 3;
            for (index, word) in row.iter().enumerate() {
                if index > 0 {
                    let _ = write!(drawn, "\x1b[{column}G");
                }
                drawn.push_str(word);
                column += word.len() + 1;
            }
            drawn.push_str("\r\n");
        }
        drawn
    }

    /// A live `AskUserQuestion` menu around already drawn question rows.
    fn claude_menu(question_rows: &str) -> String {
        format!(
            "● Fictional earlier work.\r\n\r\n────────────────────\r\n ☐ Jar \r\n{question_rows}\
             ❯ 1. Amber\r\n     Holds the most.\r\n  2. Teal\r\n  3. Type something.\r\n\
             ────────────────────\r\n  4. Chat about this\r\n\r\n\
             Enter to select · ↑/↓ to navigate · Esc to cancel"
        )
    }

    /// ADR 0134: Swarm closes a question the operator answered in Needs you
    /// only when the menu on screen asks it in the same words. Claude wraps
    /// the question and drops the space at each break, so words are compared,
    /// not rows.
    #[test]
    fn an_open_menu_is_recognised_by_its_question_at_any_width() {
        for width in [80, 30, 12] {
            let screen = snapshot(&claude_menu(&drawn_question(JAR, width)));
            assert!(asks(&screen, JAR), "width {width}");
            assert!(!asks(
                &screen,
                "Which fictional jar should hold the spare buttons today?"
            ));
            assert!(!asks(
                &screen,
                "Which fictional jar should hold the spare buttons"
            ));
        }
    }

    /// Every doubt reads as no, because a yes presses Esc on a worker's screen.
    #[test]
    fn a_question_that_is_not_the_live_menus_own_is_never_matched() {
        let menu = claude_menu(&drawn_question(JAR, 30));
        // Answered: Claude draws its composer below, so the footer is not last.
        let answered = format!("{menu}\r\n● Answered.\r\n────\r\n❯ \r\n────");
        assert!(!asks(&snapshot(&answered), JAR));
        // No footer: not a live menu.
        let cut = menu.rsplit_once("\r\n\r\nEnter").unwrap().0;
        assert!(!asks(&snapshot(cut), JAR));
        // A different live question, with ours still in the transcript above.
        let lid = "Which fictional lid fits?";
        let other = format!(
            "{}{}",
            drawn_question(JAR, 80),
            claude_menu(&drawn_question(lid, 30))
        );
        assert!(asks(&snapshot(&other), lid));
        assert!(!asks(&snapshot(&other), JAR));
        // The live menu's own question scrolled away: the search stops at the
        // menu's top border instead of reading ours out of the transcript.
        let scrolled = format!("{}{}", drawn_question(JAR, 80), claude_menu(""));
        assert!(!asks(&snapshot(&scrolled), JAR));
        // An empty screen asks nothing.
        assert!(!asks(&snapshot(""), JAR));
    }

    fn asks(screen: &TerminalSnapshot, question: &str) -> bool {
        ClaudeMenu::read(screen).is_some_and(|menu| menu.asks(question))
    }

    fn offers(screen: &str, labels: &[&str]) -> bool {
        let labels = labels
            .iter()
            .map(|label| (*label).to_owned())
            .collect::<Vec<_>>();
        ClaudeMenu::read(&snapshot(screen)).is_some_and(|menu| menu.offers(&labels))
    }

    /// Claude Code 2.1.358's panel, as read off its own screen.
    fn panel(header: &str, body: &str, footer: &str) -> String {
        let rows = body.trim_matches('\n').replace('\n', "\r\n");
        format!(
            "❯ Fictional earlier words.\r\n\r\n────────────────────\r\n  {header}\r\n\r\n\
             {rows}\r\n\r\n  {footer}"
        )
    }

    const WIDE: &str = "↑/↓ to navigate · enter to select · esc to cancel";

    fn jar_panel() -> String {
        let body = "
  Which fictional jar should hold the spare buttons this week?
  ❯ 1. Amber (Recommended)
       A warm one
    2. Teal
       A cool one
    3. Type something else";
        panel("Ask · Jar", body, WIDE)
    }

    /// The operator, 2027-01-01: a card answered in Needs you left "the
    /// terminal still stuck in an askuser prompt". Claude had redrawn its menu
    /// and Swarm no longer read one at all.
    #[test]
    fn the_redrawn_question_panel_is_read_wide_and_narrow() {
        let labels = ["Amber (Recommended)", "Teal"];
        assert!(asks(&snapshot(&jar_panel()), JAR));
        assert!(offers(&jar_panel(), &labels));
        assert_eq!(
            classify_provider_activity(ProviderKind::ClaudeCode, &snapshot(&jar_panel())),
            ProviderActivity::AwaitingOperator
        );

        let body = "
  │ Which fictional jar
  │ should hold the spare
  │ buttons this week?
  ❯ 1. Yes: send the
       fictional parcel,
       then mark it sent
       One send.
    2. Not now
    3. Type something else";
        for footer in ["enter to select · esc to cancel", "esc to cancel"] {
            let narrow = panel("Ask · Jar", body, footer);
            assert!(asks(&snapshot(&narrow), JAR), "{footer}");
            assert!(offers(
                &narrow,
                &[
                    "Yes: send the fictional parcel, then mark it sent",
                    "Not now"
                ]
            ));
        }
    }

    #[test]
    fn a_redrawn_panel_of_several_questions_or_choices_is_known_by_its_words_alone() {
        let body = "
  Which fictional jar should hold the spare buttons this week?
  ❯ 1. Amber
       Warm
    2. Teal
       Cool
    3. Type something else";
        let tabs = panel(
            "Ask  Jar   Shelf   Submit",
            body,
            "↑/↓ to navigate · ←/→ to switch · enter to select · esc to cancel",
        );
        assert!(asks(&snapshot(&tabs), JAR));
        assert!(!offers(&tabs, &["Amber", "Teal"]));

        let body = "
  Which fictional jar should hold the spare buttons this week?
  ❯ 1. [ ] Amber
           Warm
    2. [ ] Teal
           Cool
    3. [ ] Type something else
       Submit";
        let several = panel(
            "Ask · Jar",
            body,
            "↑/↓ to navigate · space to toggle · esc to cancel",
        );
        assert!(asks(&snapshot(&several), JAR));
        assert!(!offers(&several, &["Amber", "Teal"]));
    }

    /// Every doubt reads as no here too, because a yes presses Esc.
    #[test]
    fn a_redrawn_panel_that_is_not_the_cards_own_is_never_matched() {
        let whole = jar_panel();
        assert!(!asks(
            &snapshot(&whole),
            "Which fictional jar should hold the spare buttons today?"
        ));
        assert!(!offers(&whole, &["Amber", "Teal"]));
        assert!(!offers(&whole, &["Teal", "Amber (Recommended)"]));
        assert!(!offers(&whole, &["Amber (Recommended)"]));
        // Answered: the composer is drawn below.
        let answered = format!("{whole}\r\n● Done.\r\n────\r\n❯ \r\n────");
        assert!(!asks(&snapshot(&answered), JAR));
        // Its header scrolled off, so nothing says it is a question.
        let cut = whole.replace("  Ask · Jar\r\n", "");
        assert!(ClaudeMenu::read(&snapshot(&cut)).is_none());
        // Another of Claude's own dialogs, which ends the same way.
        let dialog = panel(
            "Teach auto mode about your environment?",
            "  ❯ 1. Yes\n    2. Not now\n    3. Don't show again",
            "enter to confirm · esc to cancel",
        );
        assert!(ClaudeMenu::read(&snapshot(&dialog)).is_none());
        // Ours in the transcript above another live question.
        let other = panel(
            "Ask · Lid",
            "  Which fictional lid fits?\n  ❯ 1. Flat\n    2. Domed\n    3. Type something else",
            WIDE,
        );
        let other = format!("{whole}\r\n{other}");
        assert!(asks(&snapshot(&other), "Which fictional lid fits?"));
        assert!(!asks(&snapshot(&other), JAR));
    }

    const PARCEL: &str = "May I send the fictional parcel to the depot?";

    /// A live one-question menu offering `options` under `tabs`, drawn as
    /// Claude draws them. An option's later lines are drawn under it, as its
    /// description or the rest of a wrapped label.
    fn menu_offering(tabs: &str, options: &[&str]) -> String {
        use std::fmt::Write as _;

        let mut rows = String::new();
        for (index, option) in options.iter().enumerate() {
            let cursor = if index == 0 { "❯ " } else { "  " };
            let mut lines = option.split('\n');
            let _ = write!(rows, "{cursor}{}. {}\r\n", index + 1, lines.next().unwrap());
            for line in lines {
                let _ = write!(rows, "     {line}\r\n");
            }
        }
        format!(
            "● Fictional earlier work.\r\n\r\n────────────────────\r\n {tabs} \r\n{}{rows}  {}. Type something.\r\n\
             ────────────────────\r\n  {}. Chat about this\r\n\r\n\
             Enter to select · ↑/↓ to navigate · Esc to cancel",
            drawn_question(PARCEL, 60),
            options.len() + 1,
            options.len() + 2,
        )
    }

    /// ADR 0307: an approval card has no question text, so the worker's own
    /// menu for it is known by its options, which are the card's buttons.
    #[test]
    fn a_menu_offering_exactly_a_cards_buttons_is_recognised() {
        let card = [
            "Yes: send the fictional parcel, then mark it sent",
            "Not now",
        ];
        let described = menu_offering(
            "☐ Send",
            &[
                "Yes: send the fictional parcel, then mark it sent\nOne send, then marked done.",
                "Not now\nNothing is written.",
            ],
        );
        assert!(offers(&described, &card));
        // A label wrapped over two rows is read across them.
        let wrapped = menu_offering(
            "☐ Send",
            &[
                "Yes: send the fictional parcel,\nthen mark it sent",
                "Not now",
            ],
        );
        assert!(offers(&wrapped, &card));
        // The same menu still answers to its question's words.
        assert!(asks(&snapshot(&described), PARCEL));
    }

    /// Every doubt reads as no, because a yes presses Esc on a worker's screen
    /// and hides its banner.
    #[test]
    fn a_menu_offering_anything_but_exactly_a_cards_buttons_is_not_recognised() {
        let card = ["Yes", "Not now"];
        let menu = |options: &[&str]| menu_offering("☐ Send", options);
        // A label that only starts an option.
        assert!(!offers(&menu(&["Yes, and more", "Not now"]), &card));
        assert!(!offers(&menu(&["Yes", "Not now"]), &["Ye", "Not now"]));
        // One more option of the worker's own, one fewer, another order.
        assert!(!offers(&menu(&["Yes", "Not now", "Maybe"]), &card));
        assert!(!offers(&menu(&["Yes"]), &card));
        assert!(!offers(&menu(&["Not now", "Yes"]), &card));
        // No buttons at all.
        assert!(!offers(&menu(&["Yes", "Not now"]), &[]));
        // A menu of several questions shows one tab's options only.
        let tabs = menu_offering("←  ☐ Send  ☐ Where  ✔ Submit  →", &["Yes", "Not now"]);
        assert!(!offers(&tabs, &card));
        // The first option scrolled off the screen.
        let whole = menu(&["Yes", "Not now"]);
        let cropped = whole.replace("❯ 1. Yes\r\n", "");
        assert!(!offers(&cropped, &card));
        // Answered: Claude draws its composer below, so the menu is not live.
        let answered = format!("{whole}\r\n● Answered.\r\n────\r\n❯ \r\n────");
        assert!(!offers(&answered, &card));
        assert!(offers(&whole, &card));
    }

    /// ⚠️ THE REPORTED SCREEN, read off this Hive at the moment the roster
    /// showed a working worker as Resting (2026-09-22). Auto mode lengthens the
    /// footer, the terminal cuts "esc to interrupt" to "esc …", and the only
    /// busy signal Swarm read was gone.
    #[test]
    fn an_auto_mode_worker_whose_interrupt_hint_was_truncated_is_still_working() {
        let screen = "● Bash(cargo test --workspace)\n  ⎿  Waiting…\n\n✽ Baking… (8m 38s · ↓ 23.5k tokens)\n\n────────────────────\n❯ \n────────────────────\n  ⏵⏵ auto mode on (shift+tab to cycle) · esc …";
        assert_eq!(
            classify_visible_text(ProviderKind::ClaudeCode, screen),
            ProviderActivity::Active
        );
    }

    /// ⚠️ THE SCREEN THAT PROVED THE SPINNER ALONE WAS NOT ENOUGH, rendered at
    /// its real size (48 x 36, a phone owning the geometry) at a moment the
    /// roster said Resting while this worker was running a command. No spinner
    /// is in view: a leftover `/model` menu fills the top and the operator's
    /// queued message fills the bottom. Only the footer still says "working".
    #[test]
    fn a_working_screen_with_no_spinner_in_view_is_read_from_its_footer() {
        let screen = [
            "     4. Sonnet                   Sonnet 5 ·",
            "                                 Efficient for",
            "  ◐ Medium effort (default) ←/→ to adjust",
            "  Enter to set as default · s to use this",
            "  session only · Esc to cancel",
            "",
            "❯ /task Check the performance of switching",
            "  between workers and mobile. It's back to",
            "  taking a couple of seconds for the socket to",
            "  reconnect, which is weird since I'm not",
            "  minimizing the app.",
            "  ctrl+x ctrl+s to send now",
            "──────────────────── Task system gaps analysis ─",
            "❯\u{a0}Press up to edit queued messages",
            "────────────────────────────────────────────────",
            "  ⏵⏵ auto mode on (shift+tab to cycle) · esc …",
        ]
        .join("\n");
        assert_eq!(
            classify_visible_text(ProviderKind::ClaudeCode, &screen),
            ProviderActivity::Active
        );
        // And with the status line a 48-column screen shows BENEATH the footer,
        // which a bottom-line-only reading got wrong.
        let screen = format!("{screen}\n                         0% until auto-compact");
        assert_eq!(
            classify_visible_text(ProviderKind::ClaudeCode, &screen),
            ProviderActivity::Active
        );
    }

    /// ⚠️ A WORKER THAT TALKS ABOUT THE BUSY FOOTER IS NOT BUSY. This fix's own
    /// transcript quotes it verbatim; reading any row but the bottom one would
    /// call a resting worker working the moment it scrolled past its notes.
    #[test]
    fn a_transcript_quoting_the_busy_footer_does_not_make_an_idle_worker_busy() {
        let screen = "● The footer read:\n    ⏵⏵ auto mode on (shift+tab to cycle) · esc …\n  and that was the bug.\n\n────────────\n❯ \n────────────\n  ⏵⏵ auto mode on (shift+tab to cycle) · ← for agents";
        assert_ne!(
            classify_visible_text(ProviderKind::ClaudeCode, screen),
            ProviderActivity::Active
        );
    }

    /// Nor does quoting a spinner line: Claude draws the real one at column zero
    /// and indents everything it prints into the transcript.
    #[test]
    fn a_transcript_quoting_a_spinner_does_not_make_an_idle_worker_busy() {
        let screen = "● It showed:\n  ✽ Baking… (8m 38s · ↓ 23.5k tokens)\n\n✻ Cogitated for 2s\n\n❯ \n  ⏵⏵ auto mode on (shift+tab to cycle) · ← for agents";
        assert_ne!(
            classify_visible_text(ProviderKind::ClaudeCode, screen),
            ProviderActivity::Active
        );
    }

    /// Every busy footer form measured across two days of this Hive's history.
    #[test]
    fn every_measured_busy_footer_reads_as_working_and_no_idle_one_does() {
        for busy in [
            "  ⏵⏵ auto mode on (shift+tab to cycle) · esc to interrupt · ← for agents",
            "  ⏵⏵ auto mode on (shift+tab to cycle) · esc…",
            "  ⏵⏵ auto mode on (shift+tab to cycle) · esc …",
        ] {
            assert!(
                super::claude_footer_says_interruptible(busy.trim()),
                "{busy}"
            );
        }
        for idle in [
            "  ⏵⏵ auto mode on (shift+tab to cycle) · ← for agents",
            "  ⏵⏵ auto mode on (shift+tab to cycle) · ← fo…",
            "  ⏵⏵ auto mode on (shift+tab to cycle) · 1 feedback",
            "  ⏵⏵ auto mode on (shift+tab to cycle)",
        ] {
            assert!(
                !super::claude_footer_says_interruptible(idle.trim()),
                "{idle}"
            );
        }
    }

    /// Hooks running before a tool are work too, and Claude says so on the
    /// spinner line rather than in the footer.
    #[test]
    fn a_spinner_reporting_hooks_is_working() {
        let screen = "✽ Baking… (running PreToolUse hooks… 0/2 · 8m 38s)\n\n❯ \n  ⏵⏵ auto mode on (shift+tab to cycle) · esc …";
        assert_eq!(
            classify_visible_text(ProviderKind::ClaudeCode, screen),
            ProviderActivity::Active
        );
    }

    /// The finished turn from the operator's own screenshot. A past-tense verb
    /// with no ellipsis is a summary, not a spinner, and reading it as work
    /// would pin a resting worker Buzzing and defer every delivery to it.
    #[test]
    fn a_finished_turn_summary_is_not_a_spinner() {
        let screen = "● Got it — I'm here. What do you need?\n\n✻ Cogitated for 1s · done 1:38 PM\n\n────────────────────\n❯ \n────────────────────\n  ⏵⏵ auto mode on (shift+tab to cycle) · ← for agents";
        assert_ne!(
            classify_visible_text(ProviderKind::ClaudeCode, screen),
            ProviderActivity::Active
        );
    }

    /// Tool progress has the verb shape but not the glyph or the elapsed time.
    #[test]
    fn transcript_tool_progress_is_not_a_spinner() {
        assert!(!super::claude_spinner_is_running("⎿  Waiting…"));
        assert!(!super::claude_spinner_is_running(
            "✻ Brewed for 3s · done 11:33 AM"
        ));
        assert!(!super::claude_spinner_is_running("· Waiting on review"));
        assert!(super::claude_spinner_is_running(
            "✶ Mustering… (1s · ↓ 2 tokens)"
        ));
        assert!(super::claude_spinner_is_running(
            "· Testing… (2s · thinking)"
        ));
    }

    #[test]
    fn claude_completion_above_a_returned_prompt_is_resting() {
        let activity = classify_provider_activity(
            ProviderKind::ClaudeCode,
            &snapshot(
                "✻ Sautéed for 58s\r\n\r\n❯ \r\nmanual mode on · ? for shortcuts · ← for agents",
            ),
        );
        assert_eq!(activity, ProviderActivity::Resting);
    }

    /// Work that can be interrupted outranks a prompt; work left running behind
    /// one does not.
    ///
    /// This reverses half of a deliberate earlier rule, which held that a
    /// background monitor kept the provider active even with a prompt on
    /// screen. Measured cost of that rule on 2026-08-23: Queen finished a turn,
    /// left a `gh run watch` running, and read as busy for as long as the run
    /// took — showing as buzzing beside an idle terminal while every delivery to
    /// her was deferred and then surfaced in "Needs you" as work waiting behind
    /// a prompt that was not there.
    ///
    /// Writing to her in that state is safe: the composer is empty, the prompt
    /// is resting, and the background shell keeps running regardless.
    #[test]
    fn interruptible_work_outranks_a_prompt_and_a_background_monitor_does_not() {
        assert_eq!(
            classify_provider_activity(
                ProviderKind::ClaudeCode,
                &snapshot("✻ Verifying… · esc to interrupt\r\n❯ ")
            ),
            ProviderActivity::Active
        );

        assert_eq!(
            classify_provider_activity(
                ProviderKind::ClaudeCode,
                &snapshot("✻ Sautéed for 2m · 1 monitor still running\r\nauto mode on\r\n❯ ")
            ),
            ProviderActivity::Resting,
            "the turn has ended; something it started has not"
        );
    }

    #[test]
    fn claude_choice_menu_is_awaiting_operator() {
        let activity = classify_provider_activity(
            ProviderKind::ClaudeCode,
            &snapshot(
                "Choose an approach:\r\n❯ 1. Continue\r\n  2. Change course\r\n  3. Cancel\r\nEsc to cancel",
            ),
        );
        assert_eq!(activity, ProviderActivity::AwaitingOperator);
    }

    #[test]
    fn cropped_claude_ask_user_menu_keeps_its_question_identity() {
        // Fictional wording; real observed 80x24 shape. The selected first
        // option and its cursor are above the visible viewport.
        let menu = concat!(
            "continued explanation of the first option\r\n",
            "  2. Use the existing fixture\r\n",
            "     Check the fictional identifier.\r\n",
            "  3. Hold the test\r\n",
            "  4. Type something.\r\n",
            "────────────────────────\r\n",
            "  5. Chat about this\r\n\r\n",
            "Enter to select · ↑/↓ to navigate · Esc to cancel",
        );
        assert_eq!(
            classify_provider_activity(ProviderKind::ClaudeCode, &snapshot(menu)),
            ProviderActivity::AwaitingOperator,
        );
        assert_eq!(
            classify_provider_activity(ProviderKind::Codex, &snapshot(menu)),
            ProviderActivity::Unknown,
        );
        assert_eq!(
            classify_provider_activity(
                ProviderKind::ClaudeCode,
                &snapshot(&format!("{menu}\r\n❯ \r\nauto mode on")),
            ),
            ProviderActivity::Resting,
            "a historical menu above a returned composer is not a current question",
        );
        assert_eq!(
            classify_provider_activity(
                ProviderKind::ClaudeCode,
                &snapshot("Enter to select · ↑/↓ to navigate · Esc to cancel"),
            ),
            ProviderActivity::Unknown,
            "a footer alone is insufficient evidence of AskUser",
        );
    }

    #[test]
    fn wrapped_claude_confirmation_footer_is_awaiting_operator() {
        let activity = classify_provider_activity(
            ProviderKind::ClaudeCode,
            &snapshot(
                "Quick safety check:\r\n❯\r\n1.\r\nYes, I trust this folder\r\n2.\r\nNo, exit\r\nEnter to confirm · Esc to cancel",
            ),
        );
        assert_eq!(activity, ProviderActivity::AwaitingOperator);
    }

    /// `AwaitingOperator` is Claude-only, and every other provider reads `Unknown`.
    ///
    /// This is not a complaint about the classifier — Unknown is the honest
    /// answer, and guessing another provider's glyphs would be worse. It is
    /// pinned because of what READS the answer: any predicate that treats
    /// "not mid-turn" as "safe to stop" turns this honest Unknown into a
    /// confident "idle", and would stop a worker sitting at a permission
    /// prompt. Measured, so a later change to the arms shows up here rather
    /// than inside a safety check.
    /// Every one of these is transcribed from a live `codex` session captured
    /// in a PTY on 2026-09-01 and replayed through this classifier.
    ///
    /// The three prompts do NOT share a footer — two say "Press enter to
    /// confirm or esc to cancel" and the update notice says "Press enter to
    /// continue". That is why the discriminator is the menu shape and not the
    /// sentence: keying on the sentence would have passed the two approvals
    /// and silently missed the third.
    #[test]
    fn a_real_codex_command_approval_awaits_the_operator() {
        let screen = concat!(
            "• Running mkdir -p /tmp/probe-dir-two\r\n",
            "  Would you like to run the following command?\r\n",
            "  Environment: local\r\n",
            "  $ mkdir -p /tmp/probe-dir-two\r\n",
            "› 1. Yes, proceed (y)\r\n",
            "  2. Yes, and don't ask again for commands that start with `mkdir` (p)\r\n",
            "  3. No, and tell Codex what to do differently (esc)\r\n",
            "  Press enter to confirm or esc to cancel",
        );
        assert_eq!(
            classify_provider_activity(ProviderKind::Codex, &snapshot(screen)),
            ProviderActivity::AwaitingOperator
        );
    }

    #[test]
    fn a_real_codex_edit_approval_awaits_the_operator() {
        let screen = concat!(
            "• Added /tmp/probe-note.txt (+1 -0)\r\n",
            "    1 +hello\r\n",
            "  Would you like to make the following edits?\r\n",
            "› 1. Yes, proceed (y)\r\n",
            "  2. Yes, and don't ask again for these files (a)\r\n",
            "  3. No, and tell Codex what to do differently (esc)\r\n",
            "  Press enter to confirm or esc to cancel",
        );
        assert_eq!(
            classify_provider_activity(ProviderKind::Codex, &snapshot(screen)),
            ProviderActivity::AwaitingOperator
        );
    }

    /// The prompt that proves the footer is not the discriminator.
    #[test]
    fn a_real_codex_update_notice_awaits_the_operator() {
        let screen = concat!(
            "  ✨ Update available! 0.147.0 -> 0.152.0\r\n",
            "  Release notes: https://github.com/openai/codex/releases/latest\r\n",
            "› 1. Update now (runs `npm install -g @openai/codex`)\r\n",
            "  2. Skip\r\n",
            "  3. Skip until next version\r\n",
            "  Press enter to continue",
        );
        assert_eq!(
            classify_provider_activity(ProviderKind::Codex, &snapshot(screen)),
            ProviderActivity::AwaitingOperator,
            "no confirm/cancel footer here — the menu shape is what identifies it"
        );
    }

    /// THE NEGATIVE, AND IT IS THE ONE THAT MATTERS.
    ///
    /// Delivery submits to a worker only while it reads Resting, so a
    /// discriminator that made any Codex screen non-Resting would stop work
    /// reaching Codex workers entirely and silently — presenting as "nothing
    /// is being assigned" rather than as a bug. A real composer carries the
    /// same leading `›` as the menu cursor and must still rest.
    #[test]
    fn a_real_codex_composer_still_rests() {
        let screen = concat!(
            "  Tip: Use /skills to list available skills or ask Codex to use one.\r\n",
            "• You have 1 usage limit reset available. Run /usage to use one.\r\n",
            "› Summarize recent commits\r\n",
            "  gpt-5.6-sol medium · ~/projects/personal/swarm-next",
        );
        assert_eq!(
            classify_provider_activity(ProviderKind::Codex, &snapshot(screen)),
            ProviderActivity::Resting,
            "the composer glyph is the menu glyph; only the numbered options differ"
        );
    }

    /// A menu is only recognised through the glyph its own provider draws.
    ///
    /// Claude's `❯` on a Codex screen means nothing, and vice versa, so the
    /// same menu is Unknown to everyone who does not own that cursor. The
    /// alpha providers own none, deliberately: their CLIs are not installed
    /// here, nobody has watched one draw a menu, and Unknown is the honest
    /// answer until somebody has.
    ///
    /// It is pinned because of what READS the answer. Unknown is uncertain and
    /// consumers can route on it; the danger is a confident wrong answer, which
    /// is exactly what Codex used to give here.
    #[test]
    fn a_menu_is_unknown_to_a_provider_that_does_not_draw_that_cursor() {
        let claude_menu =
            "Allow this command?\r\n❯ 1. Yes\r\n2. No\r\nEnter to confirm · Esc to cancel";

        assert_eq!(
            classify_provider_activity(ProviderKind::ClaudeCode, &snapshot(claude_menu)),
            ProviderActivity::AwaitingOperator
        );

        for provider in [
            ProviderKind::Codex,
            ProviderKind::Gemini,
            ProviderKind::Grok,
            ProviderKind::OpenCode,
        ] {
            assert_eq!(
                classify_provider_activity(provider, &snapshot(claude_menu)),
                ProviderActivity::Unknown,
                "{provider:?} does not draw ❯, so this menu is not its to read"
            );
        }

        let codex_menu = "Would you like to run this?\r\n› 1. Yes\r\n2. No\r\nPress enter";
        assert_eq!(
            classify_provider_activity(ProviderKind::Gemini, &snapshot(codex_menu)),
            ProviderActivity::Unknown,
            "and an alpha provider stays Unknown on a Codex-shaped menu too"
        );
    }

    #[test]
    fn codex_prompt_is_resting_and_unrecognized_output_is_unknown() {
        assert_eq!(
            classify_provider_activity(ProviderKind::Codex, &snapshot("› ")),
            ProviderActivity::Resting
        );
        assert_eq!(
            classify_provider_activity(ProviderKind::ClaudeCode, &snapshot("starting provider")),
            ProviderActivity::Unknown
        );
    }

    /// The operator: "the queen says she is buzzing but her terminal is idle."
    ///
    /// Her turn had ended — resting prompt, footer showing, composer empty —
    /// and a `gh run watch` she started was still going. "1 shell still
    /// running" was read as the provider being busy, so she showed as buzzing
    /// and every delivery to her was deferred for as long as the run took.
    #[test]
    fn a_background_shell_does_not_make_a_resting_prompt_busy() {
        let resting_with_shell = concat!(
            "✻ Churned for 48s · 1 shell still running\n",
            "❯\n",
            "⏵⏵ auto mode on · 1 shell · ← for agents\n",
        );

        assert_eq!(
            classify_visible_text(ProviderKind::ClaudeCode, resting_with_shell),
            ProviderActivity::Resting
        );
    }

    /// With no sign the turn has ended, a running shell is still the best
    /// evidence available and must keep coordination out.
    #[test]
    fn a_background_shell_still_counts_when_nothing_says_the_turn_ended() {
        let no_prompt = "Running the deploy…\n2 shells still running\n";

        assert_eq!(
            classify_visible_text(ProviderKind::ClaudeCode, no_prompt),
            ProviderActivity::Active
        );
    }

    /// The signal that actually means "do not interrupt" still outranks
    /// everything, including a prompt further up the screen.
    #[test]
    fn a_working_provider_is_never_read_as_resting() {
        let working = concat!("❯ do the thing\n", "✻ Working… (esc to interrupt)\n");

        assert_eq!(
            classify_visible_text(ProviderKind::ClaudeCode, working),
            ProviderActivity::Active
        );
    }

    /// The two situations that both classify as Resting, and must not read the
    /// same to an operator.
    #[test]
    fn a_finished_turn_reports_whether_it_left_something_running() {
        // The operator's own terminal text, from the report that produced the
        // resting-outranks-a-shell rule.
        let resting_with_shell = concat!(
            "✻ Churned for 48s · 1 shell still running\n",
            "❯\n",
            "⏵⏵ auto mode on · 1 shell · ← for agents\n",
        );
        let resting_alone = "❯\n";
        assert!(
            background_work_on_screen(ProviderKind::ClaudeCode, resting_with_shell).is_running(),
            "a shell the worker started is still running"
        );
        assert!(
            !background_work_on_screen(ProviderKind::ClaudeCode, resting_alone).is_running(),
            "and a bare prompt has nothing running behind it"
        );
        // Both are still Resting. The turn HAS ended in each; that is the whole
        // reason this is reported separately rather than as a third activity.
        assert_eq!(
            classify_visible_text(ProviderKind::ClaudeCode, resting_with_shell),
            ProviderActivity::Resting
        );
        assert_eq!(
            classify_visible_text(ProviderKind::ClaudeCode, resting_alone),
            ProviderActivity::Resting
        );
    }

    /// Operator, 2026-10-22: "State shows resting when there are shells running
    /// on a worker." Only the banner was read, and the banner a turn ends with
    /// need not be on screen. The footer is, for as long as the shell runs.
    /// Footer forms as this Hive's terminal history records them.
    #[test]
    fn the_footer_counts_a_shell_when_the_banner_is_not_on_screen() {
        let screen = |footer: &str| {
            [
                "● Watching the build in the background.",
                "",
                "────────────────────────────────",
                "❯ ",
                "────────────────────────────────",
                footer,
            ]
            .join("\n")
        };
        for (footer, shells, monitors) in [
            ("  ⏵⏵ auto mode on · 1 shell · ↓ to manage", 1, 0),
            ("  ⏵⏵ auto mode on · 2 shells · ← for agents", 2, 0),
            ("  ⏵⏵ auto mode on · 1 monitor · 1 feedback draft", 0, 1),
        ] {
            let screen = screen(footer);
            assert_eq!(
                classify_visible_text(ProviderKind::ClaudeCode, &screen),
                ProviderActivity::Resting,
                "the turn has ended, so routing still sees a resting prompt: {footer}"
            );
            assert_eq!(
                background_work_on_screen(ProviderKind::ClaudeCode, &screen),
                BackgroundWork {
                    shells,
                    monitors,
                    workflow: false,
                    others: 0,
                },
                "{footer}"
            );
        }
        assert!(
            !background_work_on_screen(
                ProviderKind::ClaudeCode,
                &screen("  ⏵⏵ auto mode on · ← for agents")
            )
            .is_running(),
            "a footer with no count has nothing running"
        );
    }

    /// The banner keeps its count, and the footer does not add to it: both
    /// describe the same shells.
    #[test]
    fn the_banner_and_the_footer_count_the_same_shells_once() {
        let banner_only = "Running the deploy…\n2 shells still running\n";
        assert_eq!(
            background_work_on_screen(ProviderKind::ClaudeCode, banner_only).shells,
            2
        );
        let both = [
            "✻ Worked for 34s · done 4:52 PM· 2 shells still running",
            "────────────────",
            "❯ ",
            "────────────────",
            "  ⏵⏵ auto mode on · 2 shells · ← for agents",
        ]
        .join("\n");
        assert_eq!(
            background_work_on_screen(ProviderKind::ClaudeCode, &both).shells,
            2
        );
    }

    /// A worker that quotes a footer in its transcript is not running a shell.
    /// Only the rows under the input box are the footer.
    #[test]
    fn a_transcript_quoting_a_shell_footer_counts_nothing() {
        let screen = [
            "● The footer read \"⏵⏵ auto mode on · 1 shell · ← for agents\".",
            "────────────────",
            "❯ ",
            "────────────────",
            "  ⏵⏵ auto mode on · ← for agents",
        ]
        .join("\n");
        assert_eq!(
            background_work_on_screen(ProviderKind::ClaudeCode, &screen),
            BackgroundWork::default()
        );
    }

    /// Operator, 2026-12-01: "Are we not checking to show that background
    /// tasks are buzzing?" Their worker's screen, line for line except the pull
    /// request number: a CI monitor and a background agent running, and a
    /// footer that no longer names a kind but totals them.
    #[test]
    fn a_footer_that_totals_its_tasks_still_counts_them_once() {
        let screen = |banner: &str| {
            [
                banner,
                "────────────────",
                "❯ ",
                "────────────────",
                "  ⏵⏵ auto mode on · PR #12 · 2 background tasks · ← 1 agent · ↓ to manage",
            ]
            .join("\n")
        };
        let with_banner = screen("✻ Sautéed for 9s · done 9:41 PM · 1 monitor still running");
        assert_eq!(
            classify_visible_text(ProviderKind::ClaudeCode, &with_banner),
            ProviderActivity::Resting,
            "the turn has ended, so routing still sees a resting prompt"
        );
        assert_eq!(
            background_work_on_screen(ProviderKind::ClaudeCode, &with_banner),
            BackgroundWork {
                shells: 0,
                monitors: 1,
                workflow: false,
                others: 1,
            },
            "the banner names the monitor, and the agent is the rest of the two"
        );
        assert_eq!(
            background_work_on_screen(ProviderKind::ClaudeCode, &screen("● Watching CI.")),
            BackgroundWork {
                others: 2,
                ..BackgroundWork::default()
            },
            "without the banner the total alone still says two are running"
        );
        assert_eq!(
            background_work_on_screen(
                ProviderKind::ClaudeCode,
                &screen("● Watching CI.").replace("2 background tasks · ", "")
            ),
            BackgroundWork::default(),
            "\"← 1 agent\" is the agents panel's pointer; the agent is counted in the total"
        );
    }
}
