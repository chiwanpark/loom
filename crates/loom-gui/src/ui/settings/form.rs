use std::future::Future;
use std::rc::Rc;

use gpui::{
    App, AppContext, AsyncWindowContext, ClickEvent, Context, Entity, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, Styled, Subscription, WeakEntity, Window,
    div, prelude::FluentBuilder, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{
    Editor, EditorState, Input, InputEvent, InputState, Textarea, TextareaState,
};
use gpui_component::menu::{DropdownMenu, PopupMenuItem};
use gpui_component::select::{SearchableVec, Select, SelectItem, SelectState};
use gpui_component::{ActiveTheme, Disableable, IndexPath, Sizable, WindowExt, h_flex, v_flex};
use gpui_kit_assets::IconName;
use loom_view_model::tool_details::language;

use crate::ui::number::{NumberSpec, number_input, number_state};

pub enum Kind {
    Text,
    Secret,
    Lines(usize),
    Choice(Vec<String>),
    Check,
    Code { path: String, height: f32 },
    Number(NumberSpec),
    Search(Vec<(String, String)>),
    Ordered(Vec<String>),
}

#[derive(Clone)]
pub struct Choice {
    value: String,
    label: SharedString,
}

impl SelectItem for Choice {
    type Value = String;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &String {
        &self.value
    }
}

type ChoiceState = Entity<SelectState<SearchableVec<Choice>>>;

pub struct Field {
    label: SharedString,
    placeholder: SharedString,
    help: Option<SharedString>,
    half: bool,
    unit: Option<&'static str>,
    value: String,
    kind: Kind,
}

impl Field {
    fn new(label: impl Into<SharedString>, kind: Kind) -> Self {
        Self {
            label: label.into(),
            placeholder: SharedString::default(),
            help: None,
            half: false,
            unit: None,
            value: String::new(),
            kind,
        }
    }

    pub fn text(label: impl Into<SharedString>) -> Self {
        Self::new(label, Kind::Text)
    }

    pub fn secret(label: impl Into<SharedString>) -> Self {
        Self::new(label, Kind::Secret)
    }

    pub fn lines(label: impl Into<SharedString>, rows: usize) -> Self {
        Self::new(label, Kind::Lines(rows))
    }

    pub fn choice(label: impl Into<SharedString>, options: Vec<String>) -> Self {
        let value = options.first().cloned().unwrap_or_default();
        Self::new(label, Kind::Choice(options)).value(value)
    }

    pub fn search(label: impl Into<SharedString>, options: Vec<(String, String)>) -> Self {
        let value = options.first().map(|(v, _)| v.clone()).unwrap_or_default();
        Self::new(label, Kind::Search(options)).value(value)
    }

    pub fn number(label: impl Into<SharedString>, spec: NumberSpec) -> Self {
        Self::new(label, Kind::Number(spec))
    }

    pub fn ordered(label: impl Into<SharedString>, options: Vec<String>) -> Self {
        Self::new(label, Kind::Ordered(options))
    }

    pub fn check(label: impl Into<SharedString>, checked: bool) -> Self {
        Self::new(label, Kind::Check).value(if checked { "true" } else { "" })
    }

    pub fn code(label: impl Into<SharedString>, path: impl Into<String>, height: f32) -> Self {
        Self::new(
            label,
            Kind::Code {
                path: path.into(),
                height,
            },
        )
    }

    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub fn help(mut self, help: impl Into<SharedString>) -> Self {
        self.help = Some(help.into());
        self
    }

    pub fn half(mut self) -> Self {
        self.half = true;
        self
    }

    pub fn unit(mut self, unit: &'static str) -> Self {
        self.unit = Some(unit);
        self
    }

    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = value.into();
        self
    }
}

pub struct Values(Vec<String>);

impl Values {
    pub fn text(&self, ix: usize) -> String {
        self.0
            .get(ix)
            .map(|v| v.trim().to_owned())
            .unwrap_or_default()
    }

    pub fn optional(&self, ix: usize) -> Option<String> {
        Some(self.text(ix)).filter(|v| !v.is_empty())
    }

