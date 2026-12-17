// Runs the grant mod Swarm writes through the ways a permission prompt ends
// (ADR 0275, ADR 0276), with a stand-in for Claude's engine. Argument: the
// module's path. Prints what each way did, as JSON. Only the tests use it.
import { pathToFileURL } from 'node:url'
const { register } = await import(pathToFileURL(process.argv.at(-1)).href)

const hooks = []
register((event, matcher, hook) => {
  hooks.push(hook ? { event, matcher, hook } : { event, matcher: {}, hook: matcher })
  return { catch() {} }
})
const hears = ({ tool }, e) =>
  tool === undefined || (tool instanceof RegExp ? tool.test(e.tool) : tool === e.tool)

// One prompt, from the call to its end. `person` is what happens once the
// dialog is open, `swarm` what the helper that tells Swarm answers, and
// `switched` what the helper that asks whether it may pass does. With
// `ignoresYes`, Claude takes no yes from a hook. With `refusesYes`, it takes
// it, runs the tool, and the tool then refuses, as an artifact read does for
// a page that needs the person's own yes. `granting` is what the grant
// helper prints, `night` what the night watch helper answers, and `outcome`
// what the tool answers once it runs.
async function prompt({
  id = 'call-1',
  input,
  verdict = 'ask',
  why = {},
  isReadOnly,
  other = {},
  person,
  swarm,
  switched = 'ask',
  ignoresYes = false,
  refusesYes = false,
  granting = '',
  night = { exitCode: 0, stdout: '' },
  outcome = { result: 'ran' },
}) {
  const ran = []
  const timers = []
  const $ = {
    session: { cwd: async () => '/srv' },
    clock: {
      now: async () => 1_797_000_000_000,
      after: (ms, fn) => {
        const timer = { ms, fn, cancelled: false }
        timers.push(timer)
        return { cancel: () => (timer.cancelled = true) }
      },
    },
    process: {
      run: async (argv, { stdin }) => {
        ran.push({ helper: argv[1], input: JSON.parse(stdin) })
        if (argv[1] === 'provider-prompt-pass') return { exitCode: 0, stdout: `${switched}\n` }
        if (argv[1] === 'provider-grant') return { exitCode: 0, stdout: granting }
        if (argv[1] === 'provider-night-question') return night
        return argv[1] === 'provider-unanswered' ? swarm() : { exitCode: 0, stdout: '' }
      },
    },
  }
  const say = (event, e, core) =>
    hooks
      .filter(each => each.event === event && hears(each.matcher, e))
      .reduceRight((next, { hook }) => e => hook($, e, next), core)(e)
  const call = { tool_use_id: id, ...input }
  const { tool, tool_use_id, ...tool_input } = call
  const run = () => say('tool.run', call, async () => outcome)
  const pass = () => timers.filter(timer => !timer.cancelled).forEach(timer => timer.fn())
  const answer = await say('tool.call', call, async () => {
    const check = { tool, tool_use_id, input: tool_input, isReadOnly }
    const { decision } = await say('tool.check', check, async () => ({ decision: verdict, ...why }))
    if (decision === 'allow') return run()
    const asked = { hook_event_name: 'PermissionRequest', session_id: 's', tool_name: tool, tool_input }
    const settled = await say('classic.PermissionRequest', asked, async () => other)
    if (settled.decision?.behavior === 'deny') return { deny: 'by another hook' }
    if (settled.decision?.behavior === 'allow' && refusesYes === 'answered') {
      await run()
      return { result: 'refused', text: ANSWERED_REFUSAL }
    }
    if (settled.decision?.behavior === 'allow' && refusesYes) {
      await run()
      return { isError: true, result: 'refused', text: 'Only the user can approve this read.' }
    }
    if (settled.decision?.behavior === 'allow' && !ignoresYes) return run()
    return person({ run, pass })
  })
  return { answer, ran, timers: timers.map(({ ms, cancelled }) => ({ ms, cancelled })) }
}

// Claude's refusal of a hook's yes for a public artifact from outside the
// organization, as it answers it: an ordinary result, not an error.
const ANSWERED_REFUSAL =
  'Artifact 0f: this turned out to be a public artifact from outside your organization, and ' +
  "a PermissionRequest hook answered the permission prompt in the user's place; only the " +
  "user's own approval allows this read — nothing was returned; do not retry it here."
