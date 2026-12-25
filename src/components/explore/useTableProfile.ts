import { useCallback, useEffect, useRef, useState } from "react";
import type { DataProfile } from "../../types/dataProfile";
import { dbService } from "../../services/tauriDb";
import { errorText } from "../../utils/errors";
import { uid } from "../../utils/uid";

export interface ProfileState {
  profile: DataProfile | null;
  isLoading: boolean;
  /** Rows read so far when the whole table is being read. */
  progress: number | null;
  error: string | null;
  cancelled: boolean;
}

const IDLE: ProfileState = { profile: null, isLoading: false, progress: null, error: null, cancelled: false };

/** Data profile of a table: loads it when `enabled`, and cancels it on unmount. */
export function useTableProfile(database: string, table: string, enabled: boolean) {
  const [state, setState] = useState<ProfileState>(IDLE);
  const running = useRef<string | null>(null);

  const stop = useCallback(() => {
    const operationId = running.current;
    running.current = null;
    if (operationId) void dbService.cancelProfile(operationId).catch(() => {});
  }, []);

  const load = useCallback(
    async (full: boolean) => {
      stop();
      const operationId = `profile-${uid()}`;
      running.current = operationId;
      const isCurrent = () => running.current === operationId;
      setState((s) => ({ ...s, isLoading: true, progress: full ? 0 : null, error: null, cancelled: false }));
      try {
        const profile = await dbService.profileTable({ operationId, database, table, full }, ({ rows }) => {
          if (isCurrent()) setState((s) => ({ ...s, progress: rows }));
        });
        if (isCurrent()) setState({ ...IDLE, profile });
      } catch (err) {
        if (isCurrent()) setState((s) => ({ ...s, isLoading: false, progress: null, error: errorText(err) }));
      } finally {
        if (isCurrent()) running.current = null;
      }
    },
    [database, table, stop],
  );

  const cancel = useCallback(() => {
    stop();
    // The previous profile, if any, is still valid.
    setState((s) => ({ ...s, isLoading: false, progress: null, cancelled: true }));
  }, [stop]);

  useEffect(() => {
    if (enabled) void load(false);
  }, [enabled, load]);

  useEffect(() => stop, [stop]);

  return { ...state, load, cancel };
}