    pub fn raw(&self, ix: usize) -> String {
        self.0.get(ix).cloned().unwrap_or_default()
    }

    pub fn checked(&self, ix: usize) -> bool {
        self.0.get(ix).is_some_and(|v| v == "true")
    }

    pub fn lines(&self, ix: usize) -> Vec<String> {
        self.raw(ix)
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect()
    }
}

enum Control {
    Input(Entity<InputState>),
    Lines(Entity<TextareaState>),
    Choice(Vec<String>, String),
    Check(bool),
    Code(Entity<EditorState>, f32),
    Number(Entity<InputState>),
    Search(ChoiceState),
    Ordered(Vec<String>, Vec<String>),
}

pub type Submit = Rc<dyn Fn(Values, Done, &mut Window, &mut App)>;

pub struct FormView {
    description: Option<SharedString>,
    fields: Vec<(Field, Control)>,
    initial: Vec<String>,
    submit_label: SharedString,
    submit: Submit,
    busy: bool,
    error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

#[derive(Clone)]
pub struct Done(WeakEntity<FormView>);

impl Done {
    pub fn finish(self, result: Result<(), String>, window: &mut Window, cx: &mut App) {
        let _ = self.0.update(cx, |form, cx| {
            form.busy = false;
            match result {
                Ok(()) => window.close_dialog(cx),
                Err(error) => form.error = Some(error),
            }
            cx.notify();
        });
    }

    pub fn fail(self, error: impl Into<String>, window: &mut Window, cx: &mut App) {
        self.finish(Err(error.into()), window, cx);
    }

    pub fn wait<T: 'static>(
        self,
        task: impl Future<Output = Result<T, String>> + 'static,
        then: impl FnOnce(T, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        window
            .spawn(cx, async move |cx: &mut AsyncWindowContext| {
                let result = task.await;
                let _ = cx.update(|window, cx| match result {
                    Ok(value) => {
                        self.finish(Ok(()), window, cx);
                        then(value, window, cx);
                    }
                    Err(error) => self.finish(Err(error), window, cx),
                });
            })
            .detach();
    }
}

impl FormView {
    fn values(&self, cx: &App) -> Values {
        Values(
            self.fields
                .iter()
                .map(|(_, control)| match control {
                    Control::Input(input) => input.read(cx).value().to_string(),
                    Control::Lines(input) => input.read(cx).value().to_string(),
                    Control::Choice(_, value) => value.clone(),
                    Control::Check(checked) => if *checked { "true" } else { "" }.to_owned(),
                    Control::Code(editor, _) => editor.read(cx).value().to_string(),
                    Control::Number(input) => input.read(cx).value().to_string(),
                    Control::Search(select) => select
                        .read(cx)
                        .selected_value()
                        .cloned()
                        .unwrap_or_default(),
                    Control::Ordered(_, selected) => selected.join("\n"),
                })
                .collect(),
        )
    }

    fn is_changed(&self, cx: &App) -> bool {
        self.values(cx).0 != self.initial
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        let values = self.values(cx);
        let done = Done(cx.entity().downgrade());
        let submit = self.submit.clone();
        window.defer(cx, move |window, cx| submit(values, done, window, cx));
    }

    fn change_ordered(
        &mut self,
        ix: usize,
        change: impl FnOnce(&mut Vec<String>),
        cx: &mut Context<Self>,
    ) {
        if let Some((_, Control::Ordered(_, selected))) = self.fields.get_mut(ix) {
            change(selected);
        }
        cx.notify();
    }

