import { Client, signIn, signOut, whoAmI } from "./client.js";
import { button, h, submitButton, toast } from "./ui.js";
import audit from "./audit.js";
import devices from "./devices.js";
import environments from "./environments.js";
import git from "./git.js";
import hosts from "./hosts.js";
import models from "./models.js";
import notes from "./notes.js";
import { presets, skills } from "./presets.js";
import secrets from "./secrets.js";
import server from "./server.js";
import sessions from "./sessions.js";
import usage from "./usage.js";

const GROUPS = [
  ["Data", [sessions, notes, usage]],
  ["Settings", [models, presets, skills, environments, hosts, git, secrets, devices]],
  ["Oracle", [server, audit]],
];
const PAGES = GROUPS.flatMap(([, pages]) => pages);
const REFRESH_DELAY = 150;

const listOf = (command, key) => async (call) => (await call(command))[key];

const LISTS = {
  devices: [listOf("list_devices", "devices"), /^device_/],
  pairings: [listOf("list_pairings", "pairings"), /^pairing_/],
  hosts: [listOf("list_hosts", "hosts"), /^host_/],
  volumes: [listOf("list_volumes", "volumes"), /^volume_/],
  environments: [listOf("list_environments", "environments"), /^environment_/],
  features: [listOf("list_features", "features"), /^feature_/],
  providers: [listOf("list_git_providers", "providers"), /^git_provider_/],
  credentials: [listOf("list_git_credentials", "credentials"), /^git_credential_/],
  presets: [listOf("list_presets", "presets"), /^preset_/],
  skills: [listOf("list_skills", "skills"), /^skill_/],
  accounts: [listOf("list_model_accounts", "accounts"), /^(model_account|preset)_/],
  secrets: [listOf("list_secrets", "secrets"), /^(secret|environment)_/],
  archives: [listOf("list_session_archives", "archives"), /^codespace_removed$/],
  notes: [loadNotes, /^(notes|environment)_/],
};

async function loadNotes(call) {
  const { environments } = await call("list_environments");
  const all = await Promise.all(environments.map(({ name }) => call("list_notes", { environment: name })));
  return all.flatMap(({ notes }) => notes).filter(({ text }) => text);
}

const root = document.querySelector("#app");

const app = {
  data: {},
  hello: null,
  page: sessions,
  call: (type, fields) => client.call(type, fields),
  render,
  refresh: (...names) => load(names),
  onEvent: new Set(),
};

let connected = false;
let main = null;
const stale = new Set();
let timer = 0;

const client = new Client({
  opened(hello) {
    connected = true;
    app.hello = hello;
    app.data = {};
    route();
    shell();
    app.call("subscribe").catch((error) => toast(error.message, "bad"));
    enter();
  },
  closed() {
    connected = false;
    if (main) shell();
    else message("Connecting to the oracle");
  },
  signedOut: () => signInPage("You are signed out."),
  event(event) {
    app.onEvent.forEach((handle) => handle(event));
    for (const [name, [, pattern]] of Object.entries(LISTS)) {
      const archived = name === "archives" && event.codespace?.state === "closed";
      if (pattern.test(event.type) || archived || event.type === "events_lost") stale.add(name);
    }
    clearTimeout(timer);
    timer = setTimeout(reload, REFRESH_DELAY);
  },
});

function reload() {
  const wanted = (app.page.lists ?? []).filter((name) => stale.has(name));
  for (const name of stale) {
    if (!wanted.includes(name)) delete app.data[name];
  }
  stale.clear();
  if (wanted.length) load(wanted);
}

async function load(names) {
  try {
    const values = await Promise.all(names.map((name) => LISTS[name][0](app.call)));
    names.forEach((name, index) => {
      app.data[name] = values[index];
    });
    render();
  } catch (error) {
    if (connected) toast(error.message, "bad");
  }
}

function enter() {
  render();
  const missing = (app.page.lists ?? []).filter((name) => !app.data[name]);
  if (missing.length) load(missing);
  app.page.enter?.(app);
}

function render() {
  if (!main) return;
  const ready = (app.page.lists ?? []).every((name) => app.data[name]);
  const focused = document.activeElement;
  const keep = main.contains(focused) && focused.id;
  const range = keep && "selectionStart" in focused && [focused.selectionStart, focused.selectionEnd];
  main.replaceChildren(...(ready ? app.page.render(app) : [h("p", { class: "empty" }, "Loading")]));
  const next = keep && document.getElementById(keep);
  if (!next) return;
  next.focus();
  if (range && range[0] !== null) next.setSelectionRange(...range);
}

