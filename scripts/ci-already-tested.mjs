#!/usr/bin/env node
// Has this exact tree already passed CI? Tests run once, and this is the one
// shared script that decides when a repeat may be skipped.
//
// One master, kept with the fleet's standards ("Tests and deploys", which has
// the rules), and an identical copy in each repo that uses it.
//
// DO NOT EDIT A COPY. Every repo carries this file byte for byte. A copy whose
// text no longer matches its own stamp (SELF_SHA256, below) answers RUN to every
// question, so an edited copy can only make CI slower, never skip a check.
// Change the master, run `node ci-already-tested.mjs stamp`, and copy it out;
// the check kept beside the master lists any copy that differs.
//
//   node scripts/ci-already-tested.mjs decide --workflow ci.yml
//       On a push or a dispatch of commit C: did a complete, successful run of
//       ci.yml already test C's exact tree? Writes skip=true|false and run=<url>
//       to $GITHUB_OUTPUT, and one line starting SKIP or RUN to the log.
//       A check job reads it as
//         if: ${{ !cancelled() && needs.<decide job>.outputs.skip != 'true' }}
//       Without !cancelled(), a failed decide job skips every check, and
//       GitHub counts a skipped required check as passed.
//   node scripts/ci-already-tested.mjs vouch
//       After the checks: is the checkout still exactly $GITHUB_SHA, with no
//       tracked file changed? Writes ok=true|false. The step after it, named
//       "Tested ${{ github.sha }}", runs only when ok=true. That step's name in
//       a finished run is the record `decide` reads.
//   node scripts/ci-already-tested.mjs slow [--seconds 30] <report.json>...
//       Warns about each test file slower than 30 s that carries no written
//       reason ("slow-test-reason:" in the file). Reads vitest's and jest's JSON
//       reports.
//
// None of the three can fail a run: each exits 0 whatever happens. Only an
// unknown command exits non-zero, because that is a mistake in the workflow.
//
// WHAT IS TRUSTED. A run is believed about one thing only: which commit it
// tested, from its "Tested <sha>" step. GitHub says the rest. That run must be
// this workflow, in this repository and not a fork, finished, successful, with
// every job successful (a skipped or cancelled job means it did not check
// everything), and the newest finished run on its commit. The commit it names
// must have exactly this tree. A pull request's run names the merge commit
// GitHub made for it, so that commit must also be signed by GitHub and have the
// pull request's head as its second parent. A push's run names its own commit.
// The tree is git's hash of every file, so a change to the workflow, a script or
// the lockfile is a different tree, and a different tree runs everything.
//
// Someone with write access could still name a commit a run never tested. They
// could equally edit the workflow or push to main, so this widens no access.
//
// It replaces five repos' own versions, and keeps the "Tested <sha>" record of
// one of them.
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { appendFileSync, readFileSync, writeFileSync } from "node:fs";
import { isAbsolute, relative } from "node:path";
import { fileURLToPath } from "node:url";

const SELF_SHA256 = "2feb4997554435ce4864f60c439d97ed4953b56dbc1b8223a9de32088761a2c2";

const STAMP = /const SELF_SHA256 = "([0-9a-f]{64})";/;
const SHA = /^(?:[0-9a-f]{40}|[0-9a-f]{64})$/;
const TESTED = /^Tested ([0-9a-f]{40}|[0-9a-f]{64})$/;
const WORKFLOW_FILE = /^[\w.-]+\.ya?ml$/;
/** Only these may skip. A pull request, a schedule or a merge queue always runs. */
const MAY_SKIP = new Set(["push", "workflow_dispatch"]);
/** A question GitHub does not answer in time is a doubt, and a doubt runs everything. */
const TIMEOUT_MS = 20_000;
/** At most this many runs are examined for one commit. */
const RUNS_PER_COMMIT = 100;

/** The sha256 of a text with its own stamp zeroed: what the stamp must say. */
export function selfHash(text) {
  const zeroed = text.replace(STAMP, `const SELF_SHA256 = "${"0".repeat(64)}";`);
  return createHash("sha256").update(zeroed).digest("hex");
}

/** Whether a copy still says what it said when it was stamped. */
export function stampHolds(text) {
  const match = STAMP.exec(text);
  return match !== null && match[1] === selfHash(text);
}

const short = (sha) => (typeof sha === "string" ? sha.slice(0, 12) : String(sha));