    fn render_control(&self, ix: usize, cx: &mut Context<Self>) -> gpui::AnyElement {
        let (field, control) = &self.fields[ix];
        match control {
            Control::Input(input) => Input::new(input).into_any_element(),
            Control::Lines(input) => Textarea::new(input).into_any_element(),
            Control::Number(input) => number_input(input, field.unit, cx).into_any_element(),
            Control::Search(select) => Select::new(select)
                .id(SharedString::from(format!("form-search-{ix}")))
                .into_any_element(),
            Control::Ordered(options, selected) => self.render_ordered(ix, options, selected, cx),
            Control::Code(editor, height) => div()
                .h(px(*height))
                .child(Editor::new(editor).h_full().small())
                .into_any_element(),
            Control::Choice(options, value) => {
                let options = options.clone();
                let current = value.clone();
                let this = cx.entity().downgrade();
                Button::new(SharedString::from(format!("form-choice-{ix}")))
                    .outline()
                    .small()
                    .label(if current.is_empty() {
                        "None".to_owned()
                    } else {
                        current.clone()
                    })
                    .dropdown_menu(move |menu, _, _| {
                        let mut menu = menu.scrollable(true);
                        for option in &options {
                            let this = this.clone();
                            let picked = option.clone();
                            menu = menu.item(
                                PopupMenuItem::new(if option.is_empty() {
                                    "None".to_owned()
                                } else {
                                    option.clone()
                                })
                                .checked(*option == current)
                                .on_click(
                                    move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                                        let _ = this.update(cx, |form, cx| {
                                            if let Some((_, Control::Choice(_, value))) =
                                                form.fields.get_mut(ix)
                                            {
                                                *value = picked.clone();
                                            }
                                            cx.notify();
                                        });
                                    },
                                ),
                            );
                        }
                        menu
                    })
                    .into_any_element()
            }
            Control::Check(checked) => {
                Checkbox::new(SharedString::from(format!("form-check-{ix}")))
                    .label(field.label.clone())
                    .checked(*checked)
                    .on_click(cx.listener(move |form, checked: &bool, _, cx| {
                        if let Some((_, Control::Check(value))) = form.fields.get_mut(ix) {
                            *value = *checked;
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            }
        }
    }

    fn render_ordered(
        &self,
        ix: usize,
        options: &[String],
        selected: &[String],
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let theme = cx.theme().clone();
        let last = selected.len().saturating_sub(1);
        let mut list = v_flex().gap_1();
        if selected.is_empty() {
            list = list.child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("None selected."),
            );
        }
        for (pos, name) in selected.iter().enumerate() {
            let unknown = !options.contains(name);
            let button = |action: &str, icon: IconName| {
                let id = format!("form-ordered-{ix}-{action}-{pos}");
                Button::new(SharedString::from(id.clone()))
                    .debug_selector(move || id.clone())
                    .ghost()
                    .xsmall()
                    .icon(icon)
            };
            list = list.child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .debug_selector(move || format!("form-ordered-{ix}-{pos}"))
                    .child(
                        div()
                            .w_6()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(format!("{}.", pos + 1)),
                    )
                    .child(div().flex_1().min_w_0().text_sm().child(name.clone()))
                    .when(unknown, |el| {
                        el.child(div().text_xs().text_color(theme.danger).child("not found"))
                    })
                    .child(button("up", IconName::ArrowUp).disabled(pos == 0).on_click(
                        cx.listener(move |form, _, _, cx| {
                            form.change_ordered(ix, |s| s.swap(pos - 1, pos), cx)
                        }),
                    ))
                    .child(
                        button("down", IconName::ArrowDown)
                            .disabled(pos == last)
                            .on_click(cx.listener(move |form, _, _, cx| {
                                form.change_ordered(ix, |s| s.swap(pos, pos + 1), cx)
                            })),
                    )
                    .child(button("remove", IconName::Close).on_click(cx.listener(
                        move |form, _, _, cx| {
                            form.change_ordered(
                                ix,
                                |s| {
                                    s.remove(pos);
                                },
                                cx,
                            )
                        },
                    ))),
            );
        }
        let rest: Vec<String> = options
            .iter()
            .filter(|o| !selected.contains(o))
            .cloned()
            .collect();
        let this = cx.entity().downgrade();
        let add = Button::new(SharedString::from(format!("form-ordered-{ix}-add")))
            .outline()
            .small()
            .icon(IconName::Plus)
            .label("Add")
            .disabled(rest.is_empty())
            .dropdown_menu(move |menu, _, _| {
                let mut menu = menu.scrollable(true);
                for option in &rest {
                    let this = this.clone();
                    let picked = option.clone();
                    menu = menu.item(PopupMenuItem::new(option.clone()).on_click(
                        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                            let picked = picked.clone();
                            let _ = this.update(cx, |form, cx| {
                                form.change_ordered(ix, |s| s.push(picked), cx)
                            });
                        },
                    ));
                }
                menu
            });
        list.child(h_flex().child(add)).into_any_element()
    }
}

impl Render for FormView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut body = v_flex()
            .gap_3()
            .when_some(self.description.clone(), |el, text| {
                el.child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .whitespace_normal()
                        .child(text),
                )
            });
        let mut row: Option<gpui::Div> = None;
        for ix in 0..self.fields.len() {
            let control = self.render_control(ix, cx);
            let (field, kind) = &self.fields[ix];
            let check = matches!(kind, Control::Check(_));
            let cell = v_flex()
                .gap_1()
                .when(field.half, |el| el.flex_1().min_w_0())
                .when(!check, |el| {
                    el.child(div().text_sm().child(field.label.clone()))
                })
                .child(control)
                .when_some(field.help.clone(), |el, help| {
                    el.child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .whitespace_normal()
                            .child(help),
                    )
                });
            if !field.half {
                body = body.children(row.take()).child(cell);
            } else if let Some(pair) = row.take() {
                body = body.child(pair.child(cell));
            } else {
                row = Some(h_flex().gap_3().items_start().child(cell));
            }
        }
        body.children(row)
            .when_some(self.error.clone(), |el, error| {
                el.child(
                    div()
                        .debug_selector(|| "form-error".into())
                        .text_sm()
                        .text_color(theme.danger)
                        .whitespace_normal()
                        .child(error),
                )
            })
    }
}

