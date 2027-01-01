import { authenticatedFetch } from "../api/request";

/**
 * Takes down every Swarm notification this device shows, and tells Swarm.
 *
 * Opening Swarm shows what waits, so a notification left behind it only
 * repeats it, or is wrong once the item is handled (ADR 0362). A failure is
 * left alone: the next time Swarm comes to the front tries again.
 */
export async function clearShownNotifications(operatorToken: string): Promise<void> {
  if (!("serviceWorker" in navigator) || !("PushManager" in window)) return;
  try {
    const registration = await navigator.serviceWorker.getRegistration("/");
    if (!registration) return;
    (await registration.getNotifications()).forEach((shown) => shown.close());
    const subscription = await registration.pushManager.getSubscription();
    if (!subscription) return;
    await authenticatedFetch(operatorToken, "/api/v1/notifications/closed", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ endpoint: subscription.endpoint }),
    });
  } catch {
    // Nothing to tell the operator, and nothing broken from their side.
  }
}
