import { icon } from "./icons.js";
import {
  badge, button, bytes, confirm, empty, h, header, item, list, openDialog, openForm, plural, toast, when,
} from "./ui.js";

const SKILL_FILE = "SKILL.md";
const SKILL_TEMPLATE = "---\nname: NAME\ndescription: Describe when the agent uses this skill.\n---\n\n# NAME\n";

function template(app) {
  const accounts = new Map(app.data.accounts.map(({ provider, name }) => [provider, name]));
  if (!accounts.size) return "llm:\n  accounts: {}\n";
  return `llm:\n  accounts:\n${[...accounts].map(([provider, name]) => `    ${provider}: ${name}\n`).join("")}`;
}

function editPreset(app, preset, copyOf) {
  const source = preset ?? copyOf;
  openForm({
    title: preset ? `Preset ${preset.name}` : "New preset",
    text: "The configuration of the agent. The codespaces that use the preset read the changes at once.",
    wide: true,
    fields: [
      !preset && { name: "name", label: "Name", placeholder: "dev", required: true },
      { name: "yaml", label: "agent.yaml", kind: "code", rows: 16, value: source?.yaml ?? template(app) },
      { name: "agents_md", label: "AGENTS.md", kind: "code", rows: 10, value: source?.agents_md, help: "Instructions for the agent." },
      {
        name: "skills",
        label: "Skills",
        kind: "checks",
        options: app.data.skills.map(({ name }) => name),
        value: source?.skills,
      },
    ],
    async submit(values) {
      const name = preset?.name ?? values.name;
      if (!preset && app.data.presets.some((other) => other.name === name)) {
        throw new Error(`The preset ${name} exists already.`);
      }
      const { yaml, agents_md, skills } = values;
      await app.call("set_preset", { name, yaml, agents_md, skills });
      app.refresh("presets");
      return `Saved the preset ${name}.`;
    },
  });
}

async function showModels(app, { name }) {
  const { models, default_model: chosen, errors = [] } = await app.call("list_models", { preset: name });
  const dialog = openDialog({
    title: `Models of ${name}`,
    wide: true,
    content: [
      errors.map((error) => h("p", { class: "problem" }, error)),
      models.length
        ? h(
            "ul",
            { class: "names" },
            models.map(({ id }) => h("li", {}, h("code", {}, id), id === chosen && badge("Default", "good"))),
          )
        : empty("No models."),
      h("footer", {}, button("x", "Close", () => dialog.close())),
    ].flat(),
  });
}

function presetItem(app, preset) {
  const accounts = Object.entries(preset.model_accounts ?? {});
  return item({
    title: preset.name,
    details: [
      accounts.length
        ? `Accounts: ${accounts.map(([provider, name]) => `${name} (${provider})`).join(", ")}`
        : "No model accounts",
      preset.skills?.length && `Skills: ${preset.skills.join(", ")}`,
      ["Changed ", when(preset.updated_at)],
    ],
    actions: [
      button("pencil", "Edit", () => editPreset(app, preset)),
      button("bot", "Models", () => showModels(app, preset)),
      button("copy-plus", "Duplicate", () => editPreset(app, null, preset)),
      button("trash", "Delete", async () => {
        const text = "The oracle refuses this while an environment uses the preset as its default.";
        if (!(await confirm(`Delete the preset ${preset.name}?`, text))) return;
        await app.call("delete_preset", { name: preset.name });
        toast(`Deleted the preset ${preset.name}.`);
        app.refresh("presets");
      }),
    ],
  });
}

export const presets = {
  id: "presets",
  title: "Presets",
  lists: ["presets", "accounts", "skills"],
  render: (app) => [
    header(
      "Presets",
      "Agent configurations. A codespace uses one preset.",
      button("plus", "New preset", () => editPreset(app), { kind: "primary" }),
    ),
    app.data.presets.length ? list(app.data.presets.map((preset) => presetItem(app, preset))) : empty("No presets."),
  ],
};