fn render_submit(view: &Entity<FormView>, cx: &App) -> impl IntoElement {
    let form = view.read(cx);
    let view = view.clone();
    h_flex().w_full().justify_end().gap_2().child(
        div().debug_selector(|| "form-submit".into()).child(
            Button::new("form-submit")
                .primary()
                .label(form.submit_label.clone())
                .loading(form.busy)
                .disabled(form.busy)
                .on_click(move |_, window, cx| view.update(cx, |form, cx| form.submit(window, cx))),
        ),
    )
}

pub fn open(
    title: impl Into<SharedString>,
    description: Option<String>,
    fields: Vec<Field>,
    submit_label: impl Into<SharedString>,
    submit: impl Fn(Values, Done, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let view = cx.new(|cx| {
        let mut subscriptions = Vec::new();
        let fields = fields
            .into_iter()
            .map(|field| {
                let control = match &field.kind {
                    Kind::Text | Kind::Secret => {
                        let secret = matches!(field.kind, Kind::Secret);
                        let input = cx.new(|cx| {
                            let mut state = InputState::new(window, cx)
                                .placeholder(field.placeholder.clone())
                                .masked(secret);
                            state.set_value(field.value.clone(), window, cx);
                            state
                        });
                        subscriptions.push(cx.subscribe_in(
                            &input,
                            window,
                            |this: &mut FormView, _, event: &InputEvent, window, cx| {
                                if let InputEvent::PressEnter { .. } = event {
                                    this.submit(window, cx);
                                }
                            },
                        ));
                        Control::Input(input)
                    }
                    Kind::Lines(rows) => {
                        let rows = *rows;
                        Control::Lines(cx.new(|cx| {
                            let mut state = TextareaState::new(window, cx)
                                .auto_grow(rows, rows.max(12))
                                .placeholder(field.placeholder.clone());
                            state.set_value(field.value.clone(), window, cx);
                            state
                        }))
                    }
                    Kind::Choice(options) => Control::Choice(options.clone(), field.value.clone()),
                    Kind::Check => Control::Check(field.value == "true"),
                    Kind::Number(spec) => {
                        let input = number_state(
                            *spec,
                            field.placeholder.clone(),
                            field.value.clone(),
                            window,
                            cx,
                        );
                        subscriptions.push(cx.subscribe_in(
                            &input,
                            window,
                            |this: &mut FormView, _, event: &InputEvent, window, cx| {
                                if let InputEvent::PressEnter { .. } = event {
                                    this.submit(window, cx);
                                }
                            },
                        ));
                        Control::Number(input)
                    }
                    Kind::Search(options) => {
                        let mut items: Vec<Choice> = options
                            .iter()
                            .map(|(value, label)| Choice {
                                value: value.clone(),
                                label: label.clone().into(),
                            })
                            .collect();
                        if !field.value.is_empty()
                            && !options.iter().any(|(v, _)| *v == field.value)
                        {
                            items.push(Choice {
                                value: field.value.clone(),
                                label: field.value.clone().into(),
                            });
                        }
                        let selected = items
                            .iter()
                            .position(|c| c.value == field.value)
                            .map(IndexPath::new);
                        Control::Search(cx.new(|cx| {
                            SelectState::new(SearchableVec::new(items), selected, window, cx)
                                .searchable(true)
                        }))
                    }
                    Kind::Ordered(options) => Control::Ordered(
                        options.clone(),
                        field
                            .value
                            .lines()
                            .map(str::trim)
                            .filter(|line| !line.is_empty())
                            .map(str::to_owned)
                            .collect(),
                    ),
                    Kind::Code { path, height } => {
                        let language = language(path);
                        let value = field.value.clone();
                        let editor = cx.new(|cx| {
                            let mut state = EditorState::new(window, cx)
                                .language(language)
                                .line_number(true)
                                .searchable(true)
                                .soft_wrap(false);
                            state.set_value(value, window, cx);
                            state
                        });
                        Control::Code(editor, *height)
                    }
                };
                (field, control)
            })
            .collect();
        let mut form = FormView {
            description: description.map(SharedString::from),
            fields,
            initial: Vec::new(),
            submit_label: submit_label.into(),
            submit: Rc::new(submit),
            busy: false,
            error: None,
            _subscriptions: subscriptions,
        };
        form.initial = form.values(cx).0;
        form
    });
    let first = view.read(cx).fields.iter().find_map(|(_, c)| match c {
        Control::Input(input) | Control::Number(input) => Some(input.clone()),
        _ => None,
    });
    let width = if view
        .read(cx)
        .fields
        .iter()
        .any(|(_, c)| matches!(c, Control::Code(..)))
    {
        760.
    } else {
        560.
    };
    let title = title.into();
    let form = view.clone();
    crate::ui::dialogs::open_guarded(
        window,
        cx,
        move |cx| form.read(cx).is_changed(cx),
        move |dialog, _, cx| {
            dialog
                .title(title.clone())
                .w(px(width))
                .child(view.clone())
                .footer(render_submit(&view, cx))
        },
    );
    if let Some(input) = first {
        window.defer(cx, move |window, cx| {
            input.update(cx, |input, cx| input.focus(window, cx));
        });
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::RefCell;

    use gpui::{TestAppContext, VisualTestContext};
    use gpui_component::Root;

    use super::*;

    struct Blank;

    impl Render for Blank {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    pub(crate) fn blank_window(cx: &mut TestAppContext) -> &mut VisualTestContext {
        cx.update(gpui_component::init);
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|_| Blank);
            Root::new(view, window, cx)
        });
        cx
    }

    pub(crate) fn has_dialog(cx: &mut VisualTestContext) -> bool {
        cx.update(|window, cx| window.has_active_dialog(cx))
    }

    fn open_name_form(cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            open(
                "Name",
                None,
                vec![Field::text("Name").value("app")],
                "Save",
                |values, done, window, cx| {
                    done.fail(format!("{} is taken.", values.text(0)), window, cx)
                },
                window,
                cx,
            )
        });
        cx.run_until_parked();
    }

    fn press(keys: &str, cx: &mut VisualTestContext) {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
    }

    #[gpui::test]
    fn enter_in_a_text_box_does_not_close_the_dialog(cx: &mut TestAppContext) {
        let cx = blank_window(cx);
        open_name_form(cx);
        press("enter", cx);
        assert!(has_dialog(cx));
        assert!(cx.debug_bounds("form-error").is_some());
    }

    #[gpui::test]
    fn closing_a_changed_dialog_asks_first(cx: &mut TestAppContext) {
        let cx = blank_window(cx);
        open_name_form(cx);
        press("escape", cx);
        assert!(!has_dialog(cx), "an unchanged dialog closes at once");

        open_name_form(cx);
        cx.simulate_input("-web");
        press("escape", cx);
        assert!(cx.debug_bounds("dialog-1").is_some(), "no question");
        press("escape", cx);
        assert!(cx.debug_bounds("dialog-1").is_none());
        assert!(has_dialog(cx), "Keep editing keeps the dialog");

        press("escape", cx);
        assert!(cx.debug_bounds("dialog-1").is_some());
        press("enter", cx);
        assert!(!has_dialog(cx), "Discard closes both dialogs");
    }

    #[gpui::test]
    fn a_code_field_gives_its_text(cx: &mut TestAppContext) {
        let cx = blank_window(cx);
        let got = Rc::new(std::cell::RefCell::new(None));
        cx.update(|window, cx| {
            let got = got.clone();
            open(
                "Feature",
                None,
                vec![Field::code("Setup script", "setup.sh", 200.).value("apt-get update\n")],
                "Save",
                move |values, done, window, cx| {
                    *got.borrow_mut() = Some(values.raw(0));
                    done.finish(Ok(()), window, cx);
                },
                window,
                cx,
            )
        });
        cx.run_until_parked();
        let submit = cx.debug_bounds("form-submit").unwrap();
        cx.simulate_click(submit.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        assert_eq!(
            got.borrow().as_deref(),
            Some("apt-get update\n"),
            "the field keeps the text as it is"
        );
        assert!(!has_dialog(cx));
    }

    fn submitted(fields: Vec<Field>, cx: &mut VisualTestContext) -> Rc<RefCell<Option<Values>>> {
        let got = Rc::new(RefCell::new(None));
        cx.update(|window, cx| {
            let got = got.clone();
            open(
                "Form",
                None,
                fields,
                "Save",
                move |values, done, window, cx| {
                    *got.borrow_mut() = Some(values);
                    done.finish(Ok(()), window, cx);
                },
                window,
                cx,
            )
        });
        cx.run_until_parked();
        got
    }

    fn click(selector: &'static str, cx: &mut VisualTestContext) {
        let bounds = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("no {selector}"));
        cx.simulate_click(bounds.center(), gpui::Modifiers::default());
        cx.run_until_parked();
    }

    #[gpui::test]
    fn an_ordered_field_moves_and_removes_its_items(cx: &mut TestAppContext) {
        let cx = blank_window(cx);
        let options = vec!["git".to_owned(), "rust".to_owned(), "zsh".to_owned()];
        let got = submitted(
            vec![Field::ordered("Features", options).value("rust\nzsh\ngit\n")],
            cx,
        );
        assert!(cx.debug_bounds("form-ordered-0-2").is_some());
        click("form-ordered-0-down-0", cx);
        click("form-ordered-0-remove-2", cx);
        click("form-submit", cx);
        let values = got.borrow_mut().take().expect("no submit");
        assert_eq!(values.lines(0), ["zsh", "rust"]);
    }

    #[gpui::test]
    fn a_number_field_steps_in_its_range(cx: &mut TestAppContext) {
        let cx = blank_window(cx);
        let spec = NumberSpec::count(1).max(Some(4.));
        let got = submitted(
            vec![
                Field::number("CPUs", spec).value("3"),
                Field::number("Other", spec),
            ],
            cx,
        );
        press("up", cx);
        press("up", cx);
        cx.simulate_input("x");
        cx.run_until_parked();
        click("form-submit", cx);
        let values = got.borrow_mut().take().expect("no submit");
        assert_eq!(values.text(0), "4", "the steps stop at the maximum");
        assert_eq!(values.optional(1), None);
    }
}
