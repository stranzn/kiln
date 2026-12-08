import { createSignal, For, on, createEffect, onCleanup, onMount, Show } from "solid-js";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import Chart from "./Chart";

// each row reads one value out of the latest readings, keyed "component.metric".
// chart lists the metrics to plot, the first one with data wins
const cards = [
  {
    id: "cpu",
    label: "cpu thermals",
    chart: [{ metric: "temp_c", unit: "°C" }],
    rows: [
      { label: "temperature", unit: "°C", get: (m) => m["cpu.temp_c"]?.value },
      { label: "load", unit: "%", get: (m) => m["cpu.temp_c"]?.load },
    ],
  },
  {
    id: "cooling",
    label: "cooling",
    chart: [{ metric: "fan_rpm", unit: "rpm" }],
    empty: "no fan sensor, cooling is judged from cpu temperature under load",
    rows: [{ label: "fan", unit: "rpm", digits: 0, get: (m) => m["cooling.fan_rpm"]?.value }],
  },
  {
    id: "disk",
    label: "disk",
    chart: [
      { metric: "realloc", unit: "reallocated sectors" },
      { metric: "temp_c", unit: "°C" },
    ],
    rows: [
      { label: "temperature", unit: "°C", get: (m) => m["disk.temp_c"]?.value },
      { label: "wear", unit: "%", digits: 0, get: (m) => m["disk.wear_pct"]?.value },
      { label: "power on", unit: "h", digits: 0, get: (m) => m["disk.power_on_hours"]?.value },
      { label: "media errors", unit: "", digits: 0, get: (m) => m["disk.media_errors"]?.value },
      { label: "reallocated", unit: "", digits: 0, get: (m) => m["disk.realloc"]?.value },
      { label: "pending", unit: "", digits: 0, get: (m) => m["disk.pending"]?.value },
    ],
  },
  {
    id: "battery",
    label: "battery",
    // desktops have no battery, so the card only shows up once there is data
    optional: true,
    chart: [{ metric: "health_pct", unit: "% health", digits: 1 }],
    rows: [
      { label: "health", unit: "%", get: (m) => m["battery.health_pct"]?.value },
      { label: "cycles", unit: "", digits: 0, get: (m) => m["battery.cycle_count"]?.value },
    ],
  },
];

const statusColor = {
  good: "text-moss",
  watch: "text-amber",
  act: "text-ember",
};

const statusBar = {
  good: "bg-moss",
  watch: "bg-amber",
  act: "bg-ember",
};

const statusPill = {
  good: "bg-moss/15 text-moss",
  watch: "bg-amber/15 text-amber",
  act: "bg-ember/15 text-ember",
};

function lastUpdated(m, id) {
  const ts = Math.max(...Object.values(m).filter((r) => r.component === id).map((r) => r.ts));
  return Number.isFinite(ts) ? ts : null;
}

// clock time for today, date and time otherwise
function shortTime(ts) {
  const d = new Date(ts * 1000);
  const time = d.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
  if (d.toDateString() === new Date().toDateString()) return time;
  return `${d.toLocaleDateString(undefined, { month: "short", day: "numeric" })}, ${time}`;
}

function chartFor(card, m) {
  return card.chart.find((c) => m[`${card.id}.${c.metric}`] != null);
}

