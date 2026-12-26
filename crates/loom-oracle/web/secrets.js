import { button, confirm, empty, header, item, list, openForm, toast, when } from "./ui.js";

function edit(app, secret) {
  openForm({
    title: secret ? `Replace the value of ${secret.name}` : "New secret",
    text: "The oracle keeps the value encrypted. You cannot read it again.",
    fields: [
      !secret && { name: "name", label: "Name", placeholder: "npm-token", required: true },
      { name: "value", label: "Value", kind: "code", rows: 5, required: true, help: "One line, or the content of a file." },
    ],
    async submit(values) {
      const name = secret?.name ?? values.name;
      if (!secret && app.data.secrets.some((other) => other.name === name)) {
        throw new Error(`The secret ${name} exists already.`);
      }
      await app.call("set_secret", { name, value: values.value });
      app.refresh("secrets");
      return `Saved the secret ${name}.`;
    },
  });
}

function secretItem(app, secret) {
  return item({
    title: secret.name,
    details: [
      secret.environments?.length ? `Environments: ${secret.environments.join(", ")}` : "No environment uses it",
      ["Changed ", when(secret.updated_at)],
    ],
    actions: [
      button("replace", "Replace", () => edit(app, secret)),
      button("trash", "Delete", async () => {
        const text = "The oracle refuses this while an environment uses the secret.";
        if (!(await confirm(`Delete the secret ${secret.name}?`, text))) return;
        await app.call("delete_secret", { name: secret.name });
        toast(`Deleted the secret ${secret.name}.`);
        app.refresh("secrets");
      }),
    ],
  });
}

export default {
  id: "secrets",
  title: "Secrets",
  lists: ["secrets"],
  render: (app) => [
    header(
      "Secrets",
      "Values for the variables and the files of the codespaces. An environment selects its secrets.",
      button("plus", "New secret", () => edit(app), { kind: "primary" }),
    ),
    app.data.secrets.length ? list(app.data.secrets.map((secret) => secretItem(app, secret))) : empty("No secrets."),
  ],
};
