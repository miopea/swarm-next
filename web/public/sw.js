const ICON = "/swarm-app-icon-192.png?v=queen-20260812";

self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (event) => event.waitUntil(clients.claim()));

self.addEventListener("push", (event) => {
  let payload = {
    title: "Your Hive needs you",
    body: "Open Swarm to review a decision.",
    tag: "swarm-attention",
    url: "/?surface=decisions",
    urgency: "normal",
  };
  try {
    if (event.data) payload = { ...payload, ...event.data.json() };
  } catch {
    // Encrypted payload could not be decoded; the plain alert still says to look.
  }
  if (typeof payload.clear === "string") {
    event.waitUntil(takeDown(payload.clear));
    return;
  }
  const offered = Array.isArray(payload.actions) ? payload.actions : [];
  event.waitUntil(self.registration.showNotification(payload.title, {
    body: payload.body,
    tag: payload.tag,
    icon: ICON,
    badge: ICON,
    renotify: payload.urgency === "time_sensitive",
    actions: offered.map((action, index) => ({
      action: `${action.kind}:${index}`,
      title: action.title,
      ...(action.kind === "reply" ? { type: "text", placeholder: action.placeholder } : {}),
    })),
    data: { url: payload.url, decisionId: payload.decision_id, title: payload.title, tag: payload.tag, actions: offered },
  }));
});

/** How long a handled notification says so before it goes. */
const HANDLED_SHOWN_MS = 3000;

/**
 * Takes down a notification whose item was handled somewhere else (ADR 0362).
 *
 * A browser expects each push to show something, and puts up a notice of its
 * own when one does not. So the notification quietly says it was handled, and
 * goes once this push is over. Where Swarm is on screen nothing is expected.
 */
async function takeDown(tag) {
  const shown = await self.registration.getNotifications({ tag });
  const windows = await clients.matchAll({ type: "window", includeUncontrolled: true });
  const answeredHere = shown.some((one) => one.title.startsWith("Sent: "));
  if (answeredHere) return;
  if (windows.some((one) => one.visibilityState === "visible")) {
    shown.forEach((one) => one.close());
    return;
  }
  await self.registration.showNotification("Already handled", {
    body: shown[0]?.title, tag, icon: ICON, badge: ICON, silent: true, data: { url: "/?surface=decisions", tag },
  });
  // Not waited for: the browser counts what shows when this push ends. If the
  // worker is stopped first, what is left is still true.
  setTimeout(async () => {
    const left = await self.registration.getNotifications({ tag });
    left.filter((one) => one.title === "Already handled").forEach((one) => one.close());
  }, HANDLED_SHOWN_MS);
}

/** Tells Swarm this device closed one, so it is not sent or cleared again. */
async function reportClosed(tag) {
  const controller = new AbortController();
  const deadline = setTimeout(() => controller.abort(), 2000);
  try {
    const subscription = await self.registration.pushManager.getSubscription();
    if (!tag || !subscription) return;
    await fetch("/api/v1/notifications/closed", {
      method: "POST",
      credentials: "same-origin",
      signal: controller.signal,
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ endpoint: subscription.endpoint, tag }),
    });
  } catch {
    // At worst this device is told once more that it was handled.
  } finally {
    clearTimeout(deadline);
  }
}

self.addEventListener("notificationclose", (event) => {
  event.waitUntil(reportClosed(event.notification.data?.tag));
});

/** How long an answer may take before the phone says it was not confirmed. */
const ANSWER_DEADLINE_MS = 15000;
/** How long "Sent" stays before it clears itself. */
const SENT_SHOWN_MS = 4000;

/**
 * What a press means: an answer to send, or undefined to open the card.
 *
 * A browser without typed replies shows the Reply button as a plain one, so
 * it arrives with no text and opens the card instead.
 */
function answerFrom(event) {
  const data = event.notification.data || {};
  const [kind, index] = (event.action || "").split(":");
  if (!data.decisionId) return undefined;
  if (kind === "choice") return { decision_id: data.decisionId, choice: data.actions?.[Number(index)]?.choice };
  if (kind === "reply" && event.reply?.trim()) return { decision_id: data.decisionId, words: event.reply.trim() };
  return undefined;
}

