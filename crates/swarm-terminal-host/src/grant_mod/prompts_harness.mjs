// Runs the grant mod Swarm writes through the ways a permission prompt ends
// (ADR 0275), with a stand-in for Claude's engine. Argument: the module's
// path. Prints what each way did, as JSON. Only the tests use it.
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
// dialog is open, and `swarm` what the helper that tells Swarm answers.
async function prompt({ input, verdict = 'ask', other = {}, person, swarm }) {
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
        return argv[1] === 'provider-unanswered' ? swarm() : { exitCode: 0, stdout: '' }
      },
    },
  }
  const say = (event, e, core) =>
    hooks
      .filter(each => each.event === event && hears(each.matcher, e))
      .reduceRight((next, { hook }) => e => hook($, e, next), core)(e)
  const call = { tool_use_id: 'call-1', ...input }
  const { tool, tool_use_id, ...tool_input } = call
  const run = () => say('tool.run', call, async () => ({ result: 'ran' }))
  const pass = () => timers.filter(timer => !timer.cancelled).forEach(timer => timer.fn())
  const answer = await say('tool.call', call, async () => {
    const { decision } = await say('tool.check', { tool, tool_use_id, input: tool_input }, async () => ({
      decision: verdict,
    }))
    if (decision === 'allow') return run()
    const asked = { hook_event_name: 'PermissionRequest', session_id: 's', tool_name: tool, tool_input }
    const settled = await say('classic.PermissionRequest', asked, async () => other)
    if (settled.decision) return { deny: 'by another hook' }
    return person({ run, pass })
  })
  return { answer, ran, timers: timers.map(({ ms, cancelled }) => ({ ms, cancelled })) }
}

const never = new Promise(() => {})
const recorded = async () => ({ exitCode: 0, stdout: 'Swarm answered no.\n' })
const input = { tool: 'Artifact', action: 'read', url: 'https://private.example/a' }
const nobody = async ({ pass }) => {
  pass()
  return never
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
    allowed: await prompt({ input, person: ({ run }) => run(), swarm: recorded }),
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
  }),
)
