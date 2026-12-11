import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import SpareWorkersSettings from "./SpareWorkersSettings";

afterEach(() => { cleanup(); vi.unstubAllGlobals(); });
const ok = (body: unknown) => new Response(JSON.stringify(body), { status: 200, headers: { "Content-Type": "application/json" } });
const DEFAULTS = { run_below_percent: 70, stand_down_above_percent: 85 };

/** ADR 0250: the operator's defaults show, and changing them takes one save. */
test("the spare worker limits show the defaults and save what the operator types", async () => {
  const fetch = vi.fn().mockImplementation((_input: RequestInfo | URL, init?: RequestInit) => Promise.resolve(ok(
    init?.method === "PUT" ? JSON.parse(String(init.body)) : DEFAULTS,
  )));
  vi.stubGlobal("fetch", fetch);
  render(<SpareWorkersSettings operatorToken="secret" />);
  const run = screen.getByRole("textbox", { name: /Wake spare workers while weekly usage is under/ });
  const standDown = screen.getByRole("textbox", { name: /Stand resting spare workers down above/ });
  await waitFor(() => expect(run).toHaveValue("70"));
  expect(standDown).toHaveValue("85");
  const save = screen.getByRole("button", { name: "Save limits" });
  expect(save).toBeDisabled();

  fireEvent.change(run, { target: { value: "60" } });
  fireEvent.change(standDown, { target: { value: "90" } });
  fireEvent.click(save);
  expect(await screen.findByRole("status")).toHaveTextContent("Saved");
  expect(String(fetch.mock.calls[1]?.[0])).toContain("/api/v1/runtime/spare-workers");
  expect(fetch.mock.calls[1]?.[1].body).toBe(JSON.stringify({ run_below_percent: 60, stand_down_above_percent: 90 }));
  expect(run).toHaveValue("60");
});

test("a wake limit above the stand-down limit is refused before anything is sent", async () => {
  const fetch = vi.fn().mockImplementation(() => Promise.resolve(ok(DEFAULTS)));
  vi.stubGlobal("fetch", fetch);
  render(<SpareWorkersSettings operatorToken="secret" />);
  const run = screen.getByRole("textbox", { name: /Wake spare workers/ });
  await waitFor(() => expect(run).toHaveValue("70"));

  fireEvent.change(run, { target: { value: "90" } });
  expect(screen.getByText(/woken only to be stood down/)).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Save limits" })).toBeDisabled();
  fireEvent.change(run, { target: { value: "seventy" } });
  expect(screen.getByText(/whole percent from 1 to 100/)).toBeInTheDocument();
  expect(fetch).toHaveBeenCalledTimes(1);
});

test("a refused save shows the server's reason and keeps what was saved", async () => {
  vi.stubGlobal("fetch", vi.fn().mockImplementation((_input: RequestInfo | URL, init?: RequestInit) => Promise.resolve(
    init?.method === "PUT"
      ? new Response(JSON.stringify({ code: "operator_credential_required", message: "Only the operator changes this." }), { status: 401, headers: { "Content-Type": "application/json" } })
      : ok(DEFAULTS),
  )));
  render(<SpareWorkersSettings operatorToken="secret" />);
  const run = screen.getByRole("textbox", { name: /Wake spare workers/ });
  await waitFor(() => expect(run).toHaveValue("70"));

  fireEvent.change(run, { target: { value: "75" } });
  fireEvent.click(screen.getByRole("button", { name: "Save limits" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Only the operator changes this.");
  expect(screen.queryByRole("status")).not.toBeInTheDocument();
});
