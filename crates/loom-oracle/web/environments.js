import {
  badge, button, confirm, empty, fromPairs, h, header, item, list, number, openForm, optional, pairs, plural, section,
  toast, when,
} from "./ui.js";

const VARIABLES = [
  { name: "key", label: "Variable", placeholder: "NAME" },
  { name: "value", label: "Value", placeholder: "value" },
];

function warn(warnings = []) {
  warnings.forEach((warning) => toast(warning, "bad"));
}

function environmentFields(app, environment) {
  const { hosts, volumes, features, credentials, secrets, presets } = app.data;
  const { image = {}, access = {}, defaults = {} } = environment;
  const names = secrets.map(({ name }) => name);
  return [
    { name: "host", label: "Host", kind: "select", options: hosts.map(({ name }) => name), value: environment.host },
    { name: "base_image", label: "Base image", value: image.base_image, help: "Empty for the default image." },
    { name: "variables", label: "Environment variables", kind: "rows", columns: VARIABLES, value: pairs(image.variables) },
    {
      name: "features",
      label: "Features",
      kind: "rows",
      columns: [{ name: "feature", label: "Feature", options: features.map(({ name }) => name) }],
      value: (image.features ?? []).map((feature) => ({ feature })),
      help: "The host installs the features in this sequence.",
    },
    { name: "setup_script", label: "Setup script", kind: "code", value: image.setup_script, help: "Runs once, when the host builds the image." },
    { name: "startup_script", label: "Startup script", kind: "code", value: environment.startup_script, help: "Runs once in each new codespace, for example to clone repositories." },
    {
      name: "volumes",
      label: "Volumes",
      kind: "rows",
      columns: [
        { name: "volume", label: "Volume", options: [...new Set(volumes.map(({ name }) => name))] },
        { name: "path", label: "Path", placeholder: "/home/dev/.cache" },
        { name: "read_only", label: "Read-only", kind: "check" },
      ],
      value: environment.volumes,
      help: "Select volumes of the host of this environment.",
    },
    {
      name: "git_credentials",
      label: "Git credentials",
      kind: "checks",
      options: credentials.map(({ name, provider }) => [name, `${name} (${provider})`]),
      value: access.git_credentials,
      help: "At most one for each Git provider.",
    },
    {
      name: "secrets",
      label: "Secret variables",
      kind: "rows",
      columns: [VARIABLES[0], { name: "value", label: "Secret", options: names }],
      value: pairs(access.secrets),
    },
    {
      name: "secret_files",
      label: "Secret files",
      kind: "rows",
      columns: [
        { name: "key", label: "Path", placeholder: "~/.kube/config" },
        { name: "value", label: "Secret", options: names },
      ],
      value: pairs(access.secret_files),
    },
    { name: "preset", label: "Default preset", kind: "select", options: [["", "None"], ...presets.map(({ name }) => name)], value: defaults.preset },
    { name: "cpus", label: "Default CPUs", kind: "number", min: 1, value: defaults.cpus, placeholder: "2" },
    { name: "memory_mib", label: "Default memory (MiB)", kind: "number", min: 1, value: defaults.memory_mib, placeholder: "4096" },
  ];
}

function environmentFrom(values) {
  return {
    host: values.host,
    image: {
      base_image: optional(values.base_image),
      setup_script: optional(values.setup_script),
      variables: fromPairs(values.variables),
      features: values.features.map(({ feature }) => feature).filter(Boolean),
    },
    volumes: values.volumes.filter(({ volume }) => volume),
    defaults: { preset: optional(values.preset), cpus: number(values.cpus), memory_mib: number(values.memory_mib) },
    access: {
      git_credentials: values.git_credentials,
      secrets: fromPairs(values.secrets),
      secret_files: fromPairs(values.secret_files),
    },
    startup_script: optional(values.startup_script),
  };
}

function editEnvironment(app, named) {
  openForm({
    title: named ? `Environment ${named.name}` : "New environment",
    text: named && "The changes to the image, the volumes, and the startup script apply to new codespaces.",
    wide: true,
    fields: [
      !named && { name: "name", label: "Name", placeholder: "acme", required: true },
      ...environmentFields(app, named?.environment ?? {}),
    ],
    async submit(values) {
      const name = named?.name ?? values.name;
      if (!named && app.data.environments.some((other) => other.name === name)) {
        throw new Error(`The environment ${name} exists already.`);
      }
      const { warnings } = await app.call("set_environment", { name, environment: environmentFrom(values) });
      warn(warnings);
      app.refresh("environments");
      return `Saved the environment ${name}.`;
    },
  });
}

function renameEnvironment(app, { name }) {
  openForm({
    title: `Rename ${name}`,
    text: "The environment keeps its codespaces, its notes, and its stored sessions.",
    fields: [{ name: "name", label: "Name", value: name, required: true }],
    async submit(values) {
      await app.call("rename_environment", { name, new_name: values.name });
      app.refresh("environments");
    },
  });
}

