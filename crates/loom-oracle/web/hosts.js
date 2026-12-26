import {
  badge, button, bytes, confirm, dot, empty, h, header, item, lines, list, number, openForm, optional, plural, section,
  showLink, toast, when,
} from "./ui.js";

const MIB = 1024 * 1024;

async function addHost(app) {
  const { link } = await app.call("create_host_pairing");
  showLink(
    "Add a host",
    "Run this command on the host, and then start loom-host serve as a service. The link works once, for 10 minutes.",
    `loom-host join '${link}'`,
  );
}

function limits(app, host) {
  const { max_codespaces, max_running, idle_stop_secs, retention_secs } = host.limits;
  const amount = (seconds, unit) => (seconds === undefined ? "" : seconds / unit);
  openForm({
    title: `Limits of ${host.name}`,
    text: "Leave a field empty for no maximum, or for the default of the oracle.",
    fields: [
      { name: "codespaces", label: "Maximum codespaces", kind: "number", min: 1, value: max_codespaces, help: "Open codespaces, running or stopped." },
      { name: "running", label: "Maximum running codespaces", kind: "number", min: 1, value: max_running },
      { name: "idle", label: "Idle stop (minutes)", kind: "number", min: 0, step: "any", value: amount(idle_stop_secs, 60), help: "Stop a codespace after this time without activity. 0 turns it off." },
      { name: "retention", label: "Retention (days)", kind: "number", min: 0, step: "any", value: amount(retention_secs, 86400), help: "Delete a codespace after it is stopped for this time. 0 keeps stopped codespaces." },
    ],
    async submit({ codespaces, running, idle, retention }) {
      const seconds = (text, unit) => (text === "" ? undefined : Math.round(Number(text) * unit));
      await app.call("set_host_limits", {
        name: host.name,
        limits: {
          max_codespaces: number(codespaces),
          max_running: number(running),
          idle_stop_secs: seconds(idle, 60),
          retention_secs: seconds(retention, 86400),
        },
      });
      app.refresh("hosts");
      return "Saved the limits.";
    },
  });
}

function images(app, host) {
  const { ca_certificates: certificates = [], docker = {} } = host.environment;
  openForm({
    title: `Images of ${host.name}`,
    text: "These settings apply to each codespace image that this host builds.",
    wide: true,
    fields: [
      {
        name: "certificates",
        label: "CA certificates",
        kind: "code",
        rows: 10,
        value: certificates.join("\n"),
        placeholder: "-----BEGIN CERTIFICATE-----",
        help: "One or more certificates in PEM format.",
      },
      { name: "mirrors", label: "Docker registry mirrors", kind: "code", rows: 3, value: (docker.registry_mirrors ?? []).join("\n"), help: "One URL on each line." },
    ],
    async submit(values) {
      const found = values.certificates.match(/-----BEGIN CERTIFICATE-----[\s\S]*?-----END CERTIFICATE-----/g) ?? [];
      if (values.certificates.trim() && !found.length) throw new Error("The CA certificates are not in PEM format.");
      await app.call("set_host_environment", {
        name: host.name,
        environment: { ca_certificates: found.map((text) => `${text}\n`), docker: { registry_mirrors: lines(values.mirrors) } },
      });
      app.refresh("hosts");
      return "Saved the image settings.";
    },
  });
}

function ssh(app, host) {
  openForm({
    title: `SSH destination of ${host.name}`,
    text: "The desktop client can connect to the codespaces of this host over SSH. Leave the field empty to turn it off.",
    fields: [{ name: "destination", label: "SSH destination", value: host.ssh, placeholder: "me@box.example.com" }],
    async submit({ destination }) {
      await app.call("set_host_ssh", { name: host.name, destination: optional(destination) });
      app.refresh("hosts");
      return "Saved the SSH destination.";
    },
  });
}

