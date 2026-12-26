import { icon } from "./icons.js";

const relative = new Intl.RelativeTimeFormat("en", { numeric: "auto" });
const absolute = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });
const PROPERTIES = new Set(["value", "checked", "disabled", "selected", "readOnly", "required"]);
const MAX_TOASTS = 3;
const UNITS = [
  ["year", 365 * 86400],
  ["month", 30 * 86400],
  ["day", 86400],
  ["hour", 3600],
  ["minute", 60],
];

export function h(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (value === undefined || value === null || value === false) continue;
    if (typeof value === "function") node.addEventListener(key, value);
    else if (PROPERTIES.has(key)) node[key] = value;
    else node.setAttribute(key, value === true ? "" : value);
  }
  node.append(...children.flat(Infinity).filter((child) => child || child === 0));
  return node;
}

export function when(unix) {
  if (!unix) return h("span", {}, "never");
  const seconds = unix - Date.now() / 1000;
  const [unit, size] = UNITS.find(([, size]) => Math.abs(seconds) >= size) ?? ["second", 1];
  const text = unit === "second" ? "now" : relative.format(Math.round(seconds / size), unit);
  const date = new Date(unix * 1000);
  return h("time", { datetime: date.toISOString(), title: absolute.format(date) }, text);
}

export function bytes(count) {
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  let index = 0;
  while (count >= 1024 && index < units.length - 1) {
    count /= 1024;
    index += 1;
  }
  return `${index && count < 10 ? count.toFixed(1) : Math.round(count)} ${units[index]}`;
}

export function plural(count, one, many = `${one}s`) {
  return `${count} ${count === 1 ? one : many}`;
}

export function badge(text, tone = "", title) {
  return h("span", { class: `badge ${tone}`, title }, text);
}

export function dot(on, title) {
  return h("span", { class: on ? "dot on" : "dot", role: "img", "aria-label": title, title });
}

export function button(symbol, label, run, { kind = "", title, disabled } = {}) {
  const node = h("button", { type: "button", class: kind, title, disabled }, icon(symbol), label);
  node.addEventListener("click", async () => {
    node.disabled = true;
    try {
      await run();
    } catch (error) {
      toast(error.message, "bad");
    } finally {
      node.disabled = false;
    }
  });
  return node;
}

export function submitButton(symbol, label) {
  return h("button", { type: "submit", class: "primary" }, icon(symbol), label);
}

export function header(title, text, ...actions) {
  return h(
    "header",
    { class: "page-header" },
    h("div", {}, h("h1", {}, title), h("p", {}, text)),
    h("div", { class: "actions" }, actions),
  );
}

export function section(title, text, ...actions) {
  return h(
    "header",
    { class: "section-header" },
    h("div", {}, h("h2", {}, title), text && h("p", {}, text)),
    h("div", { class: "actions" }, actions),
  );
}

export function empty(text) {
  return h("p", { class: "empty" }, text);
}

export function list(...items) {
  return h("ul", { class: "list" }, items);
}

export function item({ lead, title, badges = [], details = [], problems = [], actions = [] }) {
  return h(
    "li",
    {},
    lead,
    h(
      "div",
      { class: "item" },
      h("div", { class: "item-title" }, h("strong", {}, title), badges),
      h("div", { class: "details" }, details.filter(Boolean).map((detail) => h("span", {}, detail))),
      problems.map((problem) => h("p", { class: "problem" }, problem)),
    ),
    h("div", { class: "actions" }, actions),
  );
}

export function toast(text, tone = "good") {
  let stack = document.querySelector("#toasts");
  if (!stack) {
    stack = h("div", { id: "toasts", role: "status", popover: "manual" });
    document.body.append(stack);
  }
  const node = h("div", { class: `toast ${tone}` }, text);
  stack.append(node);
  while (stack.childElementCount > MAX_TOASTS) stack.firstElementChild.remove();
  if (stack.matches(":popover-open")) stack.hidePopover();
  stack.showPopover();
  const remove = () => {
    node.remove();
    if (!stack.childElementCount && stack.matches(":popover-open")) stack.hidePopover();
  };
  node.addEventListener("click", remove);
  setTimeout(remove, tone === "bad" ? 10000 : 5000);
}

