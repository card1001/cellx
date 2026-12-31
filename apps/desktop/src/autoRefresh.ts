import type { SavedConnector } from "./api";

/** The connectors whose refresh interval has passed. The interval counts from
 *  the last attempt, or from when the project was opened before the first one. */
export function dueConnectors(
  connectors: SavedConnector[],
  lastAttempts: ReadonlyMap<string, number>,
  opened: number,
  now: number,
): SavedConnector[] {
  return connectors.filter((c) => {
    const minutes = c.refresh_minutes ?? 0;
    return minutes > 0 && now - (lastAttempts.get(c.id) ?? opened) >= minutes * 60_000;
  });
}