function editFiles(app, name, original) {
  const files = new Map(original.map(({ path, content }) => [path, content]));
  const initial = JSON.stringify([...files]);
  let current = files.has(SKILL_FILE) ? SKILL_FILE : [...files.keys()][0];
  const tabs = h("div", { class: "files" });
  const area = h("textarea", {
    class: "code",
    rows: 24,
    spellcheck: "false",
    "aria-label": "Content of the file",
    input: () => files.set(current, area.value),
  });
  const problem = h("p", { class: "problem", role: "alert" });
  problem.hidden = true;
  const show = (path) => {
    current = path;
    area.value = files.get(path) ?? "";
    tabs.replaceChildren(
      ...[...files.keys()].sort().map((path) =>
        h(
          "button",
          { type: "button", "aria-pressed": String(path === current), click: () => show(path) },
          icon("file-text"),
          path,
        ),
      ),
    );
  };
  const addFile = () =>
    openForm({
      title: "New file",
      fields: [{ name: "path", label: "Path", placeholder: "scripts/run.sh", required: true }],
      action: "Add",
      symbol: "plus",
      async submit({ path }) {
        if (files.has(path)) throw new Error("The skill has this file already.");
        files.set(path, "");
        show(path);
      },
    });
  const removeFile = async () => {
    if (current === SKILL_FILE) throw new Error(`A skill needs ${SKILL_FILE}.`);
    if (!(await confirm(`Delete ${current}?`, "The oracle deletes the file when you save the skill."))) return;
    files.delete(current);
    show(SKILL_FILE);
  };
  const save = async () => {
    problem.hidden = true;
    try {
      const all = [...files].map(([path, content]) => ({ path, content }));
      await app.call("set_skill", { name, files: all });
    } catch (error) {
      problem.textContent = error.message;
      problem.hidden = false;
      return;
    }
    dialog.close();
    toast(`Saved the skill ${name}.`);
    app.refresh("skills");
  };
  const dialog = openDialog({
    title: `Skill ${name}`,
    wide: true,
    content: [
      h(
        "div",
        { class: "toolbar" },
        tabs,
        button("file-plus", "New file", addFile),
        button("trash", "Delete file", removeFile),
      ),
      area,
      problem,
      h(
        "footer",
        {},
        button("x", "Cancel", () => dialog.ask()),
        button("save", "Save", save, { kind: "primary" }),
      ),
    ],
    mayClose: () =>
      JSON.stringify([...files]) === initial ||
      confirm("Discard your changes?", "The changes to this skill are not saved.", "Discard", "undo-2"),
  });
  show(current);
}

function newSkill(app, copyOf) {
  openForm({
    title: copyOf ? `Duplicate ${copyOf}` : "New skill",
    fields: [{ name: "name", label: "Name", placeholder: "code-review", required: true }],
    action: "Continue",
    symbol: "arrow-right",
    async submit({ name }) {
      if (app.data.skills.some((other) => other.name === name)) throw new Error(`The skill ${name} exists already.`);
      const files = copyOf
        ? (await app.call("get_skill", { name: copyOf })).files
        : [{ path: SKILL_FILE, content: SKILL_TEMPLATE.replaceAll("NAME", name) }];
      editFiles(app, name, files);
    },
  });
}

function skillItem(app, skill) {
  const users = app.data.presets.filter(({ skills }) => skills?.includes(skill.name)).map(({ name }) => name);
  return item({
    title: skill.name,
    details: [
      skill.description,
      `${plural(skill.files.length, "file")}, ${bytes(skill.bytes)}`,
      users.length ? `Presets: ${users.join(", ")}` : "No preset uses it",
      ["Changed ", when(skill.updated_at)],
    ],
    actions: [
      button("pencil", "Edit", async () => {
        const { files } = await app.call("get_skill", { name: skill.name });
        editFiles(app, skill.name, files);
      }),
      button("copy-plus", "Duplicate", () => newSkill(app, skill.name)),
      button("trash", "Delete", async () => {
        const text = "The oracle refuses this while a preset selects the skill.";
        if (!(await confirm(`Delete the skill ${skill.name}?`, text))) return;
        await app.call("delete_skill", { name: skill.name });
        toast(`Deleted the skill ${skill.name}.`);
        app.refresh("skills");
      }),
    ],
  });
}

export const skills = {
  id: "skills",
  title: "Skills",
  lists: ["skills", "presets"],
  render: (app) => [
    header(
      "Skills",
      "Instructions and scripts for special tasks. A preset selects its skills.",
      button("plus", "New skill", () => newSkill(app), { kind: "primary" }),
    ),
    app.data.skills.length ? list(app.data.skills.map((skill) => skillItem(app, skill))) : empty("No skills."),
  ],
};
