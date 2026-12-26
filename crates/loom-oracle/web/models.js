import { icon } from "./icons.js";
import {
  badge, button, confirm, copy, empty, h, header, item, list, openDialog, openForm, submitButton, toast, when,
} from "./ui.js";

const ANTIGRAVITY = "antigravity";
const DEVICE_CODE = ["github-copilot", "openai-codex"];
const METHODS = [
  ["browser:anthropic", "Anthropic: sign in"],
  ["browser:openai", "OpenAI: sign in"],
  ["browser:openai-codex", "OpenAI Codex: sign in"],
  ["device:openai-codex", "OpenAI Codex: sign in with a device code"],
  ["device:github-copilot", "GitHub Copilot: sign in with a device code"],
  ["key", "API key"],
  [ANTIGRAVITY, "Antigravity: credential of agy"],
];
const AGY_HELP =
  "Sign in with agy login, then paste its sign-in file from ~/.gemini/antigravity-cli/: antigravity-oauth-token-unified, or antigravity-oauth-token.";

const isLocal = (url) => /^http:\/\/(127\.0\.0\.1|localhost|\[::1\])[:/]/.test(url);

function finished(app, dialog, account) {
  dialog.done = true;
  dialog.close();
  toast(`Signed in the model account ${account}.`);
  app.refresh("accounts");
}

function signInDialog(app, login, content) {
  const watch = (event) => {
    if (event.type !== "model_login_finished" || event.login !== login.login || dialog.done) return;
    if (event.account) finished(app, dialog, event.account.name);
    else {
      dialog.done = true;
      dialog.close();
      toast(`The sign-in failed: ${event.error ?? "no reason"}`, "bad");
    }
  };
  const dialog = openDialog({
    title: `Sign in ${login.account} (${login.provider})`,
    content: content(() => dialog),
    closed() {
      app.onEvent.delete(watch);
      if (!dialog.done) app.call("cancel_model_login", { login: login.login }).catch(() => {});
    },
  });
  app.onEvent.add(watch);
}

const external = (url, text) =>
  h(
    "a",
    { class: "button primary", href: url, target: "_blank", rel: "noopener noreferrer" },
    icon("external-link"),
    text,
  );

function pasteDialog(app, login) {
  const { url, redirect_uri: redirect } = login.prompt;
  const hint = isLocal(redirect)
    ? `After you sign in, the browser goes to a page on ${new URL(redirect).host} that does not load. This is correct. Copy the full address of that page, and paste it here.`
    : "After you sign in, the page shows a code. Copy the code, and paste it here.";
  signInDialog(app, login, (dialog) => {
    const input = h("input", { id: "login-code", autocomplete: "off", spellcheck: "false", required: true });
    const problem = h("p", { class: "problem", role: "alert" });
    problem.hidden = true;
    const finish = submitButton("check", "Finish");
    const submit = async (event) => {
      event.preventDefault();
      const text = input.value.trim();
      const answer = /^https?:\/\//.test(text) ? { type: "redirect", url: text } : { type: "code", code: text };
      finish.disabled = true;
      problem.hidden = true;
      try {
        const { account } = await app.call("complete_model_login", { login: login.login, input: answer });
        if (!dialog().done) finished(app, dialog(), account.name);
      } catch (error) {
        problem.textContent = `${error.message}. Close this dialog, and start the sign-in again.`;
        problem.hidden = false;
      } finally {
        finish.disabled = false;
      }
    };
    return h(
      "form",
      { submit },
      h(
        "ol",
        { class: "steps" },
        h("li", {}, h("p", {}, "Open the sign-in page of the provider."), external(url, "Open the sign-in page")),
        h(
          "li",
          {},
          h("p", {}, hint),
          h("div", { class: "field" }, h("label", { for: "login-code" }, "Code or address"), input),
        ),
      ),
      problem,
      h("footer", {}, button("x", "Cancel", () => dialog().close()), finish),
    );
  });
}

function codeDialog(app, login) {
  const { user_code: code, verification_uri: url, expires_in_secs: seconds } = login.prompt;
  signInDialog(app, login, (dialog) => [
    h("p", {}, `Open the page of the provider, and enter this code. It expires in ${Math.round(seconds / 60)} minutes.`),
    h("p", { class: "user-code" }, code),
    h("p", { class: "waiting", role: "status" }, "Waiting for the provider"),
    h(
      "footer",
      {},
      button("x", "Cancel", () => dialog().close()),
      button("copy", "Copy code", () => copy(code)),
      external(url, "Open the page"),
    ),
  ]);
}

