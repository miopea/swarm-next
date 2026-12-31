import { afterEach, beforeEach, expect, test, vi } from "vitest";

import type { OperatorPresence } from "../api";
import { PresenceController } from "./PresenceController";

const atHive: OperatorPresence = { mode: "at_hive", manual_mode: null, source: "active_device" };
const originalUserAgent = navigator.userAgent;
const originalHasFocus = document.hasFocus;

beforeEach(() => {
  vi.useFakeTimers();
  document.hasFocus = () => true;
  window.localStorage.clear();
  Object.defineProperty(document, "visibilityState", { configurable: true, value: "visible" });
});

afterEach(() => {
  vi.useRealTimers();
  document.hasFocus = originalHasFocus;
  vi.unstubAllGlobals();
  Object.defineProperty(navigator, "userAgent", { configurable: true, value: originalUserAgent });
});

test("owns one heartbeat and one listener set across repeated starts", async () => {
  const observe = vi.fn().mockResolvedValue(atHive);
  const onPresence = vi.fn();
  const setIntervalSpy = vi.spyOn(window, "setInterval");
  const clearIntervalSpy = vi.spyOn(window, "clearInterval");
  const controller = new PresenceController(observe, () => Date.now());

  controller.start("first", onPresence, vi.fn());
  controller.start("second", onPresence, vi.fn());
  await vi.runAllTicks();

  expect(setIntervalSpy).toHaveBeenCalledTimes(2);
  expect(clearIntervalSpy).toHaveBeenCalledTimes(1);
  expect(observe).toHaveBeenCalledTimes(2);
  window.dispatchEvent(new KeyboardEvent("keydown", { key: "a" }));
  await vi.runAllTicks();
  expect(observe).toHaveBeenCalledTimes(2);

  await vi.advanceTimersByTimeAsync(60_000);
  expect(observe).toHaveBeenCalledTimes(3);
  controller.stop();
  expect(clearIntervalSpy).toHaveBeenCalledTimes(2);
});

test("an unfocused visible window stays inactive until an actual focus return", async () => {
  const observe = vi.fn().mockResolvedValue(atHive);
  const controller = new PresenceController(observe);
  document.hasFocus = () => false;
  controller.start("secret", vi.fn(), vi.fn());
  await vi.runAllTicks();
  expect(observe.mock.calls.at(-1)?.slice(3)).toEqual(["hidden", false]);
  window.dispatchEvent(new KeyboardEvent("keydown", { key: "a" }));
  await vi.advanceTimersByTimeAsync(60_000);
  expect(observe.mock.calls.at(-1)?.slice(3)).toEqual(["hidden", false]);
  document.hasFocus = () => true;
  window.dispatchEvent(new Event("focus"));
  await vi.runAllTicks();
  expect(observe.mock.calls.at(-1)?.slice(3)).toEqual(["active", true]);
  document.hasFocus = () => false;
  window.dispatchEvent(new Event("blur"));
  await vi.runAllTicks();
  expect(observe.mock.calls.at(-1)?.slice(3)).toEqual(["hidden", false]);
  controller.stop();
});

test("visibility changes replace pending state without concurrent writes", async () => {
  let release: ((value: OperatorPresence) => void) | undefined;
  const observe = vi.fn().mockImplementation(() => new Promise<OperatorPresence>((resolve) => { release = resolve; }));
  const controller = new PresenceController(observe);
  controller.start("secret", vi.fn(), vi.fn());
  expect(observe).toHaveBeenCalledTimes(1);

  Object.defineProperty(document, "visibilityState", { configurable: true, value: "hidden" });
  document.dispatchEvent(new Event("visibilitychange"));
  expect(observe).toHaveBeenCalledTimes(1);
  release?.(atHive);
  await vi.runAllTicks();
  expect(observe).toHaveBeenCalledTimes(2);
  expect(observe.mock.calls[1]?.[3]).toBe("hidden");
  controller.stop();
});

test("unsupported lock detection stays an optional enhancement", async () => {
  const controller = new PresenceController(vi.fn().mockResolvedValue(atHive));
  const onLockState = vi.fn();
  controller.start("secret", vi.fn(), onLockState);
  expect(onLockState).toHaveBeenCalledWith("unsupported");
  await expect(controller.enableLockDetection()).resolves.toBe(false);
  controller.stop();
});

