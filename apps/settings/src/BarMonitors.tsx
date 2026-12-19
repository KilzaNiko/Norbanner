import { useEffect, useState } from "react";
import { listMonitors, type Config, type MonitorInfo, type Patch } from "./config";
import type { Texts } from "./i18n";

interface Props {
  t: Texts;
  config: Config;
  change: (patch: Patch<Config>) => void;
}

/**
 * The connected monitors, with a checkbox each for `bar.monitors.selected`.
 * Saved ids that are not connected right now are listed apart so they can
 * be removed (or kept for when that monitor comes back).
 */
export function BarMonitorList({ t, config, change }: Props) {
  const [monitors, setMonitors] = useState<MonitorInfo[] | null>(null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    let alive = true;
    const load = () => {
      listMonitors()
        .then((list) => {
          if (!alive) return;
          setMonitors(Array.isArray(list) ? list : []);
          setFailed(false);
        })
        .catch(() => {
          if (!alive) return;
          setMonitors([]);
          setFailed(true);
        });
    };
    load();
    // Plugging a monitor in and coming back to Settings shows it.
    window.addEventListener("focus", load);
    return () => {
      alive = false;
      window.removeEventListener("focus", load);
    };
  }, []);

  const selected = config.bar.monitors?.selected ?? [];
  const connected = new Set((monitors ?? []).map((monitor) => monitor.id));
  const missing = selected.filter((id) => !connected.has(id));
  const setSelected = (next: string[]) => change({ bar: { monitors: { selected: next } } });
  const toggle = (id: string, on: boolean) => {
    setSelected(
      on
        ? [...selected.filter((chosen) => chosen !== id), id]
        : selected.filter((chosen) => chosen !== id),
    );
  };

  if (failed) return <p className="row-hint">{t.barMonitorsFailed}</p>;
  if (monitors === null) return <p className="row-hint">{t.barMonitorsLoading}</p>;
  return (
    <div className="monitor-picker">
      {monitors.length === 0 ? (
        <p className="row-hint">{t.barMonitorsNone}</p>
      ) : (
        <ul className="monitor-list">
          {monitors.map((monitor) => (
            <li key={monitor.id} className="monitor-item">
              <label className="monitor-check">
                <input
                  type="checkbox"
                  checked={selected.includes(monitor.id)}
                  onChange={(event) => toggle(monitor.id, event.target.checked)}
                />
                <span className="monitor-name">
                  {monitor.name}
                  {monitor.primary ? ` (${t.barMonitorsPrimaryTag})` : ""}
                </span>
              </label>
              <span className="monitor-detail">
                {monitor.width} × {monitor.height}
                {Math.abs(monitor.scale - 1) > 0.001
                  ? ` · ${Math.round(monitor.scale * 100)} %`
                  : ""}
              </span>
            </li>
          ))}
        </ul>
      )}
      {missing.length > 0 ? (
        <div className="monitor-missing">
          <span className="row-hint">{t.barMonitorsMissing}</span>
          <ul className="monitor-list">
            {missing.map((id) => (
              <li key={id} className="monitor-item">
                <span className="monitor-name" dir="auto">{id}</span>
                <button type="button" className="text-link" onClick={() => toggle(id, false)}>
                  {t.barMonitorsRemove}
                </button>
              </li>
            ))}
          </ul>
        </div>
      ) : null}
    </div>
  );
}
