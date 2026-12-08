import { For, Show } from "solid-js";

const W = 400;
const H = 120;

// dates for long ranges, clock times when the history covers less than two days
function label(ts, span) {
  const d = new Date(ts * 1000);
  return span < 2 * 86400
    ? d.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" })
    : d.toLocaleDateString(undefined, { month: "short", day: "numeric" });
}

// split where the gap between points is far wider than usual, e.g. while the app was closed,
// so the chart does not draw a made-up line across it
function segments(p) {
  const gaps = p.slice(1).map((pt, i) => pt.ts - p[i].ts).sort((a, b) => a - b);
  const usual = gaps[Math.floor(gaps.length / 2)];
  const out = [[p[0]]];
  for (let i = 1; i < p.length; i++) {
    if (p[i].ts - p[i - 1].ts > usual * 4) out.push([]);
    out[out.length - 1].push(p[i]);
  }
  return out;
}

// plain svg line chart for points [{ ts, value }], already downsampled by the backend
export default function Chart(props) {
  const geo = () => {
    const p = props.points;
    const ts = p.map((x) => x.ts);
    const vs = p.map((x) => x.value);
    const [t0, t1] = [Math.min(...ts), Math.max(...ts)];
    let [lo, hi] = [Math.min(...vs), Math.max(...vs)];
    // keep a flat line in the middle instead of dividing by zero
    if (hi - lo < 1e-9) [lo, hi] = [lo - 1, hi + 1];
    // a little headroom so the line does not touch the edges
    const pad = (hi - lo) * 0.08;
    // counts and percentages never go below zero, so neither should the axis
    [lo, hi] = [lo >= 0 ? Math.max(lo - pad, 0) : lo - pad, hi + pad];
    const x = (t) => ((t - t0) / Math.max(t1 - t0, 1)) * W;
    const y = (v) => H - ((v - lo) / (hi - lo)) * H;
    const segs = segments(p).map((seg) => {
      // a lone reading would be a zero-length line, so widen it into a short tick
      if (seg.length === 1) seg = [{ ...seg[0], ts: seg[0].ts - (t1 - t0) / 200 }, seg[0]];
      const pts = seg.map((pt) => `${Math.max(x(pt.ts), 0).toFixed(1)},${y(pt.value).toFixed(1)}`).join(" ");
      const [a, b] = [x(seg[0].ts).toFixed(1), x(seg[seg.length - 1].ts).toFixed(1)];
      return { line: pts, area: `${a},${H} ${pts} ${b},${H}` };
    });
    return {
      segs,
      lo,
      hi,
      t0,
      t1,
    };
  };
  const digits = () => props.digits ?? 0;

  return (
    <Show
      when={props.points.length > 1}
      fallback={<p class="py-10 text-center text-sm text-muted">not enough history yet</p>}
    >
      <div class="grid grid-cols-[auto_1fr] gap-x-2 text-xs text-muted">
        <div class="flex h-28 flex-col justify-between text-right tabular-nums">
          <span>{geo().hi.toFixed(digits())}</span>
          <span>{((geo().hi + geo().lo) / 2).toFixed(digits())}</span>
          <span>{geo().lo.toFixed(digits())}</span>
        </div>
        <svg viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" class="h-28 w-full text-moss">
          <For each={[0, H / 2, H]}>
            {(gy) => (
              <line
                x1="0"
                x2={W}
                y1={gy}
                y2={gy}
                stroke="var(--color-edge)"
                stroke-dasharray={gy === H ? "" : "3 4"}
                vector-effect="non-scaling-stroke"
              />
            )}
          </For>
          <For each={geo().segs}>
            {(seg) => (
              <>
                <polygon points={seg.area} fill="currentColor" fill-opacity="0.12" />
                <polyline
                  points={seg.line}
                  fill="none"
                  stroke="currentColor"
                  stroke-width="1.5"
                  stroke-linejoin="round"
                  vector-effect="non-scaling-stroke"
                />
              </>
            )}
          </For>
        </svg>
        <span />
        <div class="mt-1 flex justify-between">
          <span>{label(geo().t0, geo().t1 - geo().t0)}</span>
          <span>{label(geo().t1, geo().t1 - geo().t0)}</span>
        </div>
      </div>
    </Show>
  );
}
