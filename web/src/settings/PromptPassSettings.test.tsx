import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import PromptPassSettings from "./PromptPassSettings";

afterEach(() => { cleanup(); vi.unstubAllGlobals(); });
const ok = (body: unknown) => new Response(JSON.stringify(body), { status: 200, headers: { "Content-Type": "application/json" } });
const asks = { enabled: false, passed_in_7_days: 0 };

/** ADR 0276: each kind has its own switch, off as a Hive starts. */
test("turning one kind of prompt on leaves the other asking", async () => {
  const fetch = vi.fn().mockImplementation((_input: RequestInfo | URL, init?: RequestInit) => Promise.resolve(ok(
    init?.method === "PUT"
      ? { artifact_reads: { enabled: true, passed_in_7_days: 1 }, read_only_commands: asks }
      : { artifact_reads: asks, read_only_commands: asks },
  )));
  vi.stubGlobal("fetch", fetch);
  render(<PromptPassSettings operatorToken="secret" />);
  const artifacts = screen.getByRole("checkbox", { name: /Reading and listing artifacts/ });
  const commands = screen.getByRole("checkbox", { name: /Commands that only read/ });
  await waitFor(() => expect(artifacts).toBeEnabled());
  expect(artifacts).not.toBeChecked();
  expect(commands).not.toBeChecked();
  expect(screen.getByText(/Publishing, changing or deleting one still asks you/)).toBeInTheDocument();
  expect(screen.getByText(/answers no if nobody has in 30 minutes/)).toBeInTheDocument();
  expect(screen.queryByText(/in the last 7 days/)).not.toBeInTheDocument();

  fireEvent.click(artifacts);
  expect(await screen.findByText("Swarm said yes once in the last 7 days, including any Claude then refused.")).toBeInTheDocument();
  expect(artifacts).toBeChecked();
  expect(commands).not.toBeChecked();
  expect(String(fetch.mock.calls[1]?.[0])).toContain("/api/v1/runtime/prompt-passes/artifact_reads");
  expect(fetch.mock.calls[1]?.[1].body).toBe(JSON.stringify({ enabled: true }));
});

test("a failed save says so and the prompt still asks", async () => {
  vi.stubGlobal("fetch", vi.fn().mockImplementation((_input: RequestInfo | URL, init?: RequestInit) => Promise.resolve(
    init?.method === "PUT" ? new Response("{}", { status: 401 }) : ok({ artifact_reads: asks, read_only_commands: asks }),
  )));
  render(<PromptPassSettings operatorToken="secret" />);
  const commands = screen.getByRole("checkbox", { name: /Commands that only read/ });
  await waitFor(() => expect(commands).toBeEnabled());

  fireEvent.click(commands);
  expect(await screen.findByRole("alert")).toHaveTextContent("was not saved");
  expect(commands).not.toBeChecked();
});
