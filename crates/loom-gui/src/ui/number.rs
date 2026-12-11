use gpui::{
    App, AppContext, Entity, IntoElement, ParentElement, SharedString, Styled, Window, div,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{InputState, MaskPattern, NumberInput};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NumberSpec {
    pub min: f64,
    pub max: Option<f64>,
    pub step: f64,
    pub decimals: bool,
}

impl NumberSpec {
    pub const fn count(min: u32) -> Self {
        Self {
            min: min as f64,
            max: None,
            step: 1.,
            decimals: false,
        }
    }

    pub const fn decimal(min: f64, step: f64) -> Self {
        Self {
            min,
            max: None,
            step,
            decimals: true,
        }
    }

    pub fn max(mut self, max: Option<f64>) -> Self {
        self.max = max;
        self
    }

    pub fn accepts(&self, text: &str) -> bool {
        text.chars()
            .all(|c| c.is_ascii_digit() || (self.decimals && c == '.'))
            && text.matches('.').count() <= 1
    }
}

pub fn number_state(
    spec: NumberSpec,
    placeholder: impl Into<SharedString>,
    value: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    let placeholder = placeholder.into();
    let value = value.into();
    cx.new(|cx| {
        let mut state = InputState::new(window, cx)
            .placeholder(placeholder)
            .mask_pattern(MaskPattern::Number {
                separator: None,
                fraction: None,
            })
            .validate(move |text, _| spec.accepts(text))
            .step(spec.step)
            .min(spec.min);
        if let Some(max) = spec.max {
            state = state.max(max);
        }
        state.set_value(value, window, cx);
        state
    })
}

pub fn set_number_max(
    state: &Entity<InputState>,
    max: Option<f64>,
    window: &mut Window,
    cx: &mut App,
) {
    state.update(cx, |state, cx| state.set_max(max, window, cx));
}

pub fn number_input(
    state: &Entity<InputState>,
    unit: Option<&'static str>,
    cx: &App,
) -> NumberInput {
    let input = NumberInput::new(state);
    match unit {
        Some(unit) => input.suffix(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(unit)
                .into_any_element(),
        ),
        None => input,
    }
}
