import { afterEach, beforeEach, expect, test, vi } from "vitest";

import workerSource from "../../public/sw.js?raw";

/** Exercises the real `public/sw.js`: taking a handled notification down (ADR 0362). */
const TAG = "swarm-decision:card-1";

type Shown = { title: string; tag: string; silent?: boolean; close: () => void };

function loadWorker(visible: boolean) {
  const listeners = new Map<string, (event: unknown) => void>();
  let shown: Shown[] = [];
  const reported: unknown[] = [];
  const show = (title: string, options: { tag: string; silent?: boolean }) => {
    const one: Shown = { title, ...options, close: () => { shown = shown.filter((other) => other !== one); } };
    shown = [...shown.filter((other) => other.tag !== options.tag), one];
    return Promise.resolve();
  };
  const scope = {
    addEventListener: (name: string, handler: (event: unknown) => void) => listeners.set(name, handler),
    location: { origin: "https://swarm.example" },
    registration: {
      showNotification: show,
      getNotifications: ({ tag }: { tag: string }) => Promise.resolve(shown.filter((one) => one.tag === tag)),
      pushManager: { getSubscription: () => Promise.resolve({ endpoint: "https://push.example/phone" }) },
    },
  };
  const clients = { matchAll: () => Promise.resolve([{ visibilityState: visible ? "visible" : "hidden" }]) };
  const fetchStub = (url: string, init: { body: string }) => {
    reported.push({ url, body: JSON.parse(init.body) as unknown });
    return Promise.resolve({ ok: true });
  };
  // eslint-disable-next-line no-new-func -- the shipped worker is the subject.
  new Function("self", "clients", "fetch", workerSource)(scope, clients, fetchStub);
  const fire = async (name: string, event: Record<string, unknown>) => {
    const pending: Promise<unknown>[] = [];
    listeners.get(name)?.({ ...event, waitUntil: (work: Promise<unknown>) => pending.push(work) });
    await Promise.all(pending);
  };
  return { show, shown: () => shown, reported, fire };
}
const clearPush = { data: { json: () => ({ clear: TAG }) } };

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

test("a handled notification says so quietly, then goes, and leaves the others", async () => {
  const worker = loadWorker(false);
  await worker.show("Orchard: Release 2.4?", { tag: TAG });
  await worker.show("Garden: Which colour?", { tag: "swarm-decision:card-2" });
  await worker.fire("push", clearPush);
  expect(worker.shown().find((one) => one.tag === TAG)).toMatchObject({ title: "Already handled", silent: true });
  await vi.runAllTimersAsync();
  expect(worker.shown().map((one) => one.title)).toEqual(["Garden: Which colour?"]);
});

test("it goes at once while Swarm is on screen", async () => {
  const worker = loadWorker(true);
  await worker.show("Orchard: Release 2.4?", { tag: TAG });
  await worker.fire("push", clearPush);
  expect(worker.shown()).toEqual([]);
});

test("a new question under the same tag is not taken down with the old one", async () => {
  const worker = loadWorker(false);
  await worker.fire("push", clearPush);
  await worker.show("Orchard: Release 2.5?", { tag: TAG });
  await vi.runAllTimersAsync();
  expect(worker.shown().map((one) => one.title)).toEqual(["Orchard: Release 2.5?"]);
});

test("the message that an answer was sent is left to finish", async () => {
  const worker = loadWorker(false);
  await worker.show("Sent: Release it", { tag: TAG });
  await worker.fire("push", clearPush);
  expect(worker.shown().map((one) => one.title)).toEqual(["Sent: Release it"]);
});

test("closing one tells Swarm which device closed which", async () => {
  const worker = loadWorker(false);
  await worker.fire("notificationclose", { notification: { data: { tag: TAG } } });
  expect(worker.reported).toEqual([{
    url: "/api/v1/notifications/closed", body: { endpoint: "https://push.example/phone", tag: TAG },
  }]);
});