function addVolume(app, host) {
  openForm({
    title: `New volume on ${host.name}`,
    text: "A volume keeps its files when codespaces close.",
    fields: [
      { name: "name", label: "Name", placeholder: "cache", required: true },
      { name: "kind", label: "Kind", kind: "select", options: [["incus", "Incus volume"], ["directory", "Directory on the host"]] },
      { name: "size", label: "Size limit (GiB)", kind: "number", min: 1, step: "any", help: "Empty for no limit.", when: ({ kind }) => kind === "incus" },
      { name: "path", label: "Path on the host", placeholder: "/srv/cache", required: true, help: "The rules of the host must allow this path.", when: ({ kind }) => kind === "directory" },
    ],
    action: "Create",
    symbol: "plus",
    async submit({ name, kind, size, path }) {
      const fields = kind === "incus" ? { size_mib: size === "" ? undefined : Math.round(size * 1024) } : { path };
      await app.call("create_volume", { host: host.name, name, kind, ...fields });
      app.refresh("volumes");
      return `Made the volume ${name}.`;
    },
  });
}

async function check(app, host, docker) {
  const { host: result } = await app.call("check_host", { name: host.name, docker });
  const bad = result.checks?.filter(({ status }) => status !== "ok").length ?? 0;
  toast(bad ? `${host.name}: ${plural(bad, "check")} to look at.` : `${host.name} passed all checks.`, bad ? "bad" : "good");
  app.refresh("hosts");
}

function volumeItem(app, volume) {
  return item({
    title: volume.name,
    badges: [badge(volume.kind === "incus" ? "Incus" : "Directory")],
    details: [volume.path, volume.size_mib && bytes(volume.size_mib * MIB)],
    actions: [
      button("trash", "Delete", async () => {
        const text = "The host deletes the files of an Incus volume. The oracle refuses this while an environment or an open codespace uses the volume.";
        if (!(await confirm(`Delete the volume ${volume.name}?`, text))) return;
        await app.call("delete_volume", { host: volume.host, name: volume.name });
        toast(`Deleted the volume ${volume.name}.`);
        app.refresh("volumes");
      }),
    ],
  });
}

function hostSection(app, host) {
  const { report } = host;
  const volumes = app.data.volumes.filter((volume) => volume.host === host.name);
  const problems = [
    ...(host.checks ?? [])
      .filter(({ status }) => status !== "ok")
      .map(({ name, detail, summary }) => `${name}: ${detail || summary || "failed"}`),
    ...(host.reach ?? []).filter(({ error }) => error).map(({ name, error }) => `Cannot reach ${name}: ${error}`),
  ];
  const remove = async () => {
    const text = "The host cannot connect to the oracle again. The oracle refuses this while environments or codespaces use the host.";
    if (!(await confirm(`Remove the host ${host.name}?`, text, "Remove"))) return;
    await app.call("remove_host", { name: host.name });
    toast(`Removed the host ${host.name}.`);
    app.refresh("hosts");
  };
  return h(
    "section",
    {},
    list(
      item({
        lead: dot(host.connected, host.connected ? "Connected" : "Not connected"),
        title: host.name,
        badges: [!host.connected && badge("Offline", "warn")],
        details: [
          `${plural(host.codespaces, "codespace")}, ${host.running} running`,
          report && `${report.cpus} CPUs, ${bytes(report.memory_mib * MIB)}`,
          report && `${report.driver}, version ${report.version}`,
          host.ssh && `SSH: ${host.ssh}`,
          host.checked_at && ["Checked ", when(host.checked_at)],
        ],
        problems,
        actions: [
          button("circle-check", "Check", () => check(app, host, false), { disabled: !host.connected }),
          button("container", "Check with Docker", () => check(app, host, true), { disabled: !host.connected }),
          button("gauge", "Limits", () => limits(app, host)),
          button("box", "Images", () => images(app, host)),
          button("square-terminal", "SSH", () => ssh(app, host)),
          button("trash", "Remove", remove),
        ],
      }),
    ),
    section("Volumes", undefined, button("plus", "New volume", () => addVolume(app, host))),
    volumes.length ? list(volumes.map((volume) => volumeItem(app, volume))) : empty("No volumes."),
  );
}

export default {
  id: "hosts",
  title: "Hosts",
  lists: ["hosts", "volumes"],
  render: (app) => [
    header(
      "Hosts",
      "The machines that run the codespaces with loom-host.",
      button("plus", "Add host", () => addHost(app), { kind: "primary" }),
    ),
    ...(app.data.hosts.length
      ? app.data.hosts.map((host) => hostSection(app, host))
      : [empty("No hosts. Add a host to run codespaces.")]),
  ],
};
