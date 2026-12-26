import { badge, button, confirm, dot, empty, h, header, item, list, openForm, section, showLink, toast, when } from "./ui.js";

async function addDevice(app) {
  const { link } = await app.call("create_device_pairing");
  app.refresh("pairings");
  showLink(
    "Add a device",
    "Paste this link in the desktop client or the Android app of the new device. It works once, for 10 minutes. The new device can change all settings.",
    link,
  );
}

async function addBrowser(app) {
  const { link } = await app.call("create_device_pairing");
  app.refresh("pairings");
  const page = new URL("./", document.baseURI);
  page.hash = "";
  showLink(
    "Add a browser",
    "Open this link in the other browser. It works once, for 10 minutes. The new browser can change all settings.",
    `${page.href.replace(/#$/, "")}#${link.replace("#", "%23")}`,
  );
}

function deviceItem(app, device) {
  const me = device.id === app.hello.peer.id;
  return item({
    lead: dot(device.connected, device.connected ? "Connected" : "Not connected"),
    title: device.label,
    badges: [device.browser && badge("Browser"), me && badge("This browser", "good")],
    details: [
      ["Added ", when(device.added_at)],
      !device.connected && ["Last seen ", when(device.last_seen)],
      device.push && "Gets notifications",
    ],
    actions: [
      button("text-cursor-input", "Rename", () =>
        openForm({
          title: `Rename ${device.label}`,
          fields: [{ name: "label", label: "Name", value: device.label, required: true }],
          async submit({ label }) {
            await app.call("rename_device", { id: device.id, label });
            app.refresh("devices");
          },
        }),
      ),
      !me &&
        button("ban", "Revoke", async () => {
          const text = "The device cannot connect to the oracle or to its codespaces again. To use it again, pair it again.";
          if (!(await confirm(`Revoke ${device.label}?`, text, "Revoke", "ban"))) return;
          await app.call("revoke_device", { id: device.id });
          toast(`Revoked ${device.label}.`);
          app.refresh("devices");
        }),
    ],
  });
}

function pairingItem(app, pairing) {
  return item({
    title: pairing.role === "host" ? "Link for a host" : "Link for a device",
    details: [["Made ", when(pairing.created_at)], ["Expires ", when(pairing.expires_at)]],
    actions: [
      button("x", "Cancel link", async () => {
        await app.call("cancel_pairing", { id: pairing.id });
        app.refresh("pairings");
      }),
    ],
  });
}

export default {
  id: "devices",
  title: "Devices",
  lists: ["devices", "pairings"],
  render(app) {
    const pairings = app.data.pairings.filter(({ role }) => role !== "codespace");
    return [
      header(
        "Devices",
        "The clients and the browsers that can use this oracle. Each of them can change all settings.",
        button("plus", "Add browser", () => addBrowser(app)),
        button("plus", "Add device", () => addDevice(app), { kind: "primary" }),
      ),
      list(app.data.devices.map((device) => deviceItem(app, device))),
      h(
        "section",
        {},
        section("Open links", "Pairing links that are not used yet."),
        pairings.length ? list(pairings.map((pairing) => pairingItem(app, pairing))) : empty("No open links."),
      ),
    ];
  },
};
