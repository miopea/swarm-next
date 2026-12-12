import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import QueenTicketUpdatesSettings from "./QueenTicketUpdatesSettings";

afterEach(() => { cleanup(); vi.unstubAllGlobals(); });
const ok = (body: unknown) => new Response(JSON.stringify(body), { status: 200, headers: { "Content-Type": "application/json" } });

/** ADR 0258: off as a Hive starts, and turning it on says who reads a reply first and what stays the operator's. */
test("turning ticket updates on says what Swarm checks and what stays with the operator", async () => {
  const fetch = vi.fn().mockImplementation((_input: RequestInfo | URL, init?: RequestInit) => Promise.resolve(ok(
    init?.method === "PUT" ? { enabled: JSON.parse(String(init.body)).enabled } : { enabled: false },
  )));
  vi.stubGlobal("fetch", fetch);
  render(<QueenTicketUpdatesSettings operatorToken="secret" />);
  const toggle = screen.getByRole("checkbox", { name: /Queen posts ticket updates/ });
  await waitFor(() => expect(toggle).toBeEnabled());
  expect(toggle).not.toBeChecked();
  expect(screen.getByText("Off: every reply waits for you in Needs you.")).toBeInTheDocument();

  fireEvent.click(toggle);
  const status = await screen.findByRole("status");
  expect(status).toHaveTextContent("may read a reply before you do");
  expect(status).toHaveTextContent("a production deployment is recorded");
  expect(status).toHaveTextContent("promises, refuses or apologises stays with you");
  expect(String(fetch.mock.calls[1]?.[0])).toContain("/api/v1/runtime/queen-ticket-updates");
  expect(fetch.mock.calls[1]?.[1].body).toBe(JSON.stringify({ enabled: true }));
  expect(toggle).toBeChecked();
});

test("a failed save says so and leaves ticket updates as they were", async () => {
  vi.stubGlobal("fetch", vi.fn().mockImplementation((_input: RequestInfo | URL, init?: RequestInit) => Promise.resolve(
    init?.method === "PUT" ? new Response("{}", { status: 401 }) : ok({ enabled: false }),
  )));
  render(<QueenTicketUpdatesSettings operatorToken="secret" />);
  const toggle = screen.getByRole("checkbox", { name: /Queen posts ticket updates/ });
  await waitFor(() => expect(toggle).toBeEnabled());

  fireEvent.click(toggle);
  expect(await screen.findByRole("alert")).toHaveTextContent("was not saved");
  expect(toggle).not.toBeChecked();
});
