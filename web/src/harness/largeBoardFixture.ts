import type { Task, TaskWait } from "../api";
import type { SharedRepository, TaskCheck } from "../api/tasks";

/**
 * A board the size of a real one, about two hundred tasks, for looking at the
 * Tasks page as the operator sees it (ADR 0211): `?board=large`.
 *
 * Shaped like a live board rather than evenly spread. Blocked work is the
 * largest state, and most of it waits on a date or an outside party. Two
 * folders are one repository, as a worktree is. Some titles are long, because
 * real ones are, and a row has to survive them at phone width. Everything is
 * fictional and generated, the same on every load.
 */

const HIVE = "0199ffff-0000-7000-8000-000000000000";
const WORKERS = [
  "0199aaaa-0000-7000-8000-000000000002",
  "0199aaaa-0000-7000-8000-000000000003",
  "0199aaaa-0000-7000-8000-000000000004",
  "0199aaaa-0000-7000-8000-000000000005",
  "0199aaaa-0000-7000-8000-000000000006",
];

const orchardWeb: SharedRepository = { repository: "/home/you/projects/orchard-web/.git", label: "orchard-web" };
/** Two workers of one repository: one running, one asleep. */
export const LARGE_BOARD_SHARERS = [WORKERS[0], WORKERS[2]];
/** The repository they share. */
export const LARGE_BOARD_SHARED = orchardWeb;
const REPOSITORIES: { workspace: string; repository?: SharedRepository }[] = [
  { workspace: "/home/you/projects/orchard-web", repository: orchardWeb },
  // A second checkout of the same repository is the same repository.
  { workspace: "/home/you/projects/orchard-web-2", repository: orchardWeb },
  { workspace: "/home/you/projects/orchard-api", repository: { repository: "/home/you/projects/orchard-api/.git", label: "orchard-api" } },
  { workspace: "/home/you/projects/field-notes", repository: { repository: "/home/you/projects/field-notes/.git", label: "field-notes" } },
  { workspace: "/home/you/projects/meadow", repository: { repository: "/home/you/projects/meadow/.git", label: "meadow" } },
  { workspace: "/home/you/projects/hedgerow", repository: { repository: "/home/you/projects/hedgerow/.git", label: "hedgerow" } },
  // A folder no worker works in, which names itself.
  { workspace: "/home/you/scratch/one-off-script" },
];

const SUBJECTS = [
  "the checkout total", "nightly export", "the pricing page redirect", "invoice PDFs", "the sign-in banner",
  "search results paging", "the mobile menu", "webhook retries", "the release notes page", "image uploads",
  "the audit log", "password reset email", "the settings form", "map tiles", "the onboarding tour",
];
const VERBS = ["Fix", "Repair", "Speed up", "Tidy", "Explain", "Test", "Rework", "Measure"];
const LONG = " so that a visitor on a slow phone connection still sees the right page before the session finishes loading";

const ASKS = ["sign in to the store console and approve the listing", "send the signed contract", "confirm the new domain's DNS records"];
const PARTIES: [string, string][] = [
  ["Google Play", "the release reviewed"],
  ["App Store review", "the build approved"],
  ["the payment provider", "a test account enabled"],
  ["the hosting support desk", "the certificate reissued"],
];

const PRIORITIES: Task["priority"][] = ["normal", "normal", "high", "normal", "low", "urgent", "normal", "high"];

const HOUR = 3_600;
const DAY = 24 * HOUR;

type Plan = { state: Task["state"]; count: number };
const PLAN: Plan[] = [
  { state: "draft", count: 25 },
  { state: "ready", count: 30 },
  { state: "active", count: 6 },
  { state: "blocked", count: 85 },
  { state: "review", count: 20 },
  { state: "awaiting_release", count: 14 },
  { state: "completed", count: 20 },
];

function wait(kind: TaskWait["kind"], needs: string, party: string | null, resumeAt: number | null): TaskWait {
  return { kind, needs, party, resume_at: resumeAt, done_at: null, cleared: false };
}