export async function copy(text) {
  if (navigator.clipboard) {
    await navigator.clipboard.writeText(text);
  } else {
    const area = h("textarea", { value: text });
    (document.querySelector("dialog[open]:last-of-type") ?? document.body).append(area);
    area.select();
    document.execCommand("copy");
    area.remove();
  }
  toast("Copied.");
}

export function openDialog({ title, wide, content, mayClose = () => true, closed = () => {} }) {
  const heading = h("h2", {}, title);
  const node = h("dialog", { class: wide ? "wide" : "" }, heading, content);
  const close = () => node.close();
  const ask = async () => {
    if (await mayClose()) close();
  };
  node.addEventListener("cancel", (event) => {
    if (event.target !== node) return;
    event.preventDefault();
    ask();
  });
  node.addEventListener("close", () => {
    node.remove();
    closed();
  });
  document.body.append(node);
  node.showModal();
  return { node, close, ask };
}

export function confirm(title, text, action = "Delete", symbol = "trash") {
  return new Promise((resolve) => {
    let answer = false;
    const finish = (value) => {
      answer = value;
      dialog.close();
    };
    const dialog = openDialog({
      title,
      content: [
        h("p", {}, text),
        h(
          "footer",
          {},
          button("x", "Cancel", () => finish(false)),
          button(symbol, action, () => finish(true), { kind: "danger" }),
        ),
      ],
      closed: () => resolve(answer),
    });
  });
}

export function showLink(title, text, link) {
  const area = h("textarea", { class: "code", rows: 4, readOnly: true, value: link, "aria-label": "Link" });
  const dialog = openDialog({
    title,
    content: [
      h("p", {}, text),
      area,
      h(
        "footer",
        {},
        button("x", "Close", () => dialog.close()),
        button("copy", "Copy", () => copy(link), { kind: "primary" }),
      ),
    ],
  });
  area.select();
}

function selectBox(options, value, props = {}) {
  const known = options.map((option) => (typeof option === "string" ? [option, option] : option));
  if (value && !known.some(([key]) => key === value)) known.push([value, value]);
  return h(
    "select",
    props,
    known.map(([key, label]) => h("option", { value: key, selected: key === value }, label)),
  );
}

function rowsControl(field) {
  const body = h("div", { class: "rows" });
  const add = (value = {}) => {
    const cells = field.columns.map((column) => {
      if (column.kind === "check") {
        const box = h("input", { type: "checkbox", checked: Boolean(value[column.name]) });
        return { node: h("label", { class: "check" }, box, column.label), read: () => box.checked };
      }
      const props = { "aria-label": column.label, placeholder: column.placeholder };
      const input = column.options
        ? selectBox(column.options, value[column.name] ?? "", props)
        : h("input", { ...props, value: value[column.name] ?? "" });
      return { node: input, read: () => input.value.trim() };
    });
    const row = h(
      "div",
      { class: "row" },
      cells.map((cell) => cell.node),
      h("button", { type: "button", title: "Remove", "aria-label": "Remove", click: () => row.remove() }, icon("x")),
    );
    row.read = () => Object.fromEntries(cells.map((cell, index) => [field.columns[index].name, cell.read()]));
    body.append(row);
  };
  (field.value ?? []).forEach(add);
  return {
    node: h("div", {}, body, button("plus", "Add", () => add())),
    read: () => [...body.children].map((row) => row.read()),
  };
}

