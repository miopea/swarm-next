import { afterEach, expect, test, vi } from "vitest";

import workerSource from "../../public/sw.js?raw";

/** Exercises the real `public/sw.js`: what it shows, and answers sent from it (ADR 0360). */
type Shown = { title: string; options: Record<string, unknown>; close: () => void };

function loadWorker(respond: (body: unknown) => Promise<unknown>) {
  const listeners = new Map<string, (event: unknown) => void>();
  const shown: Shown[] = [];
  const closed: string[] = [];
  const opened: string[] = [];
  const sent: { url: string; body: unknown }[] = [];
  const scope = {
    addEventListener: (name: string, handler: (event: unknown) => void) => listeners.set(name, handler),
    location: { origin: "https://swarm.example" },
    registration: {
      showNotification: (title: string, options: Record<string, unknown>) => {
        shown.push({ title, options, close: () => closed.push(title) });
        return Promise.resolve();
      },
      getNotifications: () => Promise.resolve(shown.slice(-1)),
    },
  };
  const clients = {
    matchAll: () => Promise.resolve([]),
    claim: () => Promise.resolve(),
    openWindow: (url: string) => { opened.push(url); return Promise.resolve(null); },
  };
  const fetchStub = (url: string, init: { body: string }) => {
    if (url.endsWith("click-trace")) return Promise.resolve({ ok: true });
    const body: unknown = JSON.parse(init.body);
    sent.push({ url, body });
    return respond(body);
  };
  // eslint-disable-next-line no-new-func -- the shipped worker is the subject.
  new Function("self", "clients", "fetch", workerSource)(scope, clients, fetchStub);

  const fire = async (name: string, event: Record<string, unknown>) => {
    let pending: Promise<unknown> = Promise.resolve();
    listeners.get(name)?.({ ...event, waitUntil: (work: Promise<unknown>) => { pending = work; } });
    await vi.runAllTimersAsync();
    await pending;
  };
  return { shown, closed, opened, sent, fire };
}

const PAYLOAD = {
  title: "Orchard: Release 2.4?",
  body: "All checks passed.",
  tag: "swarm-decision:card-1",
  url: "/?surface=decisions&decision=card-1",
  urgency: "normal",
  decision_id: "card-1",
  actions: [
    { kind: "choice", title: "Release it", choice: "Release it; undo it if it breaks" },
    { kind: "reply", title: "Reply", placeholder: "Your answer" },
  ],
};

async function press(action: string, respond: (body: unknown) => Promise<unknown>, reply?: string) {
  vi.useFakeTimers();
  const worker = loadWorker(respond);
  await worker.fire("push", { data: { json: () => PAYLOAD } });
  const [first] = worker.shown;
  await worker.fire("notificationclick", {
    action, reply, notification: { data: first.options.data, close: () => undefined },
  });
  return worker;
}
const answered = (status: number, body: unknown) => () =>
  Promise.resolve({ ok: status < 300, status, json: () => Promise.resolve(body) });

afterEach(() => vi.useRealTimers());

test("a notification shows its buttons, with a place to type on Reply", async () => {
  const { shown } = await press("", answered(200, {}));
  expect(shown[0].title).toBe("Orchard: Release 2.4?");
  expect(shown[0].options.actions).toEqual([
    { action: "choice:0", title: "Release it" },
    { action: "reply:1", title: "Reply", type: "text", placeholder: "Your answer" },
  ]);
});

test("a choice sends the card's whole label, says it was sent, and clears", async () => {
  const worker = await press("choice:0", answered(200, { recorded: "Release it" }));
  expect(worker.sent).toEqual([{
    url: "/api/v1/notifications/answer",
    body: { decision_id: "card-1", choice: "Release it; undo it if it breaks" },
  }]);
  expect(worker.shown.at(-1)?.title).toBe("Sent: Release it");
  expect(worker.closed).toEqual(["Sent: Release it"]);
  expect(worker.opened).toEqual([]);
});

test("a typed reply is sent as words", async () => {
  const worker = await press("reply:1", answered(200, { recorded: "Tonight" }), " Tonight ");
  expect(worker.sent[0].body).toEqual({ decision_id: "card-1", words: "Tonight" });
});

test.each([["a tap", "", undefined], ["Reply without typing", "reply:1", undefined], ["Reply left empty", "reply:1", " "]])(
  "%s opens that card and sends nothing", async (_name, action, reply) => {
    const worker = await press(action, answered(200, {}), reply);
    expect(worker.sent).toEqual([]);
    expect(worker.opened).toEqual(["https://swarm.example/?surface=decisions&decision=card-1"]);
  },
);

test.each([
  [401, "Sign in"], [409, "already answered"], [500, "could not record"],
])("a %i says it was not recorded and stays", async (status, words) => {
  const worker = await press("choice:0", answered(status, {}));
  expect(worker.shown.at(-1)?.title).toBe("Your answer was not recorded");
  expect(worker.shown.at(-1)?.options.body).toContain(words);
  expect(worker.closed).toEqual([]);
});

test("a lost connection never claims the answer failed", async () => {
  const worker = await press("choice:0", () => Promise.reject(new Error("offline")));
  expect(worker.shown.at(-1)?.title).toBe("Your answer was not confirmed");
});
