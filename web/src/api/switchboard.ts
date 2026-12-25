import { authenticatedFetch } from "./request";

/** This Hive's connection to an agent switchboard (ADR 0338). */
export type SwitchboardConnection = {
  state: "no_key" | "waiting_for_client_id" | "connected";
  address: string;
  client_id: string | null;
  /** The public half only. The private key never leaves the Hive. */
  public_key: string | null;
  thumbprint: string | null;
  /** Unix seconds when this Hive last looked for tasks there. */
  looked_at: number | null;
  /** Why that look failed, if it did. */
  problem: string | null;
};

const PATH = "/api/v1/integrations/switchboard";

async function ask(operatorToken: string, path: string, init?: RequestInit): Promise<SwitchboardConnection> {
  const response = await authenticatedFetch(operatorToken, path, init);
  return response.json() as Promise<SwitchboardConnection>;
}

export function fetchSwitchboard(operatorToken: string): Promise<SwitchboardConnection> {
  return ask(operatorToken, PATH);
}

export function makeSwitchboardKey(operatorToken: string): Promise<SwitchboardConnection> {
  return ask(operatorToken, `${PATH}/key`, { method: "POST" });
}

/** Signs in before it is kept, so what comes back is a connection that worked. */
export function connectSwitchboard(operatorToken: string, address: string, clientId: string): Promise<SwitchboardConnection> {
  return ask(operatorToken, PATH, {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ address, client_id: clientId }),
  });
}

export function disconnectSwitchboard(operatorToken: string): Promise<SwitchboardConnection> {
  return ask(operatorToken, PATH, { method: "DELETE" });
}
