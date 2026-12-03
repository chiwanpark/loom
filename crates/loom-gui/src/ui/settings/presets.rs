use gpui::{
    AnyElement, App, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement,
    SharedString, Styled, Window, div, prelude::FluentBuilder,
};
use gpui_component::button::ButtonVariants;
use gpui_component::checkbox::Checkbox;
use gpui_component::{Disableable, Selectable, h_flex, v_flex};
use loom_client::oracle_proto::{PresetDetail, valid_name};
use loom_client::{ImportedSkill, import_local_preset};
use loom_config::AgentConfig;
use loom_view_model::settings::{age, copy_name};

use super::agent_form::AgentForm;
use super::editor::TextFile;
use super::form::{self, Field};
use super::{SettingsView, card, danger, detail, empty, header, now_unix, small_button, warning};
use crate::ui::notify;

pub(super) const AGENT_YAML: &str = "agent.yaml";
const AGENTS_MD: &str = "AGENTS.md";

pub struct PresetDraft {
    pub name: String,
    pub new: bool,
    pub files: Vec<TextFile>,
    pub skills: Vec<String>,
    pub saved_skills: Vec<String>,
    pub new_skills: Vec<ImportedSkill>,
    pub selected: usize,
    pub notice: Option<String>,
    pub form: Entity<AgentForm>,
    pub yaml_view: bool,
}

impl PresetDraft {
    pub fn is_dirty(&self, cx: &App) -> bool {
        self.new || self.skills != self.saved_skills || self.files.iter().any(|f| f.is_dirty(cx))
    }

    pub(super) fn text_of(&self, path: &str, cx: &App) -> String {
        self.files
            .iter()
            .find(|f| f.path == path)
            .map(|f| f.text(cx))
            .unwrap_or_default()
    }
}

struct DraftSource {
    name: String,
    new: bool,
    yaml: String,
    agents_md: String,
    skills: Vec<String>,
    new_skills: Vec<ImportedSkill>,
    notice: Option<String>,
}

impl SettingsView {
    fn open_draft(&mut self, source: DraftSource, window: &mut Window, cx: &mut Context<Self>) {
        let DraftSource {
            name,
            new,
            yaml,
            agents_md,
            skills,
            new_skills,
            notice,
        } = source;
        let saved = |text: &str| if new { String::new() } else { text.to_owned() };
        let mut texts = vec![
            TextFile::new(AGENT_YAML, &yaml, window, cx),
            TextFile::new(AGENTS_MD, &agents_md, window, cx),
        ];
        for file in &mut texts {
            file.saved = saved(&file.saved);
        }
        let (link, yaml) = (self.link.clone(), texts[0].editor.clone());
        let saved_name = (!new).then(|| name.clone());
        let form = cx.new(|cx| AgentForm::new(link, yaml, saved_name, window, cx));
        self.preset = Some(PresetDraft {
            name,
            new,
            files: texts,
            saved_skills: if new { Vec::new() } else { skills.clone() },
            skills,
            new_skills,
            selected: 0,
            notice,
            form,
            yaml_view: false,
        });
        cx.notify();
    }

    pub(super) fn show_agent_yaml(
        &mut self,
        yaml: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = &mut self.preset else {
            return;
        };
        draft.yaml_view = yaml;
        if !yaml {
            let form = draft.form.clone();
            form.update(cx, |form, cx| form.reload(window, cx));
        }
        cx.notify();
    }

    fn with_draft_closed(
        &mut self,
        run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.preset.as_ref().is_some_and(|p| p.is_dirty(cx)) {
            self.confirm_then(
                "Discard your changes?".to_owned(),
                "The changes to the open preset are not saved.".to_owned(),
                "Discard",
                move |this, window, cx| {
                    this.preset = None;
                    run(this, window, cx);
                },
                window,
                cx,
            );
        } else {
            self.preset = None;
            run(self, window, cx);
        }
    }