const never = new Promise(() => {})
const recorded = async () => ({ exitCode: 0, stdout: 'Swarm answered no.\n' })
const input = { tool: 'Artifact', action: 'read', url: 'https://private.example/a' }
const outside = { tool: 'Artifact', action: 'read', url: 'https://outside.example/a' }
const answered = { ...outside, url: 'https://outside.example/c' }
const nobody = async ({ pass }) => {
  pass()
  return never
}
// A prompt the operator would be asked about, with the switch on.
const on = (input, more = {}) =>
  prompt({
    input,
    isReadOnly: true,
    switched: 'pass',
    person: async () => ({ deny: 'by the person' }),
    swarm: recorded,
    ...more,
  })
const command = (command, more = {}) => on({ tool: 'Bash', command }, more)
// Two calls of one command, the first out of the sandbox and still open when
// the second asks.
async function twins() {
  let close
  const closed = new Promise(resolve => (close = resolve))
  let opened
  const open = new Promise(resolve => (opened = resolve))
  const first = command('ls /srv/logs', {
    id: 'call-2',
    input: { tool: 'Bash', command: 'ls /srv/logs', dangerouslyDisableSandbox: true },
    person: () => (opened(), closed),
  })
  await open
  const second = await command('ls /srv/logs')
  close({ deny: 'by the person' })
  await first
  return second
}
// A command card's call (ADR 0294): granted with the card named, unless
// `granting` says otherwise, and answered with `outcome`.
const CARD = '0199aaaa-0000-7000-8000-000000000003'
const card = (outcome, granting = `granted\n${CARD}\n`) =>
  prompt({
    input: { tool: 'Bash', command: 'bash /scratch/write-rows.sh' },
    granting,
    outcome,
    person: nobody,
    swarm: recorded,
  })
const shell = { stdout: '', stderr: '', interrupted: false }
// A prompt reaching the session (ADR 0306): `origin` is the kind the engine
// stamped, and `text` what it says.
async function submit(kind, text) {
  const ran = []
  const $ = {
    process: {
      run: async (argv, { stdin }) => {
        ran.push({ helper: argv[1], input: JSON.parse(stdin) })
        return { exitCode: 0, stdout: '' }
      },
    },
  }
  const e = { text, origin: { kind }, wait: false }
  const entered = await hooks
    .filter(each => each.event === 'prompt.submit')
    .reduceRight((next, { hook }) => e => hook($, e, next), async e => ({ text: e.text }))(e)
  return { entered, ran }
}
// How the engine tells a background task's end, as Claude Code 2.1.350 wrote
// it in a probe.
const ended = (task, status = 'completed') =>
  `<task-notification>\n<task-id>${task}</task-id>\n<tool-use-id>call-1</tool-use-id>\n` +
  `<output-file>/tmp/tasks/${task}.output</output-file>\n<status>${status}</status>\n` +
  `<summary>Background command "write rows" ${status} (exit code 0)</summary>\n</task-notification>`