function App() {
  const [source, setSource] = createSignal("live");
  const [latest, setLatest] = createSignal({});
  const [report, setReport] = createSignal({ scores: [], advice: [] });
  const [history, setHistory] = createSignal({});
  const [status, setStatus] = createSignal({ running: false, smart: false });
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal("");

  const visible = () => cards.filter((c) => !c.optional || lastUpdated(latest(), c.id));
  const score = (id) => report().scores.find((s) => s.component === id);

  async function refresh() {
    const src = source();
    const [rows, rep, st] = await Promise.all([
      invoke("get_latest", { source: src }),
      invoke("get_report", { source: src }),
      invoke("get_status"),
    ]);
    // first visit to simulated: build the dataset instead of showing an empty dashboard
    if (src === "sim" && rows.length === 0 && !busy()) return generate();
    const m = Object.fromEntries(rows.map((r) => [`${r.component}.${r.metric}`, r]));

    const hist = {};
    await Promise.all(
      cards.map(async (c) => {
        const ch = chartFor(c, m);
        if (ch) hist[c.id] = await invoke("get_history", { source: src, component: c.id, metric: ch.metric });
      }),
    );

    // drop the result if the source was switched while loading
    if (src !== source()) return;
    setLatest(m);
    setReport(rep);
    setStatus(st);
    setHistory(hist);
  }

  async function toggleCollector() {
    setStatus(await invoke(status().running ? "stop_collector" : "start_collector"));
  }

  async function generate() {
    setBusy(true);
    try {
      await invoke("generate_simulated_data");
    } finally {
      setBusy(false);
    }
    await refresh();
  }

  // commands reject with a string, show it instead of failing silently
  const safeRefresh = () => refresh().then(() => setError(""), (e) => setError(String(e)));

  createEffect(on(source, safeRefresh));

  onMount(async () => {
    // the collector emits this after every batch it stores, only live data changes
    const unlisten = await listen("readings", () => source() === "live" && safeRefresh());
    onCleanup(unlisten);
  });

  const tab = (id, text) => (
    <button
      class={`px-3 py-1 ${source() === id ? "bg-moss-dim text-ink" : "text-muted hover:text-ink"}`}
      onClick={() => setSource(id)}
    >
      {text}
    </button>
  );

  return (
    <main class="min-h-screen p-6">
      <header class="mb-6 flex flex-wrap items-center justify-between gap-3 border-b border-edge pb-3">
        <div class="flex items-baseline gap-3">
          <h1 class="font-display text-5xl leading-none tracking-wide text-ember">kiln</h1>
          <span class="text-sm text-muted">hardware health</span>
        </div>
        <div class="flex items-center gap-3 text-sm">
          <Show when={error()}>
            <span class="text-ember">{error()}</span>
          </Show>
          <Show when={source() === "live"}>
            <span class="flex items-center gap-2 text-muted">
              <span class={`h-2 w-2 rounded-full ${status().running ? "bg-moss" : "bg-ember"}`} />
              {status().running ? "collecting" : "paused"}
            </span>
            <button
              class="rounded-md border border-edge px-3 py-1 text-muted hover:border-moss-dim hover:text-ink"
              onClick={toggleCollector}
            >
              {status().running ? "pause" : "resume"}
            </button>
          </Show>
          <Show when={source() === "sim"}>
            <button
              class="rounded-md border border-edge px-3 py-1 text-muted hover:border-moss-dim hover:text-ink disabled:opacity-50"
              disabled={busy()}
              onClick={() => generate().then(() => setError(""), (e) => setError(String(e)))}
            >
              {busy() ? "generating..." : Object.keys(latest()).length ? "regenerate" : "generate simulated data"}
            </button>
          </Show>
          <div class="flex overflow-hidden rounded-md border border-edge">
            {tab("live", "live")}
            {tab("sim", "simulated")}
          </div>
        </div>
      </header>

      <section class="grid gap-4 sm:grid-cols-2 lg:grid-cols-4">
        <For each={visible()}>
          {(c) => {
            const values = () => c.rows.filter((r) => r.get(latest()) != null);
            const s = () => score(c.id);
            return (
              <div class="flex flex-col rounded-md border border-edge bg-surface p-4">
                <div class="flex items-center justify-between">
                  <h2 class="text-sm uppercase tracking-wider text-muted">{c.label}</h2>
                  <Show when={s()}>
                    <span class={`rounded-full px-2 py-0.5 text-xs ${statusPill[s().status] ?? "bg-edge text-muted"}`}>
                      {s().status}
                    </span>
                  </Show>
                </div>
                <p class="mt-3 flex items-baseline gap-1">
                  <span class={`text-5xl font-semibold tabular-nums ${statusColor[s()?.status] ?? "text-moss-dim"}`}>
                    {s()?.value ?? "--"}
                  </span>
                  <span class="text-sm text-muted">/100</span>
                </p>
                <div class="mt-3 h-1 overflow-hidden rounded-full bg-edge">
                  <div
                    class={`h-full rounded-full transition-all ${statusBar[s()?.status] ?? ""}`}
                    style={{ width: `${s()?.value ?? 0}%` }}
                  />
                </div>
                <p class="mt-2 min-h-8 text-xs text-muted">{s()?.detail}</p>

                <Show when={values().length} fallback={<p class="mt-2 text-sm text-muted">no data yet</p>}>
                  <dl class="mt-3 space-y-1 border-t border-edge pt-3 text-sm">
                    <For each={values()}>
                      {(r) => (
                        <div class="flex justify-between">
                          <dt class="text-muted">{r.label}</dt>
                          <dd class="tabular-nums text-ink">
                            {r.get(latest()).toFixed(r.digits ?? 1)} {r.unit}
                          </dd>
                        </div>
                      )}
                    </For>
                  </dl>
                  <Show when={c.id === "disk" && source() === "live" && !status().smart}>
                    <p class="mt-3 text-xs text-ember">SMART unavailable (needs root), temperature only</p>
                  </Show>
                  <p class="mt-auto pt-3 text-xs text-muted">updated {shortTime(lastUpdated(latest(), c.id))}</p>
                </Show>
              </div>
            );
          }}
        </For>
      </section>

      <section class="mt-6 rounded-md border border-edge bg-surface p-4">
        <h2 class="mb-3 text-sm uppercase tracking-wider text-muted">advice</h2>
        <Show
          when={report().advice.length}
          fallback={<p class="text-sm text-muted">nothing to do right now, every tracked component looks steady.</p>}
        >
          <ul class="divide-y divide-edge text-sm">
            <For each={report().advice}>
              {(a) => (
                <li class="flex items-start gap-3 py-2.5 first:pt-0 last:pb-0">
                  <span class={`mt-0.5 w-14 shrink-0 rounded-full py-0.5 text-center text-xs ${statusPill[a.severity]}`}>
                    {a.severity}
                  </span>
                  <span class="w-16 shrink-0 text-muted">{a.component}</span>
                  <span class="leading-relaxed">{a.message}</span>
                </li>
              )}
            </For>
          </ul>
        </Show>
      </section>

      <section class="mt-6 grid gap-4 lg:grid-cols-2">
        <For each={visible()}>
          {(c) => {
            const ch = () => chartFor(c, latest());
            return (
              <div class="rounded-md border border-edge bg-surface p-4">
                <h2 class="mb-3 text-sm uppercase tracking-wider text-muted">
                  {c.label}
                  <Show when={ch()}>
                    <span class="normal-case tracking-normal text-muted/70"> · {ch().unit}</span>
                  </Show>
                </h2>
                <Show when={ch()} fallback={<p class="py-10 text-center text-sm text-muted">{c.empty ?? "no data yet"}</p>}>
                  <Chart points={history()[c.id] ?? []} digits={ch().digits} />
                </Show>
              </div>
            );
          }}
        </For>
      </section>
    </main>
  );
}

export default App;
