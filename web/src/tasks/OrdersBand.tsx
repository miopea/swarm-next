import { useEffect, useState } from "react";
import { fetchOperatorOrders, liftOperatorOrder, type OperatorOrder } from "../api/operatorOrders";
import { RuntimeRequestError } from "../api/request";

/** How long a lifted order stays in the band, saying so. */
const LIFTED_SHOWN_SECONDS = 24 * 3600;

/** What Swarm itself does with an order of each kind (ADR 0250). */
const KIND_EFFECT: Record<NonNullable<OperatorOrder["kind"]>, string> = {
  no_spare_workers: "Swarm and Queen wake no spare worker while it is in force. Your own Start button still starts one.",
};

function moment(seconds: number): string {
  return new Date(seconds * 1000).toLocaleString(undefined, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
}

function endText(order: OperatorOrder): string {
  return order.ends_at === null ? "Until you lift it" : `Until ${moment(order.ends_at)}`;
}

/**
 * The orders band on the board (ADR 0288): each of the operator's orders in
 * force, with the one button that lifts it. A card's answer lifts nothing, so
 * this is where an order ends early.
 */
export function OrdersBand({ operatorToken, refreshKey }: { operatorToken: string; refreshKey?: string }) {
  const [inForce, setInForce] = useState<OperatorOrder[]>([]);
  const [lifted, setLifted] = useState<OperatorOrder[]>([]);
  const [lifting, setLifting] = useState<string | null>(null);
  const [failure, setFailure] = useState<{ id: string; message: string } | null>(null);
  const [reload, setReload] = useState(0);

  useEffect(() => {
    const controller = new AbortController();
    fetchOperatorOrders(operatorToken, controller.signal)
      .then((orders) => {
        const since = Date.now() / 1000 - LIFTED_SHOWN_SECONDS;
        setInForce(orders.in_force);
        setLifted(orders.ended.filter((order) => order.lifted_at !== null && order.lifted_at >= since));
      })
      .catch((error: unknown) => {
        // A board that cannot read its orders shows none rather than a stale list.
        if (!(error instanceof DOMException && error.name === "AbortError")) { setInForce([]); setLifted([]); }
      });
    return () => controller.abort();
  }, [operatorToken, refreshKey, reload]);

  async function lift(order: OperatorOrder) {
    setLifting(order.id);
    setFailure(null);
    try {
      const done = await liftOperatorOrder(operatorToken, order.id);
      setInForce((current) => current.filter((candidate) => candidate.id !== order.id));
      setLifted((current) => [done, ...current.filter((candidate) => candidate.id !== order.id)]);
      setReload((count) => count + 1);
    } catch (error) {
      const message = error instanceof RuntimeRequestError && error.reason ? error.reason : "The order was not lifted. Try again.";
      setFailure({ id: order.id, message });
    } finally {
      setLifting(null);
    }
  }

  if (inForce.length === 0 && lifted.length === 0) return null;
  return (
    <section className="orders-band" aria-labelledby="orders-band-heading">
      <div className="orders-band-header">
        <p className="eyebrow">Your orders</p>
        <h3 id="orders-band-heading">{inForce.length === 0 ? "No order in force" : inForce.length === 1 ? "1 order in force" : `${inForce.length} orders in force`}</h3>
      </div>
      <ul>
        {inForce.map((order) => (
          <li key={order.id} className="orders-band-order">
            <div className="orders-band-words">
              <q>{order.words}</q>
              <small>{endText(order)} · recorded {moment(order.recorded_at)}</small>
              {order.kind ? <small className="orders-band-effect">{KIND_EFFECT[order.kind]}</small> : null}
              {failure?.id === order.id ? <small className="orders-band-failure" role="alert">{failure.message}</small> : null}
            </div>
            <button type="button" disabled={lifting !== null} aria-label={`Lift the order “${order.words}”`} onClick={() => void lift(order)}>
              {lifting === order.id ? "Lifting…" : "Lift"}
            </button>
          </li>
        ))}
        {lifted.map((order) => (
          <li key={order.id} className="orders-band-order orders-band-lifted">
            <div className="orders-band-words">
              <q>{order.words}</q>
              <small>Lifted {moment(order.lifted_at ?? order.recorded_at)}</small>
            </div>
          </li>
        ))}
      </ul>
    </section>
  );
}
