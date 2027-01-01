import { afterEach, expect, test, vi } from "vitest";

import { clearShownNotifications } from "./clearShownNotifications";

afterEach(() => { vi.unstubAllGlobals(); Reflect.deleteProperty(navigator, "serviceWorker"); });

function device(subscription: { endpoint: string } | null) {
  const close = vi.fn();
  vi.stubGlobal("PushManager", class {});
  Object.defineProperty(navigator, "serviceWorker", {
    configurable: true,
    value: { getRegistration: () => Promise.resolve({
      getNotifications: () => Promise.resolve([{ close }, { close }]),
      pushManager: { getSubscription: () => Promise.resolve(subscription) },
    }) },
  });
  const fetchStub = vi.fn((_url: string, _init: { body: string }) => Promise.resolve(new Response(null, { status: 204 })));
  vi.stubGlobal("fetch", fetchStub);
  return { close, fetchStub };
}

test("opening Swarm closes every notification here and says which device did", async () => {
  const { close, fetchStub } = device({ endpoint: "https://push.example/phone" });
  await clearShownNotifications("token");
  expect(close).toHaveBeenCalledTimes(2);
  expect(fetchStub.mock.calls[0][0]).toContain("/api/v1/notifications/closed");
  expect(JSON.parse(fetchStub.mock.calls[0][1].body)).toEqual({ endpoint: "https://push.example/phone" });
});

test("a device that no longer takes notifications still closes what it shows", async () => {
  const { close, fetchStub } = device(null);
  await clearShownNotifications("token");
  expect(close).toHaveBeenCalledTimes(2);
  expect(fetchStub).not.toHaveBeenCalled();
});
