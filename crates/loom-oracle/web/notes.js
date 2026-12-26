import { button, bytes, confirm, empty, h, header, item, list, openForm, section, toast, when } from "./ui.js";

const size = (text) => new TextEncoder().encode(text).length;

function preview(text) {
  const line = text.split("\n").find((line) => line.trim()) ?? "";
  return line.replace(/^#+\s*/, "").slice(0, 120);
}

function save(app, environment, directory, text) {
  return app.call("set_notes", { environment, directory, text });
}

function edit(app, notes) {
  let known = notes.text;
  openForm({
    title: `Notes of ${notes.directory}`,
    text: `Environment ${notes.environment}. New codespaces start with these notes. An open codespace keeps its own copy, and merges it with these notes when it sends its changes.`,
    wide: true,
    fields: [{ name: "text", label: "Notes", kind: "code", rows: 24, value: notes.text }],
    async submit({ text }) {
      const { environment, directory } = notes;
      const current = await app.call("get_notes", { environment, directory });
      if (current.text !== known) {
        const question = "These notes changed on the oracle after you opened them. Your text replaces the changes.";
        if (!(await confirm("Replace the newer notes?", question, "Replace", "replace"))) {
          throw new Error("The notes are not saved. Copy your text, and open the notes again to see the changes.");
        }
        known = current.text;
      }
      await save(app, environment, directory, text);
      app.refresh("notes");
      return "Saved the notes.";
    },
  });
}

function create(app) {
  openForm({
    title: "New notes",
    text: "The sessions in a directory share its notes.",
    wide: true,
    fields: [
      {
        name: "environment",
        label: "Environment",
        kind: "select",
        options: app.data.environments.map(({ name }) => name),
      },
      {
        name: "directory",
        label: "Directory",
        value: "/workspaces",
        required: true,
        help: "A directory in /workspaces, for example /workspaces/server.",
      },
      { name: "text", label: "Notes", kind: "code", rows: 18 },
    ],
    action: "Create",
    symbol: "plus",
    async submit({ environment, directory, text }) {
      if (!text.trim()) throw new Error("Write the notes.");
      const current = await app.call("get_notes", { environment, directory });
      if (current.text) throw new Error("This directory has notes already. Edit them instead.");
      await save(app, environment, directory, text);
      app.refresh("notes");
      return "Saved the notes.";
    },
  });
}

function notesItem(app, notes) {
  return item({
    title: notes.directory,
    details: [preview(notes.text), bytes(size(notes.text)), ["Changed ", when(notes.updated_at)]],
    actions: [
      button("pencil", "Edit", () => edit(app, notes)),
      button("trash", "Delete", async () => {
        const text = `The notes of ${notes.directory} in the environment ${notes.environment} are deleted. You cannot undo this.`;
        if (!(await confirm("Delete these notes?", text))) return;
        await save(app, notes.environment, notes.directory, "");
        toast("Deleted the notes.");
        app.refresh("notes");
      }),
    ],
  });
}

export default {
  id: "notes",
  title: "Notes",
  lists: ["notes", "environments"],
  render(app) {
    const { notes, environments } = app.data;
    const groups = environments
      .map(({ name }) => [name, notes.filter(({ environment }) => environment === name)])
      .filter(([, own]) => own.length);
    return [
      header(
        "Notes",
        "What the agents know about each directory. The codespaces of an environment share its notes.",
        environments.length > 0 && button("plus", "New notes", () => create(app), { kind: "primary" }),
      ),
      ...groups.map(([name, own]) =>
        h("section", {}, section(name), list(own.map((entry) => notesItem(app, entry)))),
      ),
      ...(groups.length
        ? []
        : [empty(environments.length ? "No notes." : "No notes. Notes belong to an environment, so add one first.")]),
    ];
  },
};
