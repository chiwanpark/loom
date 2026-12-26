import { button, empty, h, header, section } from "./ui.js";

const DAY = 86400;
const COLORS = 6;
const PERIODS = [
  ["1", "Today"],
  ["7", "Last 7 days"],
  ["30", "Last 30 days"],
  ["90", "Last 90 days"],
  ["", "All time"],
];
const COUNTS = [
  "requests",
  "failed",
  "cancelled",
  "input",
  "output",
  "cache_read",
  "cache_write",
  "duration_ms",
  "first_chunk_ms",
];

const full = new Intl.NumberFormat("en");
const compact = new Intl.NumberFormat("en", { notation: "compact", maximumFractionDigits: 1 });
const dollars = new Intl.NumberFormat("en", { style: "currency", currency: "USD" });
const smallDollars = new Intl.NumberFormat("en", { style: "currency", currency: "USD", maximumFractionDigits: 4 });
const dates = new Intl.DateTimeFormat("en", { month: "short", day: "numeric", timeZone: "UTC" });

const tokensOf = (totals) => totals.input + totals.output + totals.cache_read + totals.cache_write;
const money = (micros) => (micros && micros < 10000 ? smallDollars : dollars).format(micros / 1e6);

const METRICS = {
  tokens: { label: "Tokens", value: tokensOf, format: (value) => compact.format(value) },
  requests: { label: "Requests", value: ({ requests }) => requests, format: (value) => full.format(value) },
  cost: { label: "Estimated cost", value: ({ cost_micros: cost }) => cost ?? 0, format: money },
};

let period = "30";
let metric = "tokens";
let shown = null;
let failure = null;
const colors = new Map();

const utcOffset = () => -new Date().getTimezoneOffset() * 60;
const today = (offset) => Math.floor((Date.now() / 1000 + offset) / DAY) * DAY - offset;

async function load(app) {
  const wanted = period;
  const offset = utcOffset();
  const last = today(offset);
  const since = wanted ? Math.max(0, last - (Number(wanted) - 1) * DAY) : 0;
  try {
    const { days } = await app.call("list_usage", { since, offset_secs: offset });
    if (wanted !== period) return;
    shown = { days, offset, last, first: wanted ? since : (days[0]?.day ?? last) };
    const names = new Set(days.map(({ provider }) => provider));
    for (const name of [...names].sort()) if (!colors.has(name)) colors.set(name, colors.size % COLORS);
    failure = null;
  } catch (error) {
    if (wanted !== period) return;
    failure = error.message;
  }
  if (app.page === page) app.render();
}

function sum(rows) {
  const totals = Object.fromEntries(COUNTS.map((name) => [name, rows.reduce((all, row) => all + row[name], 0)]));
  const priced = rows.filter((row) => row.cost_micros !== undefined);
  if (priced.length) totals.cost_micros = priced.reduce((all, row) => all + row.cost_micros, 0);
  totals.unpriced = rows.some((row) => row.cost_micros === undefined && tokensOf(row) > 0);
  return totals;
}

function groups(rows, name) {
  return [...Map.groupBy(rows, (row) => row[name])]
    .map(([key, own]) => ({ key, rows: own, totals: sum(own) }))
    .sort((a, b) => tokensOf(b.totals) - tokensOf(a.totals) || a.key.localeCompare(b.key));
}

function select(id, label, options, value, change) {
  const node = h(
    "select",
    { id, "aria-label": label, change: () => change(node.value) },
    options.map(([key, text]) => h("option", { value: key, selected: key === value }, text)),
  );
  return node;
}

const swatch = (color) => h("span", { class: `swatch series-${color}`, "aria-hidden": "true" });