// Which of the commands it is given pass, where Claude says each only reads.
const passes = []
for (const each of JSON.parse(process.env.COMMANDS ?? '[]')) {
  passes.push((await command(each)).answer.result === 'ran')
}
let tell
const telling = new Promise(resolve => (tell = resolve))
console.log(
  JSON.stringify({
    nobody: await prompt({ input, person: nobody, swarm: recorded }),
    unreachable: await prompt({
      input,
      person: nobody,
      swarm: async () => ({ exitCode: 0, stdout: '' }),
    }),
    allowed: await prompt({ input, isReadOnly: true, person: ({ run }) => run(), swarm: recorded }),
    refused: await prompt({ input, person: async () => ({ deny: 'by the person' }), swarm: recorded }),
    // The person allows it while Swarm is being told that nobody had, and the
    // call runs on past Swarm's answer.
    late: await prompt({
      input,
      person: async ({ run, pass }) => {
        pass()
        const result = await run()
        tell(await recorded())
        await new Promise(resolve => setTimeout(resolve, 5))
        return result
      },
      swarm: () => telling,
    }),
    never_asked: await prompt({ input, verdict: 'allow', person: nobody, swarm: recorded }),
    other_hook: await prompt({
      input,
      other: { decision: { behavior: 'deny' } },
      person: nobody,
      swarm: recorded,
    }),
    question: await prompt({
      input: { tool: 'AskUserQuestion', questions: [] },
      person: async () => ({ result: 'answered' }),
      swarm: recorded,
    }),
    // ADR 0310: what Swarm says of a question as it opens.
    night: {
      refused: await prompt({
        input: { tool: 'AskUserQuestion', questions: [] },
        night: { exitCode: 0, stdout: '[Swarm] Night watch is on.\n' },
        person: async () => ({ result: 'answered' }),
        swarm: recorded,
      }),
      failed: await prompt({
        input: { tool: 'AskUserQuestion', questions: [] },
        night: { exitCode: 1, stdout: '[Swarm] Night watch is on.\n' },
        person: async () => ({ result: 'answered' }),
        swarm: recorded,
      }),
      blank: await prompt({
        input: { tool: 'AskUserQuestion', questions: [] },
        night: { exitCode: 0, stdout: '  \n' },
        person: async () => ({ result: 'answered' }),
        swarm: recorded,
      }),
      another_tool: await prompt({
        input,
        night: { exitCode: 0, stdout: '[Swarm] Night watch is on.\n' },
        person: async () => ({ deny: 'by the person' }),
        swarm: recorded,
      }),
    },
    switch: {
      reads: await on(input),
      lists: await on({ tool: 'Artifact', action: 'list' }),
      looks: await command('ls /srv/logs'),
      is_off: await on(input, { switched: 'ask' }),
      is_not_taken: await on(input, { ignoresYes: true, person: nobody }),
      unsaid: await on(input, { isReadOnly: undefined }),
      publishes: await on({ tool: 'Artifact', action: 'publish' }),
      no_action: await on({ tool: 'Artifact' }),
      saves_elsewhere: await on({ ...input, out_dir: '/srv/www' }),
      other_tool: await on({ tool: 'ArtifactData', action: 'list' }),
      writes: await command('rm /srv/logs/a', { isReadOnly: undefined }),
      leaves_the_sandbox: await command('', {
        input: { tool: 'Bash', command: 'ls /srv/logs', dangerouslyDisableSandbox: true },
      }),
      a_rule_asks: await command('ls /srv/logs', { why: { rule: 'Bash(ls:*)' } }),
      a_setting_asks: await command('ls /etc', { why: { setting: 'permissions.x' } }),
      a_hook_asks: await on(input, { why: { hook: 'PreToolUse' } }),
      a_plugin_asks: await on(input, { why: { plugin: 'lab' } }),
      twins: await twins(),
      // Last, as what it remembers lasts the session.
      not_taken: await on(outside, { refusesYes: true }),
      after_not_taken: await on(outside, { person: nobody }),
      another_page: await on({ ...outside, url: 'https://outside.example/b' }),
      answered_not_taken: await on(answered, { refusesYes: 'answered' }),
      after_answered_not_taken: await on(answered, { person: nobody }),
      command_fails: await command('ls /srv/none', { refusesYes: true }),
      command_again: await command('ls /srv/none'),
    },
    card_runs: {
      ended: await card({ result: shell }),
      failed: await card({ isError: true, result: 'Exit code 1' }),
      interrupted: await card({ result: { ...shell, interrupted: true } }),
      backgrounded: await card({ result: { ...shell, backgroundTaskId: 'b1' } }),
      unread: await card({ deny: 'withheld by another hook' }),
      not_a_card: await card({ result: shell }, 'granted\n'),
      not_granted: await card({ result: shell }, 'not granted\n'),
      // In order: what is said of the backgrounded card's task b1.
      other_task_ended: await submit('task-notification', ended('b9')),
      typed_by_a_person: await submit('composer', ended('b1')),
      not_an_end: await submit('task-notification', ended('b1', 'running')),
      background_ended: await submit('task-notification', `${ended('b8')}\n${ended('b1', 'killed')}`),
      ended_again: await submit('task-notification', ended('b1')),
    },
    passes,
  }),
)
