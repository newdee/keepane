import { useEffect, useState } from "react";
import { peekPlugins } from "./api";

/** How often the page asks again whether UnifyTerm's plugins are there (the
 *  server answers from what it knows; it looks again at most this often). */
const AGAIN = 5 * 60_000;

/** Whether this computer has UnifyTerm's plugins to show: null until known.
 *  An error asking is "no": the place is not shown. */
export function usePluginsAvailable(on: boolean): boolean | null {
  const [available, setAvailable] = useState<boolean | null>(null);
  useEffect(() => {
    if (!on) return;
    let stop = false;
    const ask = () =>
      peekPlugins().then(
        (a) => !stop && setAvailable(a),
        () => !stop && setAvailable(false),
      );
    void ask();
    const h = setInterval(ask, AGAIN);
    return () => {
      stop = true;
      clearInterval(h);
    };
  }, [on]);
  return available;
}