test("mobile devices never request desktop lock-detection permission", async () => {
  Object.defineProperty(navigator, "userAgent", { configurable: true, value: "Mozilla/5.0 Android Mobile" });
  vi.stubGlobal("IdleDetector", class IdleDetector {});
  const controller = new PresenceController(vi.fn().mockResolvedValue(atHive));
  const onLockState = vi.fn();

  controller.start("secret", vi.fn(), onLockState);

  expect(onLockState).toHaveBeenCalledWith("unsupported");
  await expect(controller.enableLockDetection()).resolves.toBe(false);
  controller.stop();
});

const scheduledNight: OperatorPresence = { mode: "night_watch", manual_mode: null, source: "scheduled" };

test("a Night Watch turned on by hand is not reported against on every key press", async () => {
  const byHand: OperatorPresence = { mode: "night_watch", manual_mode: "night_watch", source: "manual" };
  const observe = vi.fn().mockResolvedValue(byHand);
  const controller = new PresenceController(observe);
  controller.start("secret", vi.fn(), vi.fn());
  await vi.runAllTicks();
  controller.setPresence(byHand);
  const before = observe.mock.calls.length;
  for (const key of ["a", "b", "c"]) {
    window.dispatchEvent(new KeyboardEvent("keydown", { key }));
    await vi.runAllTicks();
  }
  expect(observe.mock.calls.length).toBe(before);
  controller.stop();
});

test("stale observations cannot replace a newer device state or mode", async () => {
  const replies: ((presence: OperatorPresence) => void)[] = [];
  const observe = vi.fn().mockImplementation(() => new Promise<OperatorPresence>((resolve) => replies.push(resolve)));
  const onPresence = vi.fn();
  const controller = new PresenceController(observe);
  controller.start("secret", onPresence, vi.fn());
  Object.defineProperty(document, "visibilityState", { configurable: true, value: "hidden" });
  document.dispatchEvent(new Event("visibilitychange"));
  replies[0](atHive);
  await vi.runAllTicks();
  expect(onPresence).not.toHaveBeenCalled();
  expect(observe).toHaveBeenCalledTimes(2);
  controller.setPresence(scheduledNight);
  replies[1]({ mode: "away", manual_mode: null, source: "inactive_device" });
  await vi.runAllTicks();
  expect(onPresence).not.toHaveBeenCalled();
  Object.defineProperty(document, "visibilityState", { configurable: true, value: "visible" });
  document.dispatchEvent(new Event("visibilitychange"));
  expect(observe.mock.lastCall?.[4]).toBe(true);
  replies[2](atHive);
  await vi.runAllTicks();
  expect(onPresence).toHaveBeenCalledOnce();
  expect(onPresence).toHaveBeenCalledWith(atHive);
  controller.stop();
});

test("desktop return survives a heartbeat queued behind another observation", async () => {
  const replies: ((presence: OperatorPresence) => void)[] = [];
  const observe = vi.fn().mockImplementation(() => new Promise<OperatorPresence>((resolve) => replies.push(resolve)));
  const controller = new PresenceController(observe);
  controller.start("secret", vi.fn(), vi.fn());
  controller.setPresence(scheduledNight);
  window.dispatchEvent(new KeyboardEvent("keydown", { key: "a" }));
  await vi.advanceTimersByTimeAsync(60_000);
  expect(observe).toHaveBeenCalledTimes(1);
  replies[0](atHive);
  await vi.runAllTicks();
  expect(observe.mock.lastCall?.[4]).toBe(true);
  controller.stop();
  replies[1](atHive);
  await vi.runAllTicks();
});