/** The pull request a commit's title names: "Title (#12)" or "Merge pull request #12 from …". */
export function pullNumber(message) {
  const title = String(message ?? "").split("\n")[0];
  const found = /\(#(\d+)\)\s*$/.exec(title) ?? /^Merge pull request #(\d+) /.exec(title);
  return found ? Number(found[1]) : null;
}

/** The workflow file whose runs count: --workflow, or the running workflow's own. */
export function workflowFile(arg, env) {
  if (arg !== undefined) return WORKFLOW_FILE.test(arg) ? arg : null;
  const own = /\/\.github\/workflows\/([\w.-]+\.ya?ml)@/.exec(env.GITHUB_WORKFLOW_REF ?? "");
  return own ? own[1] : null;
}

/** Why `run` does not prove that `tree` passed, or "" when it does. */
async function disproves(api, run, tree, repo, path) {
  const id = `run ${String(run.id)}`;
  if (run.path !== path) return `${id} is ${String(run.path)}, not ${path}`;
  if (run.repository?.full_name !== repo || run.head_repository?.full_name !== repo) {
    return `${id} came from another repository`;
  }
  const listed = await api(`actions/runs/${String(run.id)}/jobs?per_page=100&filter=latest`);
  const jobs = Array.isArray(listed?.jobs) ? listed.jobs : [];
  if (jobs.length === 0 || listed.total_count !== jobs.length) {
    return `${id}'s jobs could not all be read`;
  }
  const unfinished = jobs.find((job) => job.conclusion !== "success");
  if (unfinished) {
    return `${id}'s job "${String(unfinished.name)}" ended ${String(unfinished.conclusion)}`;
  }
  const named = new Set();
  for (const job of jobs) {
    for (const step of Array.isArray(job.steps) ? job.steps : []) {
      const found = TESTED.exec(String(step.name));
      if (found && step.conclusion === "success") named.add(found[1]);
    }
  }
  if (named.size === 0) return `${id} has no passed "Tested <sha>" step`;
  if (named.size > 1) return `${id} names ${String(named.size)} different tested commits`;
  const [testedSha] = named;
  const tested = await api(`git/commits/${testedSha}`);
  if (tested?.tree?.sha !== tree) {
    return `${id} tested tree ${short(tested?.tree?.sha)}, not this tree ${short(tree)}`;
  }
  if (run.event === "pull_request") {
    const parents = Array.isArray(tested.parents) ? tested.parents : [];
    if (parents.length !== 2 || parents[1]?.sha !== run.head_sha) {
      return `${id} names ${short(testedSha)}, which is not GitHub's merge of its head`;
    }
    if (tested.verification?.verified !== true) {
      return `${id} names ${short(testedSha)}, which GitHub did not sign`;
    }
  } else if (testedSha !== run.head_sha) {
    return `${id} names ${short(testedSha)}, not its own commit ${short(run.head_sha)}`;
  }
  return "";
}

const runAll = (reason) => ({ skip: false, reason, run: "" });

/**
 * Whether the checks may be skipped for this run's commit. `api(path)` answers a
 * GET of /repos/<owner>/<repo>/<path> or throws. Never throws itself.
 */
export async function decide({ env, api, workflow, intact = true }) {
  try {
    if (!intact) {
      return runAll("this copy of ci-already-tested.mjs does not match its stamp, so it was edited after it left the master");
    }
    const event = env.GITHUB_EVENT_NAME ?? "";
    if (!MAY_SKIP.has(event)) return runAll(`a ${event || "nameless"} run always runs its checks`);
    const repo = env.GITHUB_REPOSITORY ?? "";
    const sha = env.GITHUB_SHA ?? "";
    if (!/^[\w.-]+\/[\w.-]+$/.test(repo) || !SHA.test(sha)) {
      return runAll("GITHUB_REPOSITORY or GITHUB_SHA is missing");
    }
    const file = workflowFile(workflow, env);
    if (!file) return runAll("no workflow file to look for: pass --workflow <file>.yml");
    const path = `.github/workflows/${file}`;

    const commit = await api(`git/commits/${sha}`);
    const tree = commit?.tree?.sha;
    if (!SHA.test(tree ?? "")) return runAll(`GitHub gave no tree for ${short(sha)}`);

    // Where a pass of this tree could be: a run on this very commit, or the run
    // of the pull request that landed as it.
    const heads = [{ sha, event: "", label: `commit ${short(sha)}` }];
    const number = pullNumber(commit.message);
    const pulls = [];
    if (number !== null) {
      pulls.push(await api(`pulls/${String(number)}`));
    } else {
      const listed = await api(`commits/${sha}/pulls`);
      if (Array.isArray(listed)) pulls.push(...listed);
    }
    for (const pull of pulls) {
      if (pull?.merge_commit_sha === sha && SHA.test(pull.head?.sha ?? "")) {
        heads.push({ sha: pull.head.sha, event: "pull_request", label: `#${String(pull.number)}` });
      }
    }

    const doubts = [];
    const candidates = [];
    for (const head of heads) {
      const query = `head_sha=${head.sha}&per_page=${String(RUNS_PER_COMMIT)}${head.event ? `&event=${head.event}` : ""}`;
      const listed = await api(`actions/workflows/${file}/runs?${query}`);
      const runs = (Array.isArray(listed?.workflow_runs) ? listed.workflow_runs : [])
        .filter((run) => String(run.id) !== String(env.GITHUB_RUN_ID ?? ""))
        .filter((run) => run.status === "completed")
        .sort((a, b) => String(b.created_at).localeCompare(String(a.created_at)));
      if (runs.length === 0) {
        doubts.push(`no finished ${file} run on ${head.label}`);
        continue;
      }
      // The newest finished run speaks for its commit. An older pass under a
      // newer failure is a pass that did not hold.
      const [newest] = runs;
      if (newest.conclusion !== "success") {
        return runAll(`the newest finished ${file} run on ${head.label} ended ${String(newest.conclusion)}: ${String(newest.html_url)}`);
      }
      if (!candidates.some((run) => run.id === newest.id)) candidates.push(newest);
    }

    for (const run of candidates) {
      const why = await disproves(api, run, tree, repo, path);
      if (!why) {
        const line = `run ${String(run.id)} (${String(run.event)}) passed tree ${short(tree)}, exactly this commit's files, so the checks are not repeated: ${String(run.html_url)}`;
        return { skip: true, reason: line, run: String(run.html_url) };
      }
      doubts.push(why);
    }
    return runAll(doubts.length ? doubts.join("; ") : `nothing passed tree ${short(tree)}`);
  } catch (error) {
    return runAll(`GitHub could not be asked (${error instanceof Error ? error.message : String(error)})`);
  }
}

/** Whether this job's checkout is still exactly `GITHUB_SHA`. Never throws. */
export function vouch({ env, git }) {
  try {
    const sha = env.GITHUB_SHA ?? "";
    if (!SHA.test(sha)) return { ok: false, reason: "GITHUB_SHA is missing" };
    const head = git(["rev-parse", "HEAD"]).trim();
    if (head !== sha) return { ok: false, reason: `the checkout is ${short(head)}, not ${short(sha)}` };
    // Porcelain lines are "XY path": two status letters, a space, the path. Do
    // not trim the whole output first, or a leading " M" loses its column.
    const changed = git(["status", "--porcelain", "--untracked-files=no"]).split("\n").filter((line) => line.trim());
    if (changed.length > 0) {
      const files = changed.map((line) => line.slice(3)).slice(0, 5).join(", ");
      return { ok: false, reason: `the checks changed tracked files (${files}), so they did not test ${short(sha)} as committed` };
    }
    return { ok: true, reason: `the checks ran on ${short(sha)} and left its tracked files as they were` };
  } catch (error) {
    return { ok: false, reason: `git could not be asked (${error instanceof Error ? error.message : String(error)})` };
  }
}

const escapeData = (text) => text.replace(/%/g, "%25").replace(/\r/g, "%0D").replace(/\n/g, "%0A");
const escapeProperty = (text) => escapeData(text).replace(/:/g, "%3A").replace(/,/g, "%2C");

/**
 * Lines to print for vitest or jest JSON reports. A file over `seconds` gets a
 * warning unless it says why in a "slow-test-reason:" line. Never throws.
 */
export function slow({ reports, seconds = 30, cwd = process.cwd(), read = (f) => readFileSync(f, "utf8") }) {
  const lines = [];
  let total = 0;
  const over = [];
  for (const report of reports) {
    try {
      const parsed = JSON.parse(read(report));
      const results = Array.isArray(parsed?.testResults) ? parsed.testResults : [];
      if (results.length === 0) lines.push(`SLOW: ${report} lists no test files`);
      for (const result of results) {
        total += 1;
        const took = (Number(result.endTime) - Number(result.startTime)) / 1000;
        if (Number.isFinite(took) && took > seconds) over.push({ name: String(result.name), took });
      }
    } catch (error) {
      lines.push(`SLOW: could not read ${report} (${error instanceof Error ? error.message : String(error)})`);
    }
  }
  let reasoned = 0;
  for (const { name, took } of over.sort((a, b) => b.took - a.took)) {
    const shown = isAbsolute(name) ? relative(cwd, name) : name;
    let reason = "";
    try {
      reason = /slow-test-reason:\s*(.+)/.exec(read(name))?.[1]?.trim() ?? "";
    } catch {
      reason = "";
    }
    if (reason) {
      reasoned += 1;
      lines.push(`over ${String(seconds)} s with a written reason: ${shown} took ${took.toFixed(1)} s (${reason})`);
    } else {
      lines.push(
        `::warning file=${escapeProperty(shown)},title=${escapeProperty(`Test file over ${String(seconds)} s`)}::${escapeData(`${shown} took ${took.toFixed(1)} s. Make it faster, or say why in the file on a "slow-test-reason:" line. This warning never fails the run.`)}`,
      );
    }
  }
  lines.unshift(
    `SLOW: ${String(over.length)} of ${String(total)} test files over ${String(seconds)} s` +
      (over.length ? `, ${String(reasoned)} of them with a written reason` : ""),
  );
  return lines;
}

function output(key, value) {
  try {
    if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, `${key}=${value}\n`);
  } catch {
    // A step output that cannot be written leaves it empty, which means "run".
  }
}