function copyEnvironment(app, { name }) {
  openForm({
    title: `Duplicate ${name}`,
    fields: [
      { name: "name", label: "Name of the copy", required: true },
      { name: "notes", label: "Copy the notes too", kind: "check" },
    ],
    action: "Duplicate",
    symbol: "copy-plus",
    async submit(values) {
      const { warnings } = await app.call("copy_environment", { from: name, ...values });
      warn(warnings);
      app.refresh("environments");
      return `Made the environment ${values.name}.`;
    },
  });
}

function environmentItem(app, named) {
  const { name, environment } = named;
  const { image, access = {}, volumes = [] } = environment;
  const secrets = Object.keys(access.secrets ?? {}).length + Object.keys(access.secret_files ?? {}).length;
  const refresh = () => app.refresh("environments");
  return item({
    title: name,
    badges: [named.default && badge("Default", "good")],
    details: [
      `Host ${environment.host}`,
      image.base_image,
      image.features?.length && `Features: ${image.features.join(", ")}`,
      environment.startup_script && "Startup script",
      volumes.length > 0 && plural(volumes.length, "volume"),
      access.git_credentials?.length && `Git: ${access.git_credentials.join(", ")}`,
      secrets > 0 && plural(secrets, "secret"),
      environment.defaults?.preset && `Preset ${environment.defaults.preset}`,
      ["Changed ", when(named.updated_at)],
    ],
    actions: [
      button("pencil", "Edit", () => editEnvironment(app, named)),
      button("hammer", "Build image", async () => {
        toast(`${environment.host} builds the image of ${name}. This can take some minutes.`);
        const { built } = await app.call("prebuild_environment", { name });
        toast(built ? `Built the image of ${name}.` : `The image of ${name} is current.`);
      }),
      button(named.default ? "star-off" : "star", named.default ? "Clear default" : "Make default", async () => {
        await app.call("set_default_environment", { name: named.default ? undefined : name });
        refresh();
      }),
      button("text-cursor-input", "Rename", () => renameEnvironment(app, named)),
      button("copy-plus", "Duplicate", () => copyEnvironment(app, named)),
      button("trash", "Delete", async () => {
        const text = "This also deletes its notes, its closed codespaces, and their stored sessions. The oracle refuses this while the environment has open codespaces.";
        if (!(await confirm(`Delete the environment ${name}?`, text))) return;
        await app.call("delete_environment", { name });
        toast(`Deleted the environment ${name}.`);
        refresh();
      }),
    ],
  });
}

function editFeature(app, named) {
  openForm({
    title: named ? `Feature ${named.name}` : "New feature",
    wide: true,
    fields: [
      !named && { name: "name", label: "Name", placeholder: "rust", required: true },
      { name: "variables", label: "Environment variables", kind: "rows", columns: VARIABLES, value: pairs(named?.feature.variables) },
      { name: "setup_script", label: "Setup script", kind: "code", rows: 14, value: named?.feature.setup_script },
    ],
    async submit(values) {
      const name = named?.name ?? values.name;
      if (!named && app.data.features.some((other) => other.name === name)) {
        throw new Error(`The feature ${name} exists already.`);
      }
      const feature = { setup_script: optional(values.setup_script), variables: fromPairs(values.variables) };
      await app.call("set_feature", { name, feature });
      app.refresh("features");
      return `Saved the feature ${name}.`;
    },
  });
}

function featureItem(app, named) {
  const users = app.data.environments
    .filter(({ environment }) => environment.image.features?.includes(named.name))
    .map(({ name }) => name);
  return item({
    title: named.name,
    details: [
      users.length ? `Environments: ${users.join(", ")}` : "No environment uses it",
      ["Changed ", when(named.updated_at)],
    ],
    actions: [
      button("pencil", "Edit", () => editFeature(app, named)),
      button("trash", "Delete", async () => {
        const text = "The oracle refuses this while an environment uses the feature.";
        if (!(await confirm(`Delete the feature ${named.name}?`, text))) return;
        await app.call("delete_feature", { name: named.name });
        toast(`Deleted the feature ${named.name}.`);
        app.refresh("features");
      }),
    ],
  });
}

export default {
  id: "environments",
  title: "Environments",
  lists: ["environments", "features", "hosts", "volumes", "credentials", "secrets", "presets"],
  render(app) {
    const { environments, features, hosts } = app.data;
    return [
      header(
        "Environments",
        "The host, the image, and the access of the codespaces.",
        hosts.length > 0 && button("plus", "New environment", () => editEnvironment(app), { kind: "primary" }),
      ),
      environments.length
        ? list(environments.map((named) => environmentItem(app, named)))
        : empty(hosts.length ? "No environments." : "No environments. An environment needs a host, so add one first."),
      h(
        "section",
        {},
        section(
          "Features",
          "Setup steps that environments can share.",
          button("plus", "New feature", () => editFeature(app)),
        ),
        features.length ? list(features.map((named) => featureItem(app, named))) : empty("No features."),
      ),
    ];
  },
};
