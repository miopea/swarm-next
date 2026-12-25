import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";

import SwitchboardSettings from "./SwitchboardSettings";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const address = "https://switchboard.example/mcp";
const noKey = { state: "no_key", address, client_id: null, public_key: null, thumbprint: null, looked_at: null, problem: null };
const waiting = { ...noKey, state: "waiting_for_client_id", public_key: '{"kty":"EC"}', thumbprint: "the-thumbprint" };
const connected = { ...waiting, state: "connected", client_id: "sbb_one" };

function answer(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

/** Answers each request in turn, and keeps what was asked. */
function hive(...answers: Response[]) {
  const asked: { method: string; path: string; body: unknown }[] = [];
  vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    asked.push({
      method: init?.method ?? "GET",
      path: String(input).replace("/api/v1/integrations/switchboard", ""),
      body: init?.body ? JSON.parse(String(init.body)) : null,
    });
    const next = answers.shift();
    if (!next) throw new Error("one request too many");
    return next;
  }));
  return asked;
}

test("makes a key, shows its public half, and connects with the client id", async () => {
  const asked = hive(answer(noKey), answer(waiting), answer(connected));
  render(<SwitchboardSettings operatorToken="operator-token" />);

  fireEvent.click(await screen.findByRole("button", { name: "Make this Hive's key" }));
  expect(await screen.findByLabelText(/Register this public key/)).toHaveValue('{"kty":"EC"}');
  expect(screen.getByText("the-thumbprint")).toBeInTheDocument();

  fireEvent.change(screen.getByLabelText(/Paste the client id/), { target: { value: "sbb_one" } });
  fireEvent.click(screen.getByRole("button", { name: "Connect" }));
  expect(await screen.findByText("Connected")).toBeInTheDocument();
  expect(asked).toEqual([
    { method: "GET", path: "", body: null },
    { method: "POST", path: "/key", body: null },
    { method: "PUT", path: "", body: { address, client_id: "sbb_one" } },
  ]);
});

test("a refused sign-in says why and keeps what was typed", async () => {
  hive(answer(waiting), answer({ code: "switchboard_refused", message: "The switchboard does not know this Hive's key." }, 422));
  render(<SwitchboardSettings operatorToken="operator-token" />);

  fireEvent.change(await screen.findByLabelText(/Paste the client id/), { target: { value: "sbb_wrong" } });
  fireEvent.click(screen.getByRole("button", { name: "Connect" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("The switchboard does not know this Hive's key.");
  expect(screen.getByLabelText(/Paste the client id/)).toHaveValue("sbb_wrong");
});

test("disconnecting asks first", async () => {
  const asked = hive(answer(connected), answer(noKey));
  render(<SwitchboardSettings operatorToken="operator-token" />);

  fireEvent.click(await screen.findByRole("button", { name: "Disconnect" }));
  expect(screen.getByText(/forgets its key/)).toBeInTheDocument();
  expect(asked).toHaveLength(1);
  fireEvent.click(screen.getByRole("button", { name: "Disconnect it" }));
  await waitFor(() => expect(screen.getByRole("button", { name: "Make this Hive's key" })).toBeInTheDocument());
  expect(asked[1].method).toBe("DELETE");
});

test("a connection whose last look failed does not read as working", async () => {
  hive(answer({ ...connected, looked_at: 1798216000, problem: "The switchboard could not be reached." }));
  render(<SwitchboardSettings operatorToken="operator-token" />);
  expect(await screen.findByText("Connected, but the last look failed")).toBeInTheDocument();
  expect(screen.getByText("The switchboard could not be reached.")).toBeInTheDocument();
  expect(screen.queryByText("Connected")).not.toBeInTheDocument();
});

test("a failed read is not shown as unconnected", async () => {
  hive(answer({}, 500));
  render(<SwitchboardSettings operatorToken="operator-token" />);
  expect(await screen.findByText(/could not be read/)).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Make this Hive's key" })).not.toBeInTheDocument();
});
