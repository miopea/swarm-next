import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { OrdersBand } from "./OrdersBand";

afterEach(() => { cleanup(); vi.unstubAllGlobals(); });
const reply = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
const ORDER = {
  id: "0199aaaa-0000-7000-8000-0000000000e2",
  words: "No spare workers until the system is shown to work",
  kind: "no_spare_workers",
  recorded_at: 1789023600,
  ends_at: null,
  source: "card",
  decision_id: null,
  lifted_at: null,
};

/** A fake Hive whose one order is in force until the Lift press lifts it. */
function hive(liftStatus = 200) {
  let liftedAt: number | null = null;
  const fetch = vi.fn().mockImplementation((input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    if (url.endsWith("/lift") && init?.method === "POST") {
      if (liftStatus !== 200) return Promise.resolve(reply({ code: "operator_order_ended", message: "That order has already ended." }, liftStatus));
      liftedAt = Math.floor(Date.now() / 1000);
      return Promise.resolve(reply({ ...ORDER, lifted_at: liftedAt }));
    }
    const lifted = liftedAt === null ? [] : [{ ...ORDER, lifted_at: liftedAt }];
    return Promise.resolve(reply({ in_force: liftedAt === null ? [ORDER] : [], ended: lifted, next_morning: null, morning_label: null }));
  });
  vi.stubGlobal("fetch", fetch);
  return fetch;
}

/** ADR 0288: one press on the board lifts the order, and the band then says it is lifted. */
test("the operator lifts an order in force with one press, and the band shows it lifted", async () => {
  const fetch = hive();
  render(<OrdersBand operatorToken="secret" />);
  const band = await screen.findByRole("region", { name: "1 order in force" });
  expect(within(band).getByText(ORDER.words)).toBeInTheDocument();
  expect(within(band).getByText("Until you lift it", { exact: false })).toBeInTheDocument();
  expect(within(band).getByText(/wake no spare worker/)).toBeInTheDocument();

  fireEvent.click(within(band).getByRole("button", { name: `Lift the order “${ORDER.words}”` }));
  expect(await screen.findByRole("region", { name: "No order in force" })).toBeInTheDocument();
  expect(screen.getByText(/^Lifted /)).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: /Lift/ })).not.toBeInTheDocument();

  const lifts = fetch.mock.calls.filter(([, init]) => init?.method === "POST");
  expect(lifts).toHaveLength(1);
  expect(String(lifts[0]?.[0])).toBe(`/api/v1/operator-orders/${ORDER.id}/lift`);
  expect(new Headers(lifts[0]?.[1]?.headers).get("Authorization")).toBe("Bearer secret");
});

test("a refused lift keeps the order in force and says why", async () => {
  hive(409);
  render(<OrdersBand operatorToken="secret" />);
  const button = await screen.findByRole("button", { name: /Lift the order/ });
  fireEvent.click(button);
  expect(await screen.findByRole("alert")).toHaveTextContent("That order has already ended.");
  expect(screen.getByRole("region", { name: "1 order in force" })).toBeInTheDocument();
  await waitFor(() => expect(button).toBeEnabled());
});

test("a board with no order in force and none lifted today shows no band", async () => {
  const fetch = vi.fn().mockImplementation(() => Promise.resolve(reply({ in_force: [], ended: [{ ...ORDER, lifted_at: 1 }], next_morning: null, morning_label: null })));
  vi.stubGlobal("fetch", fetch);
  const { container } = render(<OrdersBand operatorToken="secret" />);
  await waitFor(() => expect(fetch).toHaveBeenCalledTimes(1));
  expect(container).toBeEmptyDOMElement();
});
