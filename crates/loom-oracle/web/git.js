import { badge, button, confirm, empty, h, header, item, list, openForm, optional, section, toast, when } from "./ui.js";

const WARNING = 14 * 86400;
const ROUTES = [
  ["direct", "The oracle connects to the provider"],
  ["hosts", "A host connects to the provider"],
];

function editProvider(app, provider) {
  const first = !provider && !app.data.providers.length;
  openForm({
    title: provider ? `Git provider ${provider.name}` : "Add a Git provider",
    text: "github.com or a GitHub Enterprise Server.",
    fields: [
      !provider && { name: "name", label: "Name", value: first ? "github" : "", required: true },
      { name: "web_url", label: "Web URL", value: provider?.web_url ?? (first ? "https://github.com" : ""), required: true },
      { name: "api_url", label: "API URL", value: provider?.api_url, help: "Empty for the default of the provider." },
      { name: "git_name", label: "Git name", value: provider?.git_name, help: "Empty for the name of the user of the credential." },
      { name: "git_email", label: "Git email", value: provider?.git_email },
      { name: "route", label: "Route", kind: "select", options: ROUTES, value: provider?.route },
    ],
    async submit(values) {
      const name = provider?.name ?? values.name;
      await app.call("set_git_provider", {
        name,
        web_url: values.web_url,
        api_url: optional(values.api_url),
        git_name: optional(values.git_name),
        git_email: optional(values.git_email),
        route: values.route,
      });
      app.refresh("providers");
      return `Saved the Git provider ${name}.`;
    },
  });
}

function editCredential(app, credential, provider) {
  openForm({
    title: credential ? `Git credential ${credential.name}` : `Add a Git credential for ${provider}`,
    fields: [
      !credential && { name: "name", label: "Name", placeholder: "github-work", required: true },
      { name: "owner", label: "Owner", value: credential?.owner, help: "Empty for all repositories of the provider." },
      { name: "repository", label: "Repository", value: credential?.repository, help: "Empty for all repositories of the owner." },
      {
        name: "token",
        label: "Token",
        kind: "password",
        required: !credential,
        help: credential
          ? "Empty to keep the token."
          : "A fine-grained personal access token needs Contents (write), Pull requests (write), and Metadata (read). You cannot read it again.",
      },
    ],
    async submit(values) {
      const name = credential?.name ?? values.name;
      await app.call("set_git_credential", {
        name,
        provider: credential?.provider ?? provider,
        owner: optional(values.owner),
        repository: optional(values.repository),
        token: optional(values.token),
      });
      app.refresh("credentials");
      return `Saved the Git credential ${name}.`;
    },
  });
}

function credentialItem(app, credential) {
  const { name, owner, repository, expires_at: expires } = credential;
  const users = app.data.environments
    .filter(({ environment }) => environment.access?.git_credentials?.includes(name))
    .map((environment) => environment.name);
  const soon = expires && expires - Date.now() / 1000 < WARNING;
  return item({
    title: name,
    badges: [badge(owner ? `${owner}/${repository ?? "*"}` : "All repositories"), soon && badge("Expires soon", "warn")],
    details: [
      credential.login && `User ${credential.login}`,
      expires && ["Expires ", when(expires)],
      users.length ? `Environments: ${users.join(", ")}` : "No environment uses it",
      credential.checked_at && ["Checked ", when(credential.checked_at)],
    ],
    problems: [credential.check_error].filter(Boolean),
    actions: [
      button("circle-check", "Check", async () => {
        const { credential: checked } = await app.call("check_git_credential", { name });
        if (checked.check_error) toast(checked.check_error, "bad");
        else toast(`The token of ${name} works.`);
        app.refresh("credentials");
      }),
      button("pencil", "Edit", () => editCredential(app, credential)),
      button("trash", "Delete", async () => {
        const text = "The oracle refuses this while an environment uses the credential.";
        if (!(await confirm(`Delete the Git credential ${name}?`, text))) return;
        await app.call("delete_git_credential", { name });
        toast(`Deleted the Git credential ${name}.`);
        app.refresh("credentials");
      }),
    ],
  });
}

function providerSection(app, provider) {
  const { name } = provider;
  const credentials = app.data.credentials.filter((credential) => credential.provider === name);
  const identity = [provider.git_name, provider.git_email].filter(Boolean).join(", ");
  const remove = async () => {
    if (!(await confirm(`Delete the Git provider ${name}?`, "The oracle refuses this while Git credentials use the provider."))) return;
    await app.call("delete_git_provider", { name });
    toast(`Deleted the Git provider ${name}.`);
    app.refresh("providers");
  };
  return h(
    "section",
    {},
    section(
      name,
      [provider.web_url, provider.route === "hosts" && "through a host", identity].filter(Boolean).join(" · "),
      button("plus", "Add credential", () => editCredential(app, null, name)),
      button("pencil", "Edit", () => editProvider(app, provider)),
      button("trash", "Delete", remove),
    ),
    credentials.length
      ? list(credentials.map((credential) => credentialItem(app, credential)))
      : empty("No credentials. The codespaces can read only public repositories."),
  );
}

export default {
  id: "git",
  title: "Git providers",
  lists: ["providers", "credentials", "environments"],
  render: (app) => [
    header(
      "Git providers",
      "The GitHub servers and the tokens for your repositories. An environment selects its credentials.",
      button("plus", "Add provider", () => editProvider(app), { kind: "primary" }),
    ),
    ...(app.data.providers.length
      ? app.data.providers.map((provider) => providerSection(app, provider))
      : [empty("No Git providers. Add github.com or your GitHub Enterprise Server.")]),
  ],
};
