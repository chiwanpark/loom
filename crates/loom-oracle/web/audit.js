import { button, empty, h, header, when } from "./ui.js";

const PAGE = 100;
let entries = null;
let more = false;
let failure = null;

async function load(app, older) {
  try {
    const before = older ? entries.at(-1)?.id : undefined;
    const result = await app.call("list_audit", { limit: PAGE, before });
    entries = older ? [...entries, ...result.entries] : result.entries;
    more = result.entries.length === PAGE;
    failure = null;
  } catch (error) {
    failure = error.message;
  }
  if (app.page === page) app.render();
}

function row({ at, action, detail, peer, peer_label: label }) {
  const words = action.replaceAll("_", " ");
  return h(
    "tr",
    {},
    h("td", {}, when(at)),
    h("td", {}, label ?? (peer ? `Peer ${peer}` : "The oracle")),
    h("td", {}, words[0].toUpperCase() + words.slice(1)),
    h("td", {}, detail),
  );
}

function table() {
  return h(
    "div",
    { class: "table" },
    h(
      "table",
      {},
      h("thead", {}, h("tr", {}, ["When", "Who", "What", "Details"].map((name) => h("th", { scope: "col" }, name)))),
      h("tbody", {}, entries.map(row)),
    ),
  );
}

const page = {
  id: "audit",
  title: "Audit log",
  enter: (app) => load(app),
  render: (app) =>
    [
      header(
        "Audit log",
        "The changes of the devices, the hosts, and the oracle, newest first.",
        button("refresh-cw", "Refresh", () => load(app)),
      ),
      failure && h("p", { class: "problem" }, failure),
      entries?.length ? table() : empty(entries ? "No entries." : "Loading"),
      more && button("chevron-down", "Show older entries", () => load(app, true)),
    ].filter(Boolean),
};

export default page;