test("permission requests coalesce and a late grant cannot resurrect a stopped controller", async () => {
  let grant!: (permission: string) => void;
  const start = vi.fn().mockResolvedValue(undefined);
  class FakeIdleDetector extends EventTarget {
    static requestPermission = vi.fn(() => new Promise<string>((resolve) => { grant = resolve; }));
    start = start;
  }
  vi.stubGlobal("IdleDetector", FakeIdleDetector);
  const oldStates = vi.fn();
  const newStates = vi.fn();
  const controller = new PresenceController(vi.fn().mockResolvedValue(atHive));
  controller.start("old", vi.fn(), oldStates);
  const first = controller.enableLockDetection();
  const second = controller.enableLockDetection();
  expect(FakeIdleDetector.requestPermission).toHaveBeenCalledOnce();
  expect(first).toBe(second);
  controller.stop();
  controller.start("new", vi.fn(), newStates);
  grant("granted");
  await expect(first).resolves.toBe(false);
  expect(start).not.toHaveBeenCalled();
  expect(newStates).toHaveBeenCalledTimes(1);
  expect(oldStates).not.toHaveBeenCalledWith("enabled");
  controller.stop();
});

test("desktop entry and deliberate return are distinct from background heartbeats", async () => {
  const observe = vi.fn().mockResolvedValue(atHive);
  const controller = new PresenceController(observe);
  controller.start("secret", vi.fn(), vi.fn());
  await vi.runAllTicks();
  expect(observe.mock.lastCall?.[4]).toBe(true);
  await vi.advanceTimersByTimeAsync(60_000);
  expect(observe.mock.lastCall?.[4]).toBe(false);
  controller.setPresence(scheduledNight);
  window.dispatchEvent(new KeyboardEvent("keydown", { key: "a" }));
  await vi.runAllTicks();
  expect(observe.mock.lastCall?.[4]).toBe(true);
  controller.stop();
});

test("mobile entry cannot produce a desktop-return command", async () => {
  Object.defineProperty(navigator, "userAgent", { configurable: true, value: "Android Mobile" });
  const observe = vi.fn().mockResolvedValue(atHive);
  const controller = new PresenceController(observe);
  controller.start("secret", vi.fn(), vi.fn());
  await vi.runAllTicks();
  expect(observe.mock.lastCall?.[4]).toBe(false);
  controller.stop();
});

test("granted desktop lock detection becomes enabled and reports locked presence", async () => {
  class FakeIdleDetector extends EventTarget {
    static requestPermission = vi.fn().mockResolvedValue("granted");
    screenState: "locked" | "unlocked" = "locked";
    userState: "active" | "idle" = "active";
    start = vi.fn().mockResolvedValue(undefined);
  }
  vi.stubGlobal("IdleDetector", FakeIdleDetector);
  const observe = vi.fn().mockResolvedValue({ mode: "away", manual_mode: null, source: "screen_locked" });
  const states: string[] = [];
  const controller = new PresenceController(observe);
  controller.start("secret", vi.fn(), (state) => states.push(state));
  await vi.runAllTicks();

  await expect(controller.enableLockDetection()).resolves.toBe(true);
  await vi.runAllTicks();

  expect(FakeIdleDetector.requestPermission).toHaveBeenCalledOnce();
  expect(states).toContain("enabling");
  expect(states.at(-1)).toBe("enabled");
  expect(observe.mock.calls.some((call) => call[3] === "locked")).toBe(true);
  for (const visibility of ["hidden", "visible"]) {
    Object.defineProperty(document, "visibilityState", { configurable: true, value: visibility });
    document.dispatchEvent(new Event("visibilitychange"));
    await vi.runAllTicks();
    expect(observe.mock.lastCall?.[3]).toBe("locked");
  }
  controller.stop();
});

test("unlock restores visibility-derived presence without a new controller", async () => {
  let detector: FakeIdleDetector;
  class FakeIdleDetector extends EventTarget {
    static requestPermission = vi.fn().mockResolvedValue("granted");
    screenState = "locked";
    userState = "active";
    constructor() { super(); detector = this; }
    start = vi.fn().mockResolvedValue(undefined);
  }
  vi.stubGlobal("IdleDetector", FakeIdleDetector);
  const observe = vi.fn().mockResolvedValue(atHive);
  const controller = new PresenceController(observe);
  controller.start("secret", vi.fn(), vi.fn());
  await controller.enableLockDetection();
  await vi.runAllTicks();
  detector!.screenState = "unlocked";
  detector!.dispatchEvent(new Event("change"));
  await vi.runAllTicks();
  expect(observe.mock.lastCall?.[3]).toBe("active");
  controller.stop();
});