function navigation() {
  return GROUPS.map(([title, pages]) => [
    h("h2", {}, title),
    pages.map((page) =>
      h("a", { href: `#/${page.id}`, "aria-current": page === app.page && "page" }, page.title),
    ),
  ]);
}

function showCurrent() {
  root.querySelector("nav [aria-current]")?.scrollIntoView({ block: "nearest", inline: "center" });
}

function shell() {
  main = h("main", {});
  const host = new URL(app.hello.oracle.url).host;
  root.replaceChildren(
    h(
      "div",
      { class: "shell" },
      h(
        "aside",
        {},
        h(
          "div",
          { class: "brand" },
          h("img", { src: "web/logo.svg", alt: "", width: 32, height: 32 }),
          h("div", {}, h("strong", {}, "Loom oracle"), h("small", {}, host)),
        ),
        h("nav", { "aria-label": "Pages" }, navigation()),
        h(
          "div",
          { class: "me" },
          h("small", { title: app.hello.oracle.version }, `Version ${app.hello.oracle.version.split(" ")[0]}`),
          h("small", {}, `Signed in as ${app.hello.peer.label}`),
          button("log-out", "Sign out", async () => {
            await signOut();
            client.stop();
            signInPage();
          }),
        ),
      ),
      h(
        "div",
        { class: "content" },
        !connected && h("p", { class: "banner", role: "status" }, "The oracle is not connected. Trying again."),
        main,
      ),
    ),
  );
  render();
  showCurrent();
}

function message(text) {
  main = null;
  root.replaceChildren(h("div", { class: "center" }, h("p", { class: "empty" }, text)));
}

function browserName() {
  const agent = navigator.userAgent;
  const browser = ["Firefox", "Edg", "Chrome", "Safari"].find((name) => agent.includes(name)) ?? "browser";
  const system = ["Android", "iPhone", "iPad", "Mac", "Windows", "Linux"].find((name) => agent.includes(name));
  return [browser === "Edg" ? "Edge" : browser, system].filter(Boolean).join("-").toLowerCase();
}

function linkFromAddress() {
  const hash = location.hash.slice(1);
  if (!hash.startsWith("loom")) return "";
  history.replaceState(null, "", location.pathname + location.search);
  return decodeURIComponent(hash);
}

function signInPage(notice) {
  main = null;
  const link = h("input", {
    id: "link",
    required: true,
    autocomplete: "off",
    spellcheck: "false",
    placeholder: "loom://",
    value: linkFromAddress(),
  });
  const label = h("input", { id: "label", required: true, autocomplete: "off", value: browserName() });
  const problem = h("p", { class: "problem", role: "alert" }, notice);
  problem.hidden = !notice;
  const submit = submitButton("log-in", "Sign in");
  const send = async (event) => {
    event.preventDefault();
    submit.disabled = true;
    problem.hidden = true;
    try {
      await signIn(link.value.trim(), label.value.trim());
      message("Connecting to the oracle");
      client.start();
    } catch (error) {
      problem.textContent = error.message;
      problem.hidden = false;
    } finally {
      submit.disabled = false;
    }
  };
  root.replaceChildren(
    h(
      "div",
      { class: "center" },
      h(
        "form",
        { class: "sign-in", submit: send },
        h("img", { src: "web/logo.svg", alt: "", width: 64, height: 64 }),
        h("h1", {}, "Loom oracle"),
        h(
          "p",
          {},
          "Sign in with a link that pairs one device. Make it with ",
          h("code", {}, "loom-oracle pair --web"),
          " on the oracle machine, or with ",
          h("strong", {}, "Add device"),
          " in the desktop client.",
        ),
        h("div", { class: "field" }, h("label", { for: "link" }, "Pairing link"), link),
        h(
          "div",
          { class: "field" },
          h("label", { for: "label" }, "Name of this browser"),
          label,
          h("small", {}, "The oracle shows this name on the Devices page and in the audit log."),
        ),
        problem,
        submit,
      ),
    ),
  );
  (link.value ? submit : link).focus();
}

function route() {
  const id = location.hash.replace(/^#\/?/, "");
  app.page = PAGES.find((page) => page.id === id) ?? sessions;
  document.title = `${app.page.title} · Loom oracle`;
}

window.addEventListener("hashchange", () => {
  if (!main) {
    if (location.hash.startsWith("#loom")) signInPage();
    return;
  }
  route();
  root.querySelector("nav").replaceChildren(...navigation().flat(Infinity));
  showCurrent();
  enter();
  window.scrollTo(0, 0);
});

async function start() {
  message("Connecting to the oracle");
  try {
    const me = await whoAmI();
    if (!me) return signInPage();
    linkFromAddress();
    client.start();
  } catch (error) {
    message(error.message);
  }
}

start();