export function largeBoardTasks(now: number): Task[] {
  const tasks: Task[] = [];
  let index = 0;
  for (const { state, count } of PLAN) {
    for (let within = 0; within < count; within += 1, index += 1) {
      const place = REPOSITORIES[index % REPOSITORIES.length];
      const subject = SUBJECTS[index % SUBJECTS.length];
      const title = `${VERBS[index % VERBS.length]} ${subject}${index % 9 === 4 ? LONG : ""}`;
      // Ages spread from minutes to weeks, and the time in the state is a part of the age.
      const age = (index * 7_919) % (21 * DAY) + 5 * 60;
      const inState = Math.floor(age * ((index % 5) + 1) / 6);
      const worker = state === "draft" || (state === "ready" && index % 4 === 0) ? null : WORKERS[index % WORKERS.length];
      const task: Task = {
        id: `0199cccc-0000-7000-8000-${String(index).padStart(12, "0")}`,
        hive_id: HIVE,
        title,
        description: `Fictional work on ${subject}, generated for a full-size board.`,
        operator_instruction: "",
        priority: PRIORITIES[index % PRIORITIES.length],
        workspace: place.workspace,
        repository: place.repository,
        state,
        next_move_owner: state === "completed" ? "nobody" : state === "awaiting_release" ? "release" : state === "active" || (state === "ready" && worker) ? "worker" : "queen",
        assigned_worker_id: worker,
        assigned_session_id: null,
        position: index,
        created_at: now - age,
        updated_at: now - Math.min(age, (index * 613) % (2 * DAY) + 60),
        state_entered_at: now - inState,
        closed_on_evidence: state === "completed" ? true : undefined,
        worked_here: true,
      };
      // No worker holds shared work (ADR 0198).
      if (state === "ready" && index % 7 === 3) Object.assign(task, { assigned_worker_id: null, workspace: orchardWeb.repository.replace("/.git", ""), repository: orchardWeb, shared: { ...orchardWeb, workers: LARGE_BOARD_SHARERS.map((id) => ({ id, name: "Orchard worker" })) } });
      if (state === "blocked") Object.assign(task, blockedShape(within, now));
      // An umbrella handed off with a Split line, before the settle sweep closes it (ADR 0227).
      if (state === "review" && within === 0) {
        task.split_into = [
          { task_id: "0199cccc-0000-7000-8000-000000000025", title: "Write the export page", state: "ready" },
          { task_id: "0199cccc-0000-7000-8000-000000000026", title: "Send the export email from the nightly job once the page is live", state: "draft" },
        ];
      }
      tasks.push(task);
    }
  }
  rankReady(tasks);
  return tasks;
}

/**
 * The places the server would give the Ready work (ADR 0262, ADR 0263): one
 * placed by hand, one broken for people, one due soon, one that waited too
 * long, the rest by priority, and one that waits on another task and so has
 * none. One has a proposal nobody has answered.
 */
function rankReady(tasks: Task[]) {
  const [held, ...ready] = tasks.filter((task) => task.state === "ready");
  held.prerequisites = [{ task_id: held.id, prerequisite_id: tasks[0].id, title: tasks[0].title, state: "active", assigned_worker_id: WORKERS[0], removed: false, reason: "Reads what it writes", created_at: held.created_at }];
  const tiers = ["urgent", "high", "normal", "low"] as const;
  ready.sort((left, right) => tiers.indexOf(left.priority) - tiers.indexOf(right.priority));
  const placed = ready[9];
  const waited = ready[ready.length - 1];
  waited.state_entered_at = waited.created_at = Math.floor(Date.now() / 1000) - 8 * DAY;
  const broken = ready[12];
  const due = ready[14];
  const soon = new Date(Date.now() + 3 * DAY * 1000);
  const dueOn = `${soon.getFullYear()}-${String(soon.getMonth() + 1).padStart(2, "0")}-${String(soon.getDate()).padStart(2, "0")}`;
  broken.importance = { impact: "broken_now" };
  due.importance = { due_on: dueOn };
  placed.importance = { proposed: { due_on: dueOn, impact: "dated_launch", reason: "The launch plan names this page for the first week.", by: "Orchard Web", at: placed.created_at } };
  const rest = ready.filter((task) => ![placed, broken, due, waited].includes(task));
  const order = [placed, broken, ...rest.filter((task) => task.priority === "urgent"), due, waited, ...rest.filter((task) => task.priority !== "urgent")];
  const queues = new Map<string | null, number>();
  order.forEach((task, index) => {
    const queue = task.shared?.repository ?? task.assigned_worker_id;
    const queue_place = (queues.get(queue) ?? 0) + 1;
    queues.set(queue, queue_place);
    const frees = index % 5 === 2 ? 3 : index % 7 === 3 ? 1 : 0;
    const waiting = frees === 0 ? "" : frees === 1 ? ", 1 task waits on it" : `, ${frees} tasks wait on it`;
    task.ready_order = {
      place: index + 1, queue_place, frees,
      tier: task === placed ? "placed" : task === broken ? "urgent" : task === due ? "due_soon" : task === waited ? "waited_too_long" : task.priority,
      placed_by: task === placed ? "operator" : null,
      reason: task === placed ? "placed by the operator" : task === broken ? `broken for people now${waiting}` : task === due ? `due ${soon.toLocaleDateString("en-US", { month: "short", day: "numeric" })}${waiting}` : `${task.priority} priority${task === waited ? ", Ready 8 days" : ""}${waiting}`,
    };
  });
}

