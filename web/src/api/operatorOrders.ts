import { authenticatedFetch } from "./request";

/** What Swarm itself holds an order to (ADR 0250). */
export type OrderKind = "no_spare_workers";

/** One of the operator's recorded orders (ADR 0247). */
export type OperatorOrder = {
  id: string;
  /** The operator's words, as recorded. */
  words: string;
  kind?: OrderKind;
  recorded_at: number;
  /** null is "until the operator lifts it". */
  ends_at: number | null;
  source: "board" | "card";
  decision_id: string | null;
  lifted_at: number | null;
};

export type OperatorOrders = {
  /** Every order in force, oldest first. */
  in_force: OperatorOrder[];
  /** Orders that ended in the last week, newest first. */
  ended: OperatorOrder[];
  next_morning: number | null;
  morning_label: string | null;
};

export async function fetchOperatorOrders(token: string, signal?: AbortSignal): Promise<OperatorOrders> {
  const response = await authenticatedFetch(token, "/api/v1/operator-orders", { signal });
  return response.json() as Promise<OperatorOrders>;
}

/** Lifts one order in force. It takes the operator's own credential (ADR 0247). */
export async function liftOperatorOrder(token: string, id: string): Promise<OperatorOrder> {
  const response = await authenticatedFetch(token, `/api/v1/operator-orders/${encodeURIComponent(id)}/lift`, { method: "POST" });
  return response.json() as Promise<OperatorOrder>;
}