/** Sends an answer and says on the same notification whether it was recorded. */
async function sendAnswer(data, answer) {
  const say = (title, body) => self.registration.showNotification(title, {
    body, tag: data.tag, icon: ICON, badge: ICON, silent: true, data: { url: data.url },
  });
  const controller = new AbortController();
  const deadline = setTimeout(() => controller.abort(), ANSWER_DEADLINE_MS);
  let response;
  let result = {};
  try {
    response = await fetch("/api/v1/notifications/answer", {
      method: "POST",
      credentials: "same-origin",
      signal: controller.signal,
      headers: { "content-type": "application/json" },
      body: JSON.stringify(answer),
    });
    result = await response.json().catch(() => ({}));
  } catch {
    // Lost or too slow: it may have arrived, so never say it did not.
    await say("Your answer was not confirmed", `Tap to check it. ${data.title}`);
    return;
  } finally {
    clearTimeout(deadline);
  }
  if (response.ok) {
    await say(`Sent: ${result.recorded}`, data.title);
    await new Promise((resolve) => setTimeout(resolve, SENT_SHOWN_MS));
    const shown = await self.registration.getNotifications({ tag: data.tag });
    // Only this message: a new question may have taken its place meanwhile.
    shown.filter((one) => one.title.startsWith("Sent: ")).forEach((one) => one.close());
    return;
  }
  const why = response.status === 401 ? "Sign in to Swarm on this device first. Tap to open it."
    : response.status === 409 ? "It was already answered or withdrawn. Tap to see it."
      : `${result.message || "Swarm could not record it."} Tap to answer it there.`;
  await say("Your answer was not recorded", `${why}\n${data.title}`);
}

/**
 * Reports what this handler decided, because nothing here is observable.
 *
 * A notification click runs in the service worker: no console anyone reads, no
 * page to inspect, and the failure the operator reports is "nothing happens",
 * which looks exactly like the handler never running.
 */
async function trace(windows, visible, action, surface, detail) {
  const controller = new AbortController();
  const deadline = setTimeout(() => controller.abort(), 2000);
  try {
    await fetch("/api/v1/notifications/click-trace", {
      method: "POST",
      credentials: "same-origin",
      signal: controller.signal,
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ windows, visible, action, surface, detail: detail || null }),
    });
  } catch {
    // Tracing must never be the reason a notification fails to open anything.
  } finally {
    clearTimeout(deadline);
  }
}

self.addEventListener("notificationclick", (event) => {
  const answer = answerFrom(event);
  event.notification.close();
  event.waitUntil(reportClosed(event.notification.data?.tag));
  if (answer) {
    event.waitUntil(sendAnswer(event.notification.data, answer));
    return;
  }
  const target = new URL(event.notification.data?.url || "/?surface=decisions", self.location.origin).href;
  const surface = new URL(target).searchParams.get("surface") || "decisions";
  const decision = new URL(target).searchParams.get("decision") || undefined;
  event.waitUntil((async () => {
    let windows = [];
    let detail = null;
    try {
      windows = await clients.matchAll({ type: "window", includeUncontrolled: true });
    } catch (error) {
      detail = String(error);
    }
    const visible = windows.filter((candidate) => candidate.visibilityState === "visible");
    const client = visible[0] || windows[0];

    if (client) {
      client.postMessage({ type: "swarm-show-surface", surface, ...(decision ? { decision } : {}) });
      try {
        // Focus first, while the click's activation is still fresh. Awaiting
        // navigate() before this spent it, and focus() then did nothing at all
        // — which is why the app stopped coming forward when the previous
        // version of this handler shipped.
        await client.focus();
        if ("navigate" in client) {
          try {
            await client.navigate(target);
          } catch {
            // The page was told where to go by the message above.
          }
        }
        await trace(windows.length, visible.length, "focus", surface);
        return;
      } catch (error) {
        // A window that cannot be focused is no better than no window.
        detail = String(error);
      }
    }

    try {
      await clients.openWindow(target);
      // Diagnostics run only after the user-facing action, never ahead of
      // openWindow while transient notification-click activation is available.
      await trace(windows.length, visible.length, "open", surface, detail);
    } catch (error) {
      await trace(windows.length, visible.length, "none", surface, String(error));
    }
  })());
});
