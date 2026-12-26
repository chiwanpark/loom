import { badge, button, bytes, confirm, empty, h, header, item, list, plural, section, toast, when } from "./ui.js";

let filter = "";
const selected = new Set();

const keyOf = (archive, session) => `${archive.codespace}/${session.id}`;
const titleOf = (session) => session.title ?? "Untitled session";
const nameOf = (archive) => `${archive.environment} / ${archive.name}`;

function matches(archive, session) {
  const text = [nameOf(archive), titleOf(session), session.model].join(" ").toLowerCase();
  return filter
    .toLowerCase()
    .split(/\s+/)
    .every((word) => text.includes(word));
}

async function remove(app, codespace, session) {
  await app.call("delete_session_archive", { codespace, session });
}

async function removeSelected(app) {
  const chosen = app.data.archives.flatMap((archive) =>
    archive.sessions
      .filter((session) => selected.has(keyOf(archive, session)))
      .map((session) => [archive.codespace, session.id]),
  );
  const count = plural(chosen.length, "session");
  if (!(await confirm(`Delete ${count}?`, "You cannot undo this."))) return;
  try {
    for (const [codespace, session] of chosen) await remove(app, codespace, session);
    toast(`Deleted ${count}.`);
  } finally {
    selected.clear();
    app.refresh("archives");
  }
}

function sessionItem(app, archive, session) {
  const key = keyOf(archive, session);
  const box = h("input", {
    type: "checkbox",
    id: `select-${key}`,
    checked: selected.has(key),
    "aria-label": `Select ${titleOf(session)}`,
    change: () => {
      if (box.checked) selected.add(key);
      else selected.delete(key);
      app.render();
    },
  });
  return item({
    lead: box,
    title: titleOf(session),
    badges: [session.resumed && badge("Resumed", "", "A session in a different codespace continues this session.")],
    details: [session.model, ["Changed ", when(session.updated_at)]],
    actions: [
      button("trash", "Delete", async () => {
        const text = `The session “${titleOf(session)}” of ${nameOf(archive)} is deleted. You cannot undo this.`;
        if (!(await confirm("Delete this session?", text))) return;
        await remove(app, archive.codespace, session.id);
        selected.delete(key);
        toast("Deleted the session.");
        app.refresh("archives");
      }),
    ],
  });
}

function archiveSection(app, archive, sessions) {
  const removeAll = button("trash", "Delete all", async () => {
    const count = plural(archive.sessions.length, "session");
    const text = `The oracle deletes its copy of ${count} of ${nameOf(archive)}. You cannot undo this.`;
    if (!(await confirm("Delete all sessions of this codespace?", text))) return;
    await remove(app, archive.codespace);
    toast(`Deleted the sessions of ${nameOf(archive)}.`);
    app.refresh("archives");
  });
  const text = [
    bytes(archive.size),
    " · saved ",
    when(archive.saved_at),
    archive.delete_at && [" · the oracle deletes it ", when(archive.delete_at)],
  ];
  return h(
    "section",
    {},
    section(nameOf(archive), text, removeAll),
    archive.error && h("p", { class: "problem" }, archive.error),
    list(sessions.map((session) => sessionItem(app, archive, session))),
  );
}

export default {
  id: "sessions",
  title: "Sessions",
  lists: ["archives"],
  render(app) {
    const { archives } = app.data;
    const count = archives.flatMap((archive) =>
      archive.sessions.filter((session) => selected.has(keyOf(archive, session))),
    ).length;
    const search = h("input", {
      id: "session-filter",
      type: "search",
      placeholder: "Filter by title, codespace, or model",
      "aria-label": "Filter the sessions",
      value: filter,
      input: () => {
        filter = search.value;
        app.render();
      },
    });
    const shown = archives
      .map((archive) => [archive, archive.sessions.filter((session) => matches(archive, session))])
      .filter(([archive, sessions]) => sessions.length || (!filter && archive.error));
    const none = archives.length
      ? "No session matches the filter."
      : "No stored sessions. The oracle stores the sessions of a codespace when the codespace closes.";
    return [
      header(
        "Sessions",
        "The stored sessions of closed codespaces. The sessions of open codespaces stay in the codespaces.",
        count > 0 && button("trash", `Delete ${count} selected`, () => removeSelected(app), { kind: "danger" }),
      ),
      archives.length > 0 && search,
      shown.length ? shown.map(([archive, sessions]) => archiveSection(app, archive, sessions)) : empty(none),
    ].flat(Infinity).filter(Boolean);
  },
};