    fn edit_preset(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.with_draft_closed(
            move |this, window, cx| {
                let preset = name.clone();
                let task = this.call(
                    cx,
                    move |client| async move { client.preset(&preset).await },
                );
                this.act(
                    Some(format!("preset:{name}")),
                    task,
                    |this, detail: PresetDetail, window, cx| {
                        let p = detail.preset;
                        this.open_draft(
                            DraftSource {
                                name: p.name,
                                new: false,
                                yaml: p.yaml,
                                agents_md: p.agents_md,
                                skills: p.skills,
                                new_skills: Vec::new(),
                                notice: None,
                            },
                            window,
                            cx,
                        );
                    },
                    window,
                    cx,
                );
            },
            window,
            cx,
        );
    }

    fn taken_names(&self, cx: &App) -> Vec<String> {
        self.link
            .read(cx)
            .presets
            .iter()
            .map(|p| p.name.clone())
            .collect()
    }

    fn ask_name(
        &mut self,
        title: &str,
        description: Option<String>,
        suggested: String,
        then: impl Fn(&mut Self, String, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let this = cx.entity().downgrade();
        let taken = self.taken_names(cx);
        let then = std::rc::Rc::new(then);
        form::open(
            title.to_owned(),
            description,
            vec![Field::text("Name").value(suggested).placeholder("work")],
            "Continue",
            move |values, done, window, cx| {
                let name = values.text(0);
                if !valid_name(&name) {
                    return done.fail("Use lowercase letters, digits, and dashes.", window, cx);
                }
                if taken.contains(&name) {
                    return done.fail(format!("A preset {name} is there already."), window, cx);
                }
                done.finish(Ok(()), window, cx);
                let then = then.clone();
                let _ = this.update(cx, |view, cx| then(view, name, window, cx));
            },
            window,
            cx,
        );
    }

    fn new_preset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_draft_closed(
            |this, window, cx| {
                this.ask_name(
                    "New preset",
                    None,
                    String::new(),
                    |this, name, window, cx| {
                        this.open_draft(
                            DraftSource {
                                name,
                                new: true,
                                yaml: String::new(),
                                agents_md: String::new(),
                                skills: Vec::new(),
                                new_skills: Vec::new(),
                                notice: None,
                            },
                            window,
                            cx,
                        )
                    },
                    window,
                    cx,
                )
            },
            window,
            cx,
        );
    }