async function signIn(app, account, provider, device) {
  const method = { type: device ? "device_code" : "browser" };
  const login = await app.call("start_model_login", { account, provider, method });
  if (login.prompt.type === "open_url") pasteDialog(app, login);
  else if (login.prompt.type === "device_code") codeDialog(app, login);
  else throw new Error("The oracle sent a sign-in step that this page does not know. Load the page again.");
}

function setKey(app, account, provider, key) {
  return app.call("set_model_api_key", { account, provider, api_key: key });
}

function add(app) {
  openForm({
    title: "Add a model account",
    text: "The oracle keeps the credentials encrypted and refreshes the tokens. The codespaces get short-lived tokens. Only the credential of agy goes to the codespaces as it is.",
    fields: [
      { name: "name", label: "Name", placeholder: "work", required: true, help: "Presets select the account by this name." },
      { name: "method", label: "Method", kind: "select", options: METHODS },
      {
        name: "provider",
        label: "Provider",
        placeholder: "openrouter",
        required: true,
        help: "For example openai, opencode-go, or a provider from llm.providers of a preset.",
        when: ({ method }) => method === "key",
      },
      { name: "key", label: "API key", kind: "password", required: true, when: ({ method }) => method === "key" },
      {
        name: "credential",
        label: "Credential",
        kind: "code",
        required: true,
        help: AGY_HELP,
        when: ({ method }) => method === ANTIGRAVITY,
      },
    ],
    action: "Continue",
    symbol: "arrow-right",
    async submit({ name, method, provider, key, credential }) {
      if (method === "key" || method === ANTIGRAVITY) {
        await (method === "key" ? setKey(app, name, provider, key) : setKey(app, name, ANTIGRAVITY, credential));
        app.refresh("accounts");
        return `Saved the model account ${name}.`;
      }
      const [how, id] = method.split(":");
      await signIn(app, name, id, how === "device");
    },
  });
}

function replaceKey(app, account) {
  const agy = account.provider === ANTIGRAVITY;
  openForm({
    title: `Replace the ${agy ? "credential" : "API key"} of ${account.name}`,
    fields: [
      agy
        ? { name: "key", label: "Credential", kind: "code", required: true, help: AGY_HELP }
        : { name: "key", label: "API key", kind: "password", required: true },
    ],
    async submit({ key }) {
      await setKey(app, account.name, account.provider, key);
      app.refresh("accounts");
      return `Saved the model account ${account.name}.`;
    },
  });
}

function accountItem(app, account) {
  const signedIn = account.kind === "sign_in";
  const renew = signedIn
    ? button("log-in", "Sign in again", () =>
        signIn(app, account.name, account.provider, DEVICE_CODE.includes(account.provider)),
      )
    : button(
        "key-round",
        account.provider === ANTIGRAVITY ? "Replace credential" : "Replace key",
        () => replaceKey(app, account),
      );
  return item({
    title: account.name,
    badges: [badge(account.provider), account.error && badge("Sign in again", "bad")],
    details: [
      signedIn || account.provider === ANTIGRAVITY ? "Sign-in" : "API key",
      account.email ?? account.organization,
      account.presets?.length ? `Presets: ${account.presets.join(", ")}` : "No preset uses it",
      ["Changed ", when(account.updated_at)],
    ],
    problems: [account.error].filter(Boolean),
    actions: [
      renew,
      button("trash", "Delete", async () => {
        const text = "The oracle refuses this while a preset uses the account.";
        if (!(await confirm(`Delete the model account ${account.name}?`, text))) return;
        await app.call("delete_model_account", { name: account.name });
        toast(`Deleted the model account ${account.name}.`);
        app.refresh("accounts");
      }),
    ],
  });
}

export default {
  id: "models",
  title: "Model accounts",
  lists: ["accounts"],
  render: (app) => [
    header(
      "Model accounts",
      "The sign-ins and API keys of the model providers. A preset selects the account of each provider.",
      button("plus", "Add account", () => add(app), { kind: "primary" }),
    ),
    app.data.accounts.length
      ? list(app.data.accounts.map((account) => accountItem(app, account)))
      : empty("No model accounts. Add one to give the agents a model."),
  ],
};