/**
 * Of the blocked work, some waits on a date, some on a person, and some on a
 * task, one of which itself only waits on a date and one of which also waits
 * on Queen (ADR 0240).
 */
function blockedShape(within: number, now: number): Partial<Task> {
  const back = now + ((within * 5) % 14 + 1) * DAY + (within % 6) * HOUR;
  switch (within % 6) {
    case 0:
      return { lane: "waiting_on_others", next_move_owner: "operator", wait: wait("operator_action", ASKS[within % ASKS.length], null, null) };
    case 1:
      return { lane: "waiting_on_others", next_move_owner: "queen", wait: wait("queen", "a ruling on which release this belongs in", null, null) };
    case 2: {
      const [party, needs] = PARTIES[within % PARTIES.length];
      return { lane: "waiting_on_others", next_move_owner: "blocked", wait: wait("outside", needs, party, back) };
    }
    case 3:
      if (within % 12 === 9) {
        return { lane: "blocked", next_move_owner: "blocked", wait: wait("task", "the pacing change to settle first", null, null), lane_through: { task_id: "pacing", title: "Measure the pacing change", returns_at: back } };
      }
      // A task and a person: the row names both.
      return within % 24 === 3
        ? { lane: "blocked", next_move_owner: "queen", wait: wait("queen", "which contract version this follows", null, null), lane_through: { task_id: "contract", title: "Land the API contract", returns_at: null } }
        : { lane: "blocked", next_move_owner: "blocked", wait: wait("task", "the API contract to land first", null, null), lane_through: { task_id: "contract", title: "Land the API contract", returns_at: null } };
    default:
      return { lane: "scheduled", next_move_owner: "blocked", blocked_until: back, wait: wait("date", "the next billing cycle", null, back) };
  }
}

/** Checks of the large board's finished work (ADR 0324): one due and being
 * read, one due with nobody free, some for later and one not started. */
export function largeBoardChecks(now: number): TaskCheck[] {
  return Array.from({ length: 14 }, (_, index) => {
    const due = now + (index - 2) * 5 * HOUR;
    const started = index < 12;
    return {
      id: `0199cccc-0000-7000-8000-0000000000${String(index).padStart(2, "0")}`,
      checks_task_id: `0199dddd-0000-7000-8000-0000000000${String(index).padStart(2, "0")}`,
      checks_task_title: `${VERBS[index % VERBS.length]} ${SUBJECTS[index % SUBJECTS.length]}${index % 5 === 1 ? LONG : ""}`,
      what: index % 3 === 0 ? "the export timings in the API log" : "how many visitors reached the page after a slow sign-in, from the page-view counts of the two days after the release",
      after_seconds: DAY,
      environment: index % 4 === 0 ? "development" : "production",
      pass_when: "every export finishes inside 30 seconds",
      started_at: started ? due - DAY : null,
      due_at: started ? due : null,
      with_worker: index === 0 ? WORKERS[1] : null,
    };
  });
}

/** The finished tasks those checks are kept with. The second also keeps one
 * that failed and filed a task. */
export function largeBoardSettled(now: number): Task[] {
  const shape = largeBoardTasks(now)[0];
  return largeBoardChecks(now).map((check, index) => ({
    ...shape,
    id: check.checks_task_id,
    title: check.checks_task_title,
    state: "completed" as const,
    next_move_owner: "nobody" as const,
    assigned_worker_id: WORKERS[index % WORKERS.length],
    position: 1_000 + index,
    closed_on_evidence: true,
    checks: index === 1 ? [{
      ...check, id: "0199dddd-0000-7000-8000-000000000099", with_worker: null, result: "fail" as const,
      reading: "2 of 41 exports took longer than 30 seconds, the slowest 48", closed_at: now - DAY,
      follow_up_task_id: shape.id,
    }, check] : [check],
  }));
}
