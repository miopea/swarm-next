import type { Hook, Register } from 'claude-code'

// Written by Swarm's worker engine for one worker each time it starts
// (ADR 0129). It lets the worker run a command the operator granted in Swarm,
// exactly as granted and once, in the session that asked for it. When auto
// mode refuses a command, it tells Swarm, which may ask the operator to grant
// it, and passes on what Swarm says to the worker (ADR 0130). And it refuses a
// merge of someone else's pull request in the operator's own public
// repository unless the operator granted that exact merge (ADR 0179). A
// permission prompt nobody answers in time, it answers no (ADR 0275), and one
// the operator chose to let pass never waits for them (ADR 0276).
const HOST: string = __SWARM_HOST__
const CONFIG: string = __SWARM_MCP_CONFIG__
const PROMPT_WAIT_SECONDS: number = __SWARM_PROMPT_WAIT_SECONDS__

// What Swarm said about a refused call, by that call, until its result
// reaches the worker. A note nobody collects goes with the oldest.
const MAX_NOTES = 16
const notes = new Map<string, string>()

// The command card each granted call started, by that call, until it comes
// back (ADR 0294). One that never does goes with the oldest.
const MAX_RUNS = 16
const runs = new Map<string, string>()
// The card each call sent to the background started, by its background
// task, until that task ends (ADR 0306). One that never does goes with the
// oldest.
const backgrounded = new Map<string, string>()

const keepRun = (map: Map<string, string>, key: string, run: string): void => {
  map.set(key, run)
  for (const oldest of map.keys()) {
    if (map.size <= MAX_RUNS) break
    map.delete(oldest)
  }
}

async function tellOver($: Parameters<Hook<'tool.call'>>[0], run: string): Promise<void> {
  await $.process
    .run([HOST, 'provider-run-over', CONFIG], {
      stdin: JSON.stringify({ decision_id: run }),
      timeoutMs: 5_000,
    })
    .catch(() => undefined)
}

// Tells Swarm a card's run is over once its call came back with the command
// ended: a result that names no background task, or an error. A command
// moved to the background goes on after its call returns, so it is kept by
// its task until that task's end arrives (ADR 0306). One whose result this
// cannot read may go on too, and Swarm sees it over when the worker rests
// (ADR 0289).
async function runOver(
  $: Parameters<Hook<'tool.call'>>[0],
  id: string,
  out: { result?: unknown; isError?: boolean },
): Promise<void> {
  const run = runs.get(id)
  if (run === undefined) return
  runs.delete(id)
  const result = out.result
  const task =
    typeof result === 'object' && result !== null
      ? (result as { backgroundTaskId?: unknown }).backgroundTaskId
      : null
  if (out.isError === true || task === undefined) {
    await tellOver($, run)
  } else if (typeof task === 'string' && task !== '') {
    keepRun(backgrounded, task, run)
  }
}

// The background tasks a notification says have ended. Claude's engine
// writes one block for each: the task, how it ended, and the call that
// started it. Only an end it names counts.
const NOTIFICATION = /<task-notification>([\s\S]*?)<\/task-notification>/g
const ENDINGS = new Set(['completed', 'failed', 'killed'])
const tag = (block: string, name: string): string =>
  block.match(new RegExp(`<${name}>([^<]*)</${name}>`))?.[1]?.trim() ?? ''
const endedTasks = (text: string): string[] =>
  [...text.matchAll(NOTIFICATION)]
    .map(match => match[1] ?? '')
    .filter(block => ENDINGS.has(tag(block, 'status')))
    .map(block => tag(block, 'task-id'))
    .filter(task => task !== '')

