import { badge, button, confirm, empty, h, header, toast } from "./ui.js";

let file = null;
let draft = null;
let failure = null;
let problem = null;

const changed = () => draft !== null && draft !== file.text;

async function load(app) {
  try {
    file = await app.call("get_oracle_config");
    failure = null;
  } catch (error) {
    failure = error.message;
  }
  if (app.page === page) app.render();
}

async function save(app) {
  problem = null;
  try {
    file = await app.call("set_oracle_config", { text: draft, base: file.revision });
    draft = null;
    toast(file.restart_needed ? "Saved oracle.yaml. Restart the oracle to use it." : "Saved oracle.yaml.");
  } catch (error) {
    problem = error.message;
  }
  app.render();
}

async function restart(app) {
  const text = "The clients, the hosts, and the agents lose their connection for some seconds, and then connect again.";
  if (!(await confirm("Restart the oracle?", text, "Restart", "rotate-cw"))) return;
  await app.call("restart_oracle");
  toast("The oracle restarts.");
}

function editor(app) {
  const area = h("textarea", {
    id: "oracle-yaml",
    class: "code",
    rows: 28,
    spellcheck: "false",
    readOnly: !file.writable,
    "aria-label": "oracle.yaml",
    value: draft ?? file.text,
    input: () => {
      const before = changed();
      draft = area.value;
      if (before !== changed()) app.render();
    },
  });
  return area;
}

const page = {
  id: "server",
  title: "Server",
  enter: load,
  render(app) {
    if (!file) return [header("Server", "The configuration file of the oracle."), empty(failure ?? "Loading")];
    return [
      header(
        "Server",
        h("span", {}, "The configuration file of the oracle: ", h("code", {}, file.path)),
        file.restart_needed && badge("Restart needed", "warn", "The running oracle uses an older configuration."),
        button("rotate-cw", "Restart", () => restart(app)),
        changed() &&
          button("undo-2", "Discard", () => {
            draft = null;
            problem = null;
            return load(app);
          }),
        button("save", "Save", () => save(app), { kind: "primary", disabled: !changed() }),
      ),
      !file.writable &&
        h("p", { class: "banner" }, "The oracle cannot write this file. Change it on the oracle machine."),
      file.error && h("p", { class: "problem code" }, `The file has an error: ${file.error}`),
      problem && h("p", { class: "problem code", role: "alert" }, problem),
      editor(app),
    ].filter(Boolean);
  },
};

export default page;
