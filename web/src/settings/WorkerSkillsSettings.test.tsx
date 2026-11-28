import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import WorkerSkillsSettings from "./WorkerSkillsSettings";

afterEach(() => { cleanup(); vi.unstubAllGlobals(); });
const ok = (body: unknown) => new Response(JSON.stringify(body), { status: 200, headers: { "Content-Type": "application/json" } });
const skills = (checkpoint: boolean) => ({
  skills: [
    { name: "task", summary: "Files work to the board.", roles: ["queen", "worker"], enabled: true },
    { name: "swarm-checkpoint", summary: "Checks, then commits.", roles: ["worker"], enabled: checkpoint },
  ],
});

/** ADR 0191: every skill is listed with who it serves, and its switch turns it off for the Hive. */
test("turning a skill off saves that skill alone and shows it off", async () => {
  const fetch = vi.fn().mockImplementation((_input: RequestInfo | URL, init?: RequestInit) => Promise.resolve(ok(
    skills(init?.method === "PUT" ? JSON.parse(String(init.body)).enabled : true),
  )));
  vi.stubGlobal("fetch", fetch);
  render(<WorkerSkillsSettings operatorToken="secret" />);
  const checkpoint = await screen.findByRole("checkbox", { name: /\/swarm-checkpoint/ });
  expect(checkpoint).toBeChecked();
  expect(screen.getByRole("checkbox", { name: /\/task/ })).toHaveAccessibleName(/For Queen and workers\./);
  expect(checkpoint).toHaveAccessibleName(/For workers\./);
  expect(screen.getByText(/next time it starts/)).toBeInTheDocument();

  fireEvent.click(checkpoint);
  await waitFor(() => expect(checkpoint).not.toBeChecked());
  expect(String(fetch.mock.calls[1]?.[0])).toContain("/api/v1/runtime/worker-skills/swarm-checkpoint");
  expect(fetch.mock.calls[1]?.[1].method).toBe("PUT");
  expect(fetch.mock.calls[1]?.[1].body).toBe(JSON.stringify({ enabled: false }));
});

test("a failed save says which skill and leaves it as it was", async () => {
  vi.stubGlobal("fetch", vi.fn().mockImplementation((_input: RequestInfo | URL, init?: RequestInit) => Promise.resolve(
    init?.method === "PUT" ? new Response("{}", { status: 401 }) : ok(skills(true)),
  )));
  render(<WorkerSkillsSettings operatorToken="secret" />);
  const checkpoint = await screen.findByRole("checkbox", { name: /\/swarm-checkpoint/ });

  fireEvent.click(checkpoint);
  expect(await screen.findByRole("alert")).toHaveTextContent("/swarm-checkpoint was not saved");
  expect(checkpoint).toBeChecked();
});