// A command that may merge a pull request (ADR 0179). It only picks which
// commands Swarm reads closely; Swarm decides which of them merge, and this
// may name more than it needs to, never fewer. Each word is looked for as
// written and as bash may spell it, as Swarm does too (ADR 0190).
const MAY_MERGE = /merge|enqueuepullrequest/i
const RUNS_GITHUB = /\b(gh|curl)\b/
const NAMES_GITHUB = /gh|curl/
// Without a backslash and newline, a `$` before a quote, and every quote and
// backslash.
const withoutQuotes = (text: string): string =>
  text
    .replace(/\\\n/g, '')
    .replace(/\$(?=['"])/g, '')
    .replace(/['"\\]/g, '')
// Without what bash expands in a word, which may be empty: `${...}`, a `$(...)`
// with no parenthesis inside, a backquoted command, `$` and a name, and `$`
// and a digit or one of bash's own parameters.
const EXPANSION = /\$\{[^}]*\}|\$\([^()]*\)|`[^`]*`|\$[A-Za-z_][A-Za-z0-9_]*|\$[0-9@*#?$!-]/g
const withoutExpansions = (text: string): string => text.replace(EXPANSION, '')
// An escape that names a letter by its number, read as that letter: `\xHH`,
// `\NNN` in octal, which keeps its low byte as bash and printf do, `\uHHHH`
// and `\UHHHHHHHH`. One that makes no letter is kept as written.
const NUMBERED = String.raw`x([0-9a-fA-F]{1,2})|u([0-9a-fA-F]{1,4})|U([0-9a-fA-F]{1,8})|([0-7]{1,3})`
const numbered = (escape: string, x?: string, u?: string, wide?: string, octal?: string): string => {
  const code = octal === undefined ? parseInt(x ?? u ?? wide ?? '', 16) : parseInt(octal, 8) & 0xff
  return code <= 0x10ffff ? String.fromCodePoint(code) : escape
}
// The one-letter escapes bash's `$'...'`, printf and JSON read.
const LETTERS: Record<string, string> = {
  a: '\x07',
  b: '\b',
  e: '\x1b',
  E: '\x1b',
  f: '\f',
  n: '\n',
  r: '\r',
  t: '\t',
  v: '\v',
}
// Every escape read as its letter wherever it stands, as printf and JSON read
// them.
const ESCAPE = new RegExp(String.raw`\\(?:${NUMBERED}|([abeEfnrtv]))`, 'g')
const unescaped = (text: string): string =>
  text.replace(
    ESCAPE,
    (escape: string, x?: string, u?: string, wide?: string, octal?: string, letter?: string) =>
      letter === undefined ? numbered(escape, x, u, wide, octal) : (LETTERS[letter] ?? escape),
  )
// Each escape that names a letter by its number read as that letter,
// wherever it stands, and each other escape kept, so a backslash and a
// letter is that letter once its backslash is taken out, as bash reads it
// outside `$'...'`. Bash makes a letter only from a letter, a backslash and
// a letter, or such a number in `$'...'`, so this finds each merge it
// spells, wherever a `$'...'` string begins.
const NUMBERED_ESCAPE = new RegExp(String.raw`\\(?:${NUMBERED})`, 'g')
const byNumber = (text: string): string => text.replace(NUMBERED_ESCAPE, numbered)
// With each run of `%HH` escapes read as the text its bytes make, as a server
// may read an address's path once bash has taken its quotes out, so a quote
// or a backslash inside one, as in `%6''d`, splits nothing. A run that makes
// no UTF-8 is kept as written.
const PERCENT = /(?:%[0-9a-fA-F]{2})+/g
const percentDecoded = (text: string): string =>
  text.replace(PERCENT, (run: string) => {
    try {
      return decodeURIComponent(run)
    } catch {
      return run
    }
  })
const mayMerge = (command: unknown): command is string => {
  if (typeof command !== 'string') return false
  const bare = withoutQuotes(command)
  const read = byNumber(command)
  const spellings = [
    command,
    bare,
    percentDecoded(bare),
    percentDecoded(withoutQuotes(read)),
    withoutQuotes(withoutExpansions(read)),
    withoutQuotes(withoutExpansions(unescaped(command))),
  ]
  // A `$'...'` string may make the tab or newline before gh or curl that
  // bash splits a word at, so in a command with one, either counts anywhere.
  const github = command.includes("$'") ? NAMES_GITHUB : RUNS_GITHUB
  return spellings.some(text => MAY_MERGE.test(text)) && spellings.some(text => github.test(text))
}
const MERGE_UNCHECKED =
  'Swarm could not check this merge, so it is refused (ADR 0179). In the operator\'s own ' +
  'public repositories a merge of a pull request the account making it did not open needs ' +
  'the operator\'s grant for that exact command. Try again; if it is still refused, ask the ' +
  'operator for this exact command with swarm_request_decision. Do not merge it any other way.'

// The tools whose prompt Swarm answers no when nobody has (ADR 0275). The
// first two ask the operator something, which only they answer. The rest run
// on beside the worker, and Claude keeps a tool in front of it while a mod
// listens to its calls.
const ANSWERED_NO = /^(?!(?:AskUserQuestion|ExitPlanMode|Agent|Task|Workflow|Monitor)$)/

// The calls in flight, by id. `asked` is said when Claude's checks end in
// asking, `over` when the call may run or has ended, and `passed` when Swarm
// answered its prompt yes. `mayPass` is whether Claude asks by its own check
// alone, for a call the operator may have chosen to let pass.
type Prompt = {
  tool: string
  input: unknown
  mayPass: boolean
  waits: () => boolean
  asked: (mayPass: boolean) => void
  over: () => void
  passed: () => void
}
const prompts = new Map<string, Prompt>()

// The prompts the operator can let pass (ADR 0276), by what each would do.
// Reading or listing an artifact, unless it saves a copy where the worker
// says. And a plain command that names nothing private: Claude says whether a
// call only reads, which says nothing about what it would show.
//
// No list of private names finds one that is not spelled out: a wildcard, a
// bracket or a substitution stands in for part of it, in quotes or not, and a
// program such as xargs, awk or sed can make it up. So a command passes only
// in these characters and with these programs, and every other one asks.
const ARTIFACT_READ = /^(?:read|list)$/
const PLAIN = /^[\w \t./:=,@%+#^~|;&<>'"-]+$/
const SHOWS =
  /^(?:basename|cat|cd|cmp|cut|date|df|diff|dirname|du|echo|[ef]?grep|file|find|head|jq|ls|md5sum|nl|pwd|readlink|realpath|rg|sha256sum|sort|stat|tac|tail|tr|tree|true|uniq|wc|which)(?:\s|$)/
// What such a program takes its names or another program from.
const NAMES_OTHERS = /\s--?(?:exec|ok|pre|fi)/
// A dot that begins a name, also one joined to its option as in `-f.netrc`.
const HIDDEN = /(?:^|[^\w.-])\.+[^\s./|;&<>]|(?:^|\s)-\w*\.\w/
const PRIVATE =
  /secret|credential|passw|shadow|token|private|key|environ|(?<![a-z])(?:(?:print)?env(?![a-z])|id_)|\.(?:pem|p12|pfx|kdbx|jks)/i
const isPlain = (command: string): boolean => {
  const read = command.replace(/['"]/g, '')
  // What bash starts: each part between pipes and the like, where a quoted
  // text is one word that names no program here.
  const starts = command
    .replace(/'[^']*'|"[^"]*"/g, '?')
    .replace(/\d*>&\d+|&>/g, ' ')
    .split(/[|;&]+/)
  return (
    PLAIN.test(command) &&
    starts.every(part => SHOWS.test(part.trim())) &&
    ![NAMES_OTHERS, HIDDEN, PRIVATE].some(text => text.test(read))
  )
}
const canPass = (tool: string, input: unknown): boolean => {
  const call = (input ?? {}) as Record<string, unknown>
  if (tool === 'Artifact') {
    return (
      typeof call.action === 'string' &&
      ARTIFACT_READ.test(call.action) &&
      call.out_dir === undefined
    )
  }
  return (
    tool === 'Bash' &&
    typeof call.command === 'string' &&
    !call.dangerouslyDisableSandbox &&
    isPlain(call.command)
  )
}
// The same call, as far as a dialog says which one it is about.
const isSameCall = (tool: string, one: unknown, other: unknown): boolean => {
  const field = tool === 'Bash' ? 'command' : 'action'
  const of = (input: unknown): unknown => (input as Record<string, unknown> | null)?.[field]
  return of(one) === of(other)
}

// The artifact reads Swarm answered yes that then did not go through. Claude
// takes only the person's own yes for some pages, such as a public one from
// outside the organization the session is signed in to, and finds that out
// only once it has looked (ADR 0276). So the same read next time goes to the
// operator as any prompt does. A read that failed for another reason asks
// them too, which costs one prompt. Commands are left out: one that only
// reads fails whenever it finds nothing.
const MAX_NOT_TAKEN = 32
const notTaken = new Set<string>()
const readOf = (input: unknown): string => {
  const call = (input ?? {}) as Record<string, unknown>
  return JSON.stringify([call.action, call.url])
}
const remember = (read: string): void => {
  notTaken.delete(read)
  notTaken.add(read)
  for (const oldest of notTaken) {
    if (notTaken.size <= MAX_NOT_TAKEN) break
    notTaken.delete(oldest)
  }
}
const NOT_TAKEN =
  '[Swarm] The operator lets artifact reads pass, and Swarm answered this prompt yes, but ' +
  'the read did not go through. If Claude says above that only the operator\'s own approval ' +
  'allows it, ask for it once more: this time the prompt goes to the operator, and Swarm ' +
  `answers it no after ${Math.round(PROMPT_WAIT_SECONDS / 60)} minutes if nobody does. ` +
  'Claude\'s words assume Swarm would answer again; for this page it will not. Do not look ' +
  'for another way to read it.'

// Claude's words when it will not take a hook's yes for a read. It says so in
// an ordinary answer, not as an error, so the words are what show it.
const ONLY_A_PERSON =
  /only the user's own approval|answered the permission prompt in the user's place/i
// Whether a read Swarm answered yes came back without the page.
const wasNotTaken = (out: { deny?: string; isError?: true; text?: string }): boolean =>
  out.deny !== undefined || out.isError === true || ONLY_A_PERSON.test(out.text ?? '')

// What the worker reads when Swarm could not be told. Otherwise Swarm's own
// words come back, with the task they are on.
const NOT_RECORDED =
  '[Swarm] Nobody answered this prompt in time, so Swarm answered no. The operator has not ' +
  'refused it. Go on without it: do not ask for the same thing again, and do not look for ' +
  'another way to do it. Swarm could not write this down, so say on your task that this ' +
  'prompt went unanswered and what you could not read or run.'

const actionOf = (input: unknown): string | undefined => {
  const action = (input as { action?: unknown } | null | undefined)?.action
  return typeof action === 'string' && action.length <= 64 ? action : undefined
}

// Tells Swarm nobody answered, and returns what the worker should read.
async function nobodyAnswered(
  $: Parameters<Hook<'tool.call'>>[0],
  tool: string,
  action: string | undefined,
): Promise<string> {
  const told = await $.process
    .run([HOST, 'provider-unanswered', CONFIG], {
      stdin: JSON.stringify({ tool, action }),
      timeoutMs: 60_000,
    })
    .catch(() => undefined)
  return (told?.exitCode === 0 && told.stdout.trim()) || NOT_RECORDED
}

// Whether the operator lets this prompt pass. Swarm is asked each time, so
// turning the switch off holds from the next prompt on. No answer is no yes.
async function letPass(
  $: Parameters<Hook<'classic.PermissionRequest'>>[0],
  tool: string,
  action: string | undefined,
): Promise<boolean> {
  const asked = await $.process
    .run([HOST, 'provider-prompt-pass', CONFIG], {
      stdin: JSON.stringify({ tool, action }),
      timeoutMs: 10_000,
    })
    .catch(() => undefined)
  return asked?.exitCode === 0 && asked.stdout.trim() === 'pass'
}

export const register: Register = on => {
  // A prompt nobody answers (ADR 0275). Claude's dialog stands meanwhile, and
  // an answer in it settles the call first. Returning while the call still
  // waits closes the dialog, and the worker reads the refusal and goes on.
  on('tool.call', { tool: ANSWERED_NO }, async ($, e, next) => {
    const id = e.tool_use_id
    if (id === undefined) return next(e)
    const action = actionOf(e)
    let timer: { cancel: () => void } | undefined
    let isOver = false
    let wasPassed = false
    let saidNo = false
    const over = (): void => {
      isOver = true
      timer?.cancel()
    }
    const unanswered = new Promise<{ deny: string }>(resolve => {
      const prompt: Prompt = {
        tool: e.tool,
        input: e,
        mayPass: false,
        waits: () => timer !== undefined && !isOver,
        asked: mayPass => {
          prompt.mayPass = mayPass
          if (isOver || timer !== undefined) return
          timer = $.clock.after(PROMPT_WAIT_SECONDS * 1000, async () => {
            const deny = await nobodyAnswered($, e.tool, action)
            // Answered while Swarm was being told: that answer stands.
            if (!isOver) {
              saidNo = true
              resolve({ deny })
            }
          })
        },
        over,
        passed: () => {
          wasPassed = true
        },
      }
      prompts.set(id, prompt)
    })
    try {
      const out = await Promise.race([next(e), unanswered])
      // Only Claude's own answer after Swarm's yes, not Swarm's timed no.
      if (!wasPassed || saidNo || e.tool !== 'Artifact' || !wasNotTaken(out)) {
        return out
      }
      remember(readOf(e))
      return { deny: `${out.deny ?? out.text ?? ''}\n\n${NOT_TAKEN}`.trim() }
    } finally {
      over()
      prompts.delete(id)
    }
  }).catch(($, e, next) => next(e))

  // A question at night (ADR 0310). Nobody answers a terminal then, so Swarm
  // is asked before the question opens, and its words refuse it: the worker
  // puts it on a card and takes its next task. Refused here, before Claude's
  // PreToolUse, no dialog opens and no capture of one starts. By day, and
  // whenever Swarm says nothing or cannot be reached, the question opens.
  on('tool.call', { tool: 'AskUserQuestion' }, async ($, e, next) => {
    const night = await $.process
      .run([HOST, 'provider-night-question', CONFIG], { stdin: '{}', timeoutMs: 10_000 })
      .catch(() => undefined)
    const note = night?.exitCode === 0 ? night.stdout.trim() : ''
    return note ? { deny: note } : next(e)
  }).catch(($, e, next) => next(e))

  on('tool.check', { tool: ANSWERED_NO }, async ($, e, next) => {
    const verdict = await next(e)
    if (verdict.decision === 'ask' && e.tool_use_id !== undefined) {
      // An ask from a rule, a hook, a setting or a plugin is somebody's choice
      // to be asked, and no switch of Swarm's answers it.
      const isOwnCheck = !verdict.rule && !verdict.hook && !verdict.setting && !verdict.plugin
      const reads = e.isReadOnly === true
      prompts.get(e.tool_use_id)?.asked(isOwnCheck && reads && canPass(e.tool, e.input))
    }
    return verdict
  }).catch(($, e, next) => next(e))

  on('tool.run', { tool: ANSWERED_NO }, ($, e, next) => {
    if (e.tool_use_id !== undefined) prompts.get(e.tool_use_id)?.over()
    return next(e)
  }).catch(($, e, next) => next(e))

  // The dialog opens. Swarm's own hook beneath has said which tool asks; this
  // adds when Swarm answers it, and only for a prompt that is being waited on.
  // A prompt the operator lets pass is then answered yes. If Claude does not
  // take that yes, the dialog stands and the wait goes on as for any other.
  // An artifact read whose yes did not go through asks a person next time.
  on('classic.PermissionRequest', async ($, e, next) => {
    const answer = await next(e)
    const waiting = [...prompts.values()].filter(
      prompt => prompt.tool === e.tool_name && prompt.waits(),
    )
    if (answer.decision === undefined && waiting.length > 0) {
      const now = Math.floor((await $.clock.now()) / 1000)
      await $.process.run([HOST, 'provider-turn'], {
        stdin: JSON.stringify({
          hook_event_name: e.hook_event_name,
          session_id: e.session_id,
          agent_id: e.agent_id,
          tool_name: e.tool_name,
          tool_input: { action: actionOf(e.tool_input) },
          swarm_no_at: now + PROMPT_WAIT_SECONDS,
        }),
        timeoutMs: 5_000,
      })
      // The dialog does not say which call it is about. Where two would do the
      // same, both have to be ones that may pass.
      const same = waiting.filter(prompt => isSameCall(e.tool_name, prompt.input, e.tool_input))
      if (
        same.length > 0 &&
        same.every(prompt => prompt.mayPass) &&
        canPass(e.tool_name, e.tool_input) &&
        !(e.tool_name === 'Artifact' && notTaken.has(readOf(e.tool_input))) &&
        (await letPass($, e.tool_name, actionOf(e.tool_input)))
      ) {
        same.forEach(prompt => prompt.passed())
        return { ...answer, decision: { behavior: 'allow' } }
      }
    }
    return answer
  }).catch(($, e, next) => next(e))

  on('tool.check', { tool: 'Bash' }, async ($, e, next) => {
    const verdict = await next(e)
    // Only a call still waiting on the mode's decider can be granted. An
    // allow or a deny already stands, and an ask from a rule, a hook, a
    // setting or another plugin is someone's own choice to be asked.
    const waiting =
      verdict.decision === 'ask' &&
      !verdict.rule &&
      !verdict.hook &&
      !verdict.setting &&
      !verdict.plugin
    const command = (e.input as { command?: unknown }).command
    if (typeof command !== 'string') return verdict
    // Claude drops a leading `cd <dir> &&` when the shell is already in
    // <dir>, so Swarm is told where the shell is to recognise the granted text.
    const cwd = await $.session.cwd().catch(() => undefined)
    // A merge of someone else's pull request in the operator's own public
    // repository runs only on the operator's grant for it, whatever allowed
    // it or would have: a rule, or auto mode taking Queen's word (ADR 0179).
    // A deny stands, and a person asked decides for themselves.
    if ((waiting || verdict.decision === 'allow') && mayMerge(command)) {
      const gate = await $.process.run([HOST, 'provider-merge', CONFIG], {
        stdin: JSON.stringify({ command, cwd }),
        timeoutMs: 30_000,
      })
      const [word = '', ...why] = gate.exitCode === 0 ? gate.stdout.split('\n') : []
      if (word.trim() === 'granted') {
        return {
          decision: 'allow',
          reason: 'The operator granted this exact merge in Swarm.',
        }
      }
      if (word.trim() !== 'pass') {
        return { decision: 'deny', reason: why.join('\n').trim() || MERGE_UNCHECKED }
      }
    }
    if (!waiting) return verdict
    const asked = await $.process.run([HOST, 'provider-grant', CONFIG], {
      stdin: JSON.stringify({ command, cwd }),
      timeoutMs: 10_000,
    })
    // A card's grant names the card on the next line, so its end can be told.
    const [word = '', run = ''] = asked.exitCode === 0 ? asked.stdout.split('\n') : []
    if (word.trim() !== 'granted') return verdict
    if (run.trim() && e.tool_use_id !== undefined) keepRun(runs, e.tool_use_id, run.trim())
    return { decision: 'allow', reason: 'The operator granted this exact command in Swarm.' }
  }).catch(($, e, next) =>
    // A grant that fails leaves the worker's own checks to decide. A merge
    // check that fails refuses: its doubt is never a pass.
    mayMerge((e.input as { command?: unknown }).command)
      ? { decision: 'deny', reason: MERGE_UNCHECKED }
      : next(e),
  )

  // Auto mode refused a command: the exact text, as tool.check saw it.
  on('classic.PermissionDenied', async ($, e, next) => {
    const result = await next(e)
    const command = (e.tool_input as { command?: unknown } | null)?.command
    if (e.tool_name !== 'Bash' || e.permission_mode !== 'auto' || typeof command !== 'string') {
      return result
    }
    const cwd = await $.session.cwd().catch(() => e.cwd)
    const told = await $.process.run([HOST, 'provider-refused', CONFIG], {
      stdin: JSON.stringify({ command, cwd, reason: e.reason }),
      timeoutMs: 10_000,
    })
    const note = told.exitCode === 0 ? told.stdout.trim() : ''
    if (note) {
      notes.set(e.tool_use_id, note)
      for (const id of notes.keys()) {
        if (notes.size <= MAX_NOTES) break
        notes.delete(id)
      }
    }
    return result
  }).catch(($, e, next) => next(e))

  // The refusal the worker reads carries Swarm's words after Claude's own,
  // and a card's call that came back tells Swarm its run is over.
  on('tool.call', { tool: 'Bash' }, async ($, e, next) => {
    const out = await next(e)
    if (e.tool_use_id !== undefined) await runOver($, e.tool_use_id, out)
    const note = e.tool_use_id === undefined ? undefined : notes.get(e.tool_use_id)
    if (e.tool_use_id === undefined || note === undefined) return out
    notes.delete(e.tool_use_id)
    return out.isError && typeof out.text === 'string' ? { deny: `${out.text}\n\n${note}` } : out
  }).catch(($, e, next) => next(e))

  // A card sent to the background is over when its task's end reaches the
  // worker (ADR 0306). The engine raises that as a prompt of its own origin,
  // which no hook may set, so typed text naming a task tells nothing.
  on('prompt.submit', async ($, e, next) => {
    const entered = await next(e)
    if (e.origin.kind !== 'task-notification') return entered
    for (const task of endedTasks(e.text)) {
      const run = backgrounded.get(task)
      if (run === undefined) continue
      backgrounded.delete(task)
      await tellOver($, run)
    }
    return entered
  }).catch(($, e, next) => next(e))
}
