import { useCallback, useEffect, useState } from "react";
import { errorMessage } from "@/lib/api";

interface CommandState<T> {
  data: T | null;
  error: string | null;
  loading: boolean;
}

/**
 * Run an async backend command on mount (and whenever `run` changes), with a
 * `reload()` for user-triggered refreshes. State is only set from promise
 * callbacks and event handlers, never synchronously inside the effect.
 */
export function useCommand<T>(run: () => Promise<T>): CommandState<T> & { reload: () => void } {
  const [nonce, setNonce] = useState(0);
  const [state, setState] = useState<CommandState<T>>({ data: null, error: null, loading: true });

  useEffect(() => {
    let alive = true;
    run().then(
      (data) => alive && setState({ data, error: null, loading: false }),
      (e) => alive && setState((s) => ({ data: s.data, error: errorMessage(e), loading: false })),
    );
    return () => {
      alive = false;
    };
  }, [run, nonce]);

  const reload = useCallback(() => {
    setState((s) => ({ ...s, loading: true, error: null }));
    setNonce((n) => n + 1);
  }, []);

  return { ...state, reload };
}