function chart(providers) {
  const { value, format, label } = METRICS[metric];
  const days = [];
  for (let day = shown.first; day <= shown.last; day += DAY) days.push(day);
  const byDay = Map.groupBy(shown.days, (row) => row.day);
  const columns = days.map((day) => {
    const parts = providers
      .map(({ key }) => [key, value(sum((byDay.get(day) ?? []).filter((row) => row.provider === key)))])
      .filter(([, amount]) => amount > 0);
    return { day, parts, total: parts.reduce((all, [, amount]) => all + amount, 0) };
  });
  const max = Math.max(...columns.map(({ total }) => total));
  const date = (day) => dates.format((day + shown.offset) * 1000);
  const bars = columns.map(({ day, parts, total }) => {
    const lines = parts.map(([key, amount]) => `${key}: ${format(amount)}`);
    const title = [`${date(day)}: ${format(total)}`, ...(parts.length > 1 ? lines : [])].join("\n");
    return h(
      "div",
      { class: "bar", title },
      parts.map(([key, amount]) => {
        const node = h("span", { class: `series-${colors.get(key)}` });
        node.style.height = `${(amount / max) * 100}%`;
        return node;
      }),
    );
  });
  return h(
    "figure",
    { class: "chart" },
    h("small", {}, `Highest day: ${format(max)}`),
    h(
      "div",
      { class: days.length > 100 ? "bars dense" : "bars", role: "img", "aria-label": `${label} per day by provider` },
      bars,
    ),
    h("div", { class: "axis" }, h("small", {}, date(shown.first)), h("small", {}, date(shown.last))),
    h(
      "figcaption",
      {},
      providers.map(({ key }) => h("span", {}, swatch(colors.get(key)), key)),
    ),
  );
}

function count(value) {
  return h("td", { title: full.format(value) }, compact.format(value));
}

function duration(millis, completed) {
  return h("td", {}, completed ? `${(millis / completed / 1000).toFixed(1)} s` : "–");
}

function cost({ cost_micros: micros, unpriced }) {
  if (micros === undefined) return h("td", {}, unpriced ? "No price" : "–");
  const title = unpriced ? "Some requests are to models without a known price." : undefined;
  return h("td", { title }, money(micros), unpriced && " +");
}

function row(name, totals, kind) {
  const completed = totals.requests - totals.failed - totals.cancelled;
  return h(
    "tr",
    { class: kind },
    h("th", { scope: "row" }, name),
    count(totals.requests),
    count(totals.failed),
    count(totals.input),
    count(totals.cache_write),
    count(totals.cache_read),
    count(totals.output),
    cost(totals),
    duration(totals.first_chunk_ms, completed),
    duration(totals.duration_ms, completed),
  );
}

const COLUMNS = [
  ["Provider and model"],
  ["Requests"],
  ["Failed"],
  ["Input", "Input tokens that are not read from or written to the prompt cache"],
  ["Cache write", "Input tokens written to the prompt cache"],
  ["Cache read", "Input tokens read from the prompt cache"],
  ["Output", "Output tokens with the reasoning"],
  ["Cost", "Estimated from the prices per token"],
  ["First output", "Average time from the start of a completed request to its first output"],
  ["Duration", "Average time of a completed request"],
];

function table(providers) {
  return h(
    "div",
    { class: "table" },
    h(
      "table",
      { class: "numbers" },
      h("thead", {}, h("tr", {}, COLUMNS.map(([name, title]) => h("th", { scope: "col", title }, name)))),
      providers.map(({ key, rows, totals }) =>
        h(
          "tbody",
          {},
          row([swatch(colors.get(key)), key], totals, "total"),
          groups(rows, "model").map((model) => row(model.key, model.totals)),
        ),
      ),
      providers.length > 1 && h("tfoot", {}, row("All providers", sum(shown.days), "total")),
    ),
  );
}

function content(app) {
  if (!shown) return failure ? [] : [empty("Loading")];
  if (!shown.days.length) {
    return [empty("No model requests in this period. The codespaces report their requests while they run.")];
  }
  const providers = groups(shown.days, "provider");
  const metrics = Object.entries(METRICS).map(([key, { label }]) => [key, label]);
  const change = (value) => {
    metric = value;
    app.render();
  };
  return [
    shown.first < shown.last &&
      h(
        "section",
        {},
        section("Per day", null, select("usage-metric", "Metric of the chart", metrics, metric, change)),
        chart(providers),
      ),
    h(
      "section",
      {},
      section(
        "Per provider",
        "The cost is an estimate from the prices per token, not a bill. To set the price of a model, use telemetry.model_costs in the preset.",
      ),
      table(providers),
    ),
  ];
}

const page = {
  id: "usage",
  title: "Usage",
  enter: load,
  render: (app) =>
    [
      header(
        "Usage",
        "The requests of the codespaces to the models of each provider.",
        select("usage-period", "Period", PERIODS, period, (value) => {
          period = value;
          load(app);
        }),
        button("refresh-cw", "Refresh", () => load(app)),
      ),
      failure && h("p", { class: "problem" }, failure),
      content(app),
    ]
      .flat()
      .filter(Boolean),
};

export default page;