function githubApi(env) {
  const base = (env.GITHUB_API_URL || "https://api.github.com").replace(/\/$/, "");
  const token = env.GH_TOKEN || env.GITHUB_TOKEN || "";
  return async (path) => {
    if (!token) throw new Error("GH_TOKEN is not set");
    const response = await fetch(`${base}/repos/${env.GITHUB_REPOSITORY}/${path}`, {
      headers: {
        accept: "application/vnd.github+json",
        authorization: `Bearer ${token}`,
        "x-github-api-version": "2022-11-28",
      },
      signal: AbortSignal.timeout(TIMEOUT_MS),
    });
    if (!response.ok) throw new Error(`GitHub answered ${String(response.status)} for ${path.split("?")[0]}`);
    return response.json();
  };
}

async function main(argv) {
  const self = fileURLToPath(import.meta.url);
  const [command, ...rest] = argv;
  const flag = (name) => {
    const at = rest.indexOf(name);
    return at === -1 ? undefined : rest[at + 1];
  };
  if (command === "decide") {
    let intact = false;
    try {
      intact = stampHolds(readFileSync(self, "utf8"));
    } catch {
      intact = false;
    }
    const answer = await decide({ env: process.env, api: githubApi(process.env), workflow: flag("--workflow"), intact });
    console.log(`${answer.skip ? "SKIP" : "RUN"}: ${answer.reason}`);
    output("skip", String(answer.skip));
    output("run", answer.run);
    return 0;
  }
  if (command === "vouch") {
    const git = (args) => execFileSync("git", args, { encoding: "utf8", timeout: TIMEOUT_MS });
    const answer = vouch({ env: process.env, git });
    console.log(`${answer.ok ? "VOUCH" : "NO VOUCH"}: ${answer.reason}`);
    output("ok", String(answer.ok));
    return 0;
  }
  if (command === "slow") {
    const seconds = Number(flag("--seconds") ?? 30);
    const reports = rest.filter((arg, i) => arg !== "--seconds" && rest[i - 1] !== "--seconds");
    const lines = slow({ reports, seconds: Number.isFinite(seconds) && seconds > 0 ? seconds : 30 });
    for (const line of lines) console.log(line);
    return 0;
  }
  if (command === "stamp") {
    const text = readFileSync(self, "utf8");
    const stamped = text.replace(STAMP, `const SELF_SHA256 = "${selfHash(text)}";`);
    writeFileSync(self, stamped);
    console.log(`stamped ${self}: ${selfHash(stamped)}`);
    return 0;
  }
  console.error("usage: ci-already-tested.mjs decide [--workflow <file>.yml] | vouch | slow [--seconds 30] <report.json>... | stamp");
  return 2;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  process.exitCode = await main(process.argv.slice(2));
}