    pub(super) fn import_preset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let imported = match import_local_preset(&self.dirs) {
            Ok(imported) => imported,
            Err(err) => return notify::error(window, cx, err),
        };
        let source = self.dirs.config_dir().display().to_string();
        let imported = std::rc::Rc::new(imported);
        self.with_draft_closed(
            move |this, window, cx| {
                let imported = imported.clone();
                let source = source.clone();
                this.ask_name(
                    "Import preset",
                    Some(format!(
                        "Loom reads agent.yaml, AGENTS.md, and the skills in {source}. You can look at the preset before you save it."
                    )),
                    String::from("local"),
                    move |this, name, window, cx| {
                        let known: Vec<String> = this
                            .link
                            .read(cx)
                            .config
                            .skills
                            .iter()
                            .map(|s| s.name.clone())
                            .collect();
                        let (existing, new_skills): (Vec<ImportedSkill>, Vec<ImportedSkill>) =
                            imported
                                .skills
                                .iter()
                                .cloned()
                                .partition(|skill| known.contains(&skill.name));
                        let mut notices = Vec::new();
                        if !imported.removed.is_empty() {
                            notices.push(format!(
                                "Loom removed the sections that a preset cannot set: {}.",
                                imported.removed.join(", ")
                            ));
                        }
                        if !existing.is_empty() {
                            notices.push(format!(
                                "The oracle has the skills {} already. The preset uses the skills of the oracle, not the local copies.",
                                existing.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", ")
                            ));
                        }
                        let mut skills: Vec<String> =
                            imported.skills.iter().map(|s| s.name.clone()).collect();
                        skills.sort();
                        skills.dedup();
                        this.open_draft(
                            DraftSource {
                                name,
                                new: true,
                                yaml: imported.yaml.clone(),
                                agents_md: imported.agents_md.clone(),
                                skills,
                                new_skills,
                                notice: (!notices.is_empty()).then(|| notices.join(" ")),
                            },
                            window,
                            cx,
                        )
                    },
                    window,
                    cx,
                )
            },
            window,
            cx,
        );
    }

    fn duplicate_preset(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let suggested = copy_name(&name, &self.taken_names(cx));
        self.ask_name(
            &format!("Duplicate {name}"),
            None,
            suggested,
            move |this, copy, window, cx| {
                let source = name.clone();
                let task = this.call(cx, move |client| async move {
                    let detail = client.preset(&source).await?;
                    let p = detail.preset;
                    client
                        .set_full_preset(&copy, &p.yaml, Some(&p.agents_md), Some(p.skills))
                        .await
                });
                this.act(
                    None,
                    task,
                    |_, preset, window, cx| {
                        notify::success(window, cx, format!("Made the preset {}.", preset.name))
                    },
                    window,
                    cx,
                );
            },
            window,
            cx,
        );
    }

    fn delete_preset(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_then(
            format!("Delete the preset {name}?"),
            "The oracle refuses this while an open codespace uses the preset.".to_owned(),
            "Delete",
            move |this, window, cx| {
                let preset = name.clone();
                let task = this.call(cx, move |client| async move {
                    client.delete_preset(&preset).await
                });
                let name = name.clone();
                this.act(
                    None,
                    task,
                    move |this, _, _, cx| {
                        if this.preset.as_ref().is_some_and(|p| p.name == name) {
                            this.preset = None;
                            cx.notify();
                        }
                    },
                    window,
                    cx,
                );
            },
            window,
            cx,
        );
    }

    pub(super) fn save_preset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &self.preset else {
            return;
        };
        let name = draft.name.clone();
        let yaml = draft.text_of(AGENT_YAML, cx);
        let agents_md = draft.text_of(AGENTS_MD, cx);
        let skills = draft.skills.clone();
        let new_skills: Vec<ImportedSkill> = draft
            .new_skills
            .iter()
            .filter(|skill| skills.contains(&skill.name))
            .cloned()
            .collect();
        let supported = self.link.read(cx).config.skills_supported;
        let preset = name.clone();
        let task = self.call(cx, move |client| async move {
            for skill in new_skills {
                if client.skill(&skill.name).await.is_err() {
                    client.set_skill(&skill.name, skill.files).await?;
                }
            }
            client
                .set_full_preset(
                    &preset,
                    &yaml,
                    Some(&agents_md),
                    supported.then_some(skills),
                )
                .await
        });
        self.act(
            Some(format!("save-preset:{name}")),
            task,
            |this, preset, window, cx| {
                if let Some(draft) = &mut this.preset
                    && draft.name == preset.name
                {
                    draft.new = false;
                    draft.new_skills.clear();
                    draft.notice = None;
                    draft.saved_skills = draft.skills.clone();
                    for file in &mut draft.files {
                        file.mark_saved(cx);
                    }
                    let (form, name) = (draft.form.clone(), preset.name.clone());
                    form.update(cx, |form, cx| form.load_models(Some(name), cx));
                }
                notify::success(window, cx, format!("Saved the preset {}.", preset.name));
            },
            window,
            cx,
        );
    }

    fn close_preset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_draft_closed(|_, _, cx| cx.notify(), window, cx);
    }

    pub(super) fn toggle_preset_skill(&mut self, skill: &str, on: bool, cx: &mut Context<Self>) {
        let Some(draft) = &mut self.preset else {
            return;
        };
        draft.skills.retain(|s| s != skill);
        if on {
            draft.skills.push(skill.to_owned());
            draft.skills.sort();
        }
        cx.notify();
    }

    fn render_preset_skills(&self, draft: &PresetDraft, cx: &Context<Self>) -> AnyElement {
        let link = self.link.read(cx);
        if !link.config.skills_supported {
            return warning(
                "This oracle keeps skills in each preset. Update the oracle to select skills here.",
                cx,
            )
            .into_any_element();
        }
        let mut entries: Vec<(String, String, bool)> = link
            .config
            .skills
            .iter()
            .map(|s| (s.name.clone(), s.description.clone(), false))
            .collect();
        for skill in &draft.new_skills {
            if !entries.iter().any(|(name, _, _)| name == &skill.name) {
                entries.push((skill.name.clone(), String::new(), true));
            }
        }
        for name in &draft.skills {
            if !entries.iter().any(|(known, _, _)| known == name) {
                entries.push((
                    name.clone(),
                    "The oracle does not have this skill.".into(),
                    false,
                ));
            }
        }
        entries.sort();
        let mut list = v_flex()
            .gap_1()
            .debug_selector(|| "settings-preset-skills".into())
            .child(div().text_sm().child("Skills"));
        if entries.is_empty() {
            list = list.child(detail(
                "The oracle has no skills. Add skills on the Skills page, and then select them here.",
                cx,
            ));
        }
        for (ix, (name, description, new)) in entries.into_iter().enumerate() {
            let checked = draft.skills.contains(&name);
            let skill = name.clone();
            let label = if new {
                format!("{name} (new: saved with the preset)")
            } else {
                name
            };
            list = list.child(
                h_flex()
                    .gap_2()
                    .items_start()
                    .child(
                        Checkbox::new(SharedString::from(format!("preset-skill-{ix}")))
                            .label(label)
                            .checked(checked)
                            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                this.toggle_preset_skill(&skill, *checked, cx)
                            })),
                    )
                    .when(!description.is_empty(), |el| {
                        el.child(div().flex_1().min_w_0().child(detail(description, cx)))
                    }),
            );
        }
        list.into_any_element()
    }

    fn render_draft(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let draft = self.preset.as_ref()?;
        let link = self.link.read(cx);
        let saving = self.is_busy(&format!("save-preset:{}", draft.name));
        let dirty = draft.is_dirty(cx);
        let mut tabs = h_flex().gap_1().flex_wrap();
        for (ix, file) in draft.files.iter().enumerate() {
            let label = if file.is_dirty(cx) {
                format!("{} •", file.path)
            } else {
                file.path.clone()
            };
            tabs = tabs.child(
                small_button(SharedString::from(format!("preset-file-{ix}")), label)
                    .selected(ix == draft.selected)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(draft) = &mut this.preset {
                            draft.selected = ix;
                        }
                        cx.notify();
                    })),
            );
        }
        let names = |items: Vec<String>| {
            if items.is_empty() {
                "none".to_owned()
            } else {
                items.join(", ")
            }
        };
        let hint = format!(
            "Model accounts: {}. Git credentials: {}. Secrets: {}.",
            names(
                link.config
                    .accounts
                    .iter()
                    .map(|a| format!("{} ({})", a.name, a.provider))
                    .collect()
            ),
            names(
                link.config
                    .credentials
                    .iter()
                    .map(|c| c.name.clone())
                    .collect()
            ),
            names(link.config.secrets.iter().map(|s| s.name.clone()).collect()),
        );
        let agent_yaml = draft.selected == 0;
        let form_view = agent_yaml && !draft.yaml_view;
        let modes = agent_yaml.then(|| {
            h_flex()
                .gap_1()
                .child(
                    small_button("preset-agent-form", "Form")
                        .selected(!draft.yaml_view)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.show_agent_yaml(false, window, cx)
                        })),
                )
                .child(
                    small_button("preset-agent-yaml", "YAML")
                        .selected(draft.yaml_view)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.show_agent_yaml(true, window, cx)
                        })),
                )
        });
        let editor = if form_view {
            Some(draft.form.clone().into_any_element())
        } else {
            draft
                .files
                .get(draft.selected)
                .map(|f| f.render(420.).into_any_element())
        };
        let problem = agent_yaml
            .then(|| {
                let text = draft.text_of(AGENT_YAML, cx);
                AgentConfig::parse_preset(&text, AGENT_YAML, &self.dirs)
                    .and_then(|_| AgentConfig::check_new_preset(&text, AGENT_YAML))
                    .err()
            })
            .flatten()
            .map(|error| danger(error.to_string(), cx));
        Some(
            card(cx)
                .debug_selector(|| "settings-preset-editor".into())
                .child(
                    h_flex()
                        .gap_2()
                        .child(div().flex_1().text_sm().child(if draft.new {
                            format!("New preset {}", draft.name)
                        } else {
                            format!("Preset {}", draft.name)
                        }))
                        .child(
                            small_button("preset-save", "Save")
                                .primary()
                                .loading(saving)
                                .disabled(!dirty || saving)
                                .on_click(cx.listener(|this, _, window, cx| this.save_preset(window, cx))),
                        )
                        .child(
                            small_button("preset-close", "Close")
                                .on_click(cx.listener(|this, _, window, cx| this.close_preset(window, cx))),
                        ),
                )
                .when_some(draft.notice.clone(), |el, notice| el.child(warning(notice, cx)))
                .child(tabs)
                .children(modes)
                .children(editor)
                .children(problem)
                .child(self.render_preset_skills(draft, cx))
                .when(!form_view, |el| {
                    el.child(detail(
                        "agent.yaml can name the oracle's model accounts in llm.accounts, Git credentials in git.credentials, and secrets in environment.secrets. The oracle checks the preset when you save it.",
                        cx,
                    ))
                    .child(detail(hint, cx))
                })
                .into_any_element(),
        )
    }

    pub(super) fn render_presets(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let now = now_unix();
        let presets = self.link.read(cx).presets.clone();
        let import = small_button("import-preset", "Import from this computer…")
            .on_click(cx.listener(|this, _, window, cx| this.import_preset(window, cx)))
            .into_any_element();
        let add = small_button("new-preset", "New preset…")
            .on_click(cx.listener(|this, _, window, cx| this.new_preset(window, cx)))
            .into_any_element();
        let mut page = v_flex().gap_2().child(header(
            "Presets",
            "Agent configurations for codespaces: an agent.yaml file, an AGENTS.md file, and skills. You select a preset when you make a codespace.",
            vec![import, add],
            cx,
        ));
        if let Some(draft) = self.render_draft(cx) {
            page = page.child(draft);
        }
        if presets.is_empty() {
            page = page.child(empty(
                "No presets. Codespaces use the default configuration.",
                cx,
            ));
        }
        for (ix, preset) in presets.iter().enumerate() {
            let mut facts = Vec::new();
            if !preset.model_accounts.is_empty() {
                facts.push(format!(
                    "accounts {}",
                    preset
                        .model_accounts
                        .iter()
                        .map(|(p, a)| format!("{p}: {a}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            if !preset.git_credentials.is_empty() {
                facts.push(format!("credentials {}", preset.git_credentials.join(", ")));
            }
            if !preset.secrets.is_empty() {
                facts.push(format!("{} secrets", preset.secrets.len()));
            }
            if !preset.skills.is_empty() {
                facts.push(format!("skills {}", preset.skills.join(", ")));
            }
            facts.push(format!("changed {}", age(now, preset.updated_at)));
            let loading = self.is_busy(&format!("preset:{}", preset.name));
            let (edit, duplicate, delete) = (
                preset.name.clone(),
                preset.name.clone(),
                preset.name.clone(),
            );
            page = page.child(
                card(cx)
                    .debug_selector(move || format!("settings-preset-{ix}"))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().flex_1().text_sm().child(preset.name.clone()))
                            .child(
                                small_button(
                                    SharedString::from(format!("edit-preset-{ix}")),
                                    "Edit",
                                )
                                .loading(loading)
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.edit_preset(edit.clone(), window, cx)
                                    },
                                )),
                            )
                            .child(
                                small_button(
                                    SharedString::from(format!("duplicate-preset-{ix}")),
                                    "Duplicate…",
                                )
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.duplicate_preset(duplicate.clone(), window, cx)
                                    },
                                )),
                            )
                            .child(
                                small_button(
                                    SharedString::from(format!("delete-preset-{ix}")),
                                    "Delete…",
                                )
                                .danger()
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.delete_preset(delete.clone(), window, cx)
                                    },
                                )),
                            ),
                    )
                    .child(detail(facts.join(" · "), cx)),
            );
        }
        page.into_any_element()
    }
}