function checksControl(field) {
  const boxes = field.options.map((option) => {
    const [key, label] = typeof option === "string" ? [option, option] : option;
    const box = h("input", { type: "checkbox", value: key, checked: (field.value ?? []).includes(key) });
    return { box, node: h("label", { class: "check" }, box, label) };
  });
  return {
    node: h("div", { class: "checks" }, boxes.length ? boxes.map(({ node }) => node) : h("small", {}, "None.")),
    read: () => boxes.filter(({ box }) => box.checked).map(({ box }) => box.value),
  };
}

function control(field, id) {
  const props = { id, placeholder: field.placeholder, required: field.required };
  switch (field.kind) {
    case "rows":
      return rowsControl(field);
    case "checks":
      return checksControl(field);
    case "check": {
      const box = h("input", { id, type: "checkbox", checked: Boolean(field.value) });
      return { node: box, read: () => box.checked };
    }
    case "select": {
      const select = selectBox(field.options, field.value ?? "", { id });
      return { node: select, read: () => select.value };
    }
    case "code": {
      const area = h("textarea", {
        ...props,
        class: "code",
        rows: field.rows ?? 6,
        spellcheck: "false",
        value: field.value ?? "",
      });
      return { node: area, read: () => area.value };
    }
    default: {
      const input = h("input", {
        ...props,
        type: field.kind ?? "text",
        autocomplete: field.kind === "password" ? "new-password" : "off",
        min: field.min,
        step: field.step,
        value: field.value ?? "",
      });
      return { node: input, read: () => input.value.trim() };
    }
  }
}

export function openForm({ title, text, wide, fields, action = "Save", symbol = "save", submit }) {
  const known = fields.filter(Boolean).map((field, index) => {
    const id = `field-${index}`;
    const { node, read } = control(field, id);
    const grouped = field.kind === "rows" || field.kind === "checks";
    const label = grouped
      ? h("span", { class: "label" }, field.label)
      : h("label", { for: id }, field.label);
    const wrapper = h(
      "div",
      { class: "field", role: grouped && "group", "aria-label": grouped && field.label },
      label,
      node,
      field.help && h("small", {}, field.help),
    );
    return { ...field, wrapper, read };
  });
  const values = () => Object.fromEntries(known.map((field) => [field.name, field.read()]));
  const refresh = () => {
    const current = values();
    for (const field of known) {
      if (!field.when) continue;
      field.wrapper.hidden = !field.when(current);
      field.wrapper.querySelectorAll("input, textarea").forEach((input) => {
        input.disabled = field.wrapper.hidden;
      });
    }
  };
  refresh();
  const initial = JSON.stringify(values());
  const problem = h("p", { class: "problem", role: "alert" });
  problem.hidden = true;
  const save = submitButton(symbol, action);
  const onSubmit = async (event) => {
    event.preventDefault();
    save.disabled = true;
    problem.hidden = true;
    try {
      const message = await submit(values());
      dialog.close();
      if (message) toast(message);
    } catch (error) {
      problem.textContent = error.message;
      problem.hidden = false;
      problem.scrollIntoView({ block: "nearest" });
    } finally {
      save.disabled = false;
    }
  };
  const form = h(
    "form",
    { submit: onSubmit, input: refresh },
    text && h("p", {}, text),
    known.map((field) => field.wrapper),
    problem,
    h("footer", {}, button("x", "Cancel", () => dialog.ask()), save),
  );
  const dialog = openDialog({
    title,
    wide,
    content: form,
    mayClose: () =>
      JSON.stringify(values()) === initial ||
      confirm("Discard your changes?", "The changes in this form are not saved.", "Discard", "undo-2"),
  });
  return dialog;
}

export const optional = (text) => text || undefined;
export const number = (text) => (text === "" ? undefined : Number(text));
export const lines = (text) =>
  text
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean);
export const pairs = (object = {}) => Object.entries(object).map(([key, value]) => ({ key, value }));
export const fromPairs = (rows) =>
  Object.fromEntries(rows.filter(({ key }) => key).map(({ key, value }) => [key, value]));
