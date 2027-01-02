use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow};
use merman::svg::{
    DeterministicTextMeasurer, MeasurementProfileId, RenderError as SvgError, RenderResourcePolicy,
    SvgOutputProfile, SvgPipeline, TextMeasurementPolicy, TextMeasurementProfile,
    TextMeasurementProfileIdentity, TextStyle,
};
use merman::theme::{Appearance, ThemeCompiler, ThemeSelection};
use merman::{
    MermaidEngine, OperationControl, RenderError, RenderRequest, Renderer,
    SourcePresentationConfig, SvgEnvironment, SvgRequest,
};

pub const LANGUAGE: &str = "mermaid";
const TIME_LIMIT: Duration = Duration::from_secs(5);
const FALLBACK_FONTS: &[&str] = if cfg!(target_os = "macos") {
    &["Helvetica"]
} else if cfg!(target_os = "windows") {
    &["Segoe UI"]
} else if cfg!(target_os = "android") {
    &["Roboto"]
} else {
    &[
        "IBM Plex Sans",
        "Ubuntu",
        "Adwaita Sans",
        "Cantarell",
        "Noto Sans",
        "DejaVu Sans",
    ]
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color(pub u32);

impl Color {
    fn css(self) -> String {
        format!("#{:08x}", self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Style {
    pub dark: bool,
    pub font: String,
    pub canvas: Color,
    pub node: Color,
    pub container: Color,
    pub border: Color,
    pub line: Color,
    pub text: Color,
    pub accent: Color,
    pub warning: Color,
    pub danger: Color,
    pub series: [Color; 6],
}

impl Style {
    fn selection(&self) -> Result<ThemeSelection> {
        let appearance = if self.dark {
            Appearance::Dark
        } else {
            Appearance::Light
        };
        let font = self.font.as_str();
        let fallbacks = FALLBACK_FONTS.iter().copied().chain(["sans-serif"]);
        let fonts: Vec<&str> = [font]
            .into_iter()
            .chain(fallbacks.filter(|name| *name != font))
            .collect();
        let series = self.series.map(Color::css);
        let document = serde_json::json!({
            "schema_version": 2,
            "seed": {
                "canvas": self.canvas.css(),
                "surface": self.node.css(),
                "ink": self.text.css(),
                "accent": self.accent.css(),
                "warn": self.warning.css(),
                "danger": self.danger.css(),
            },
            "roles": {
                "surface.node": self.node.css(),
                "surface.container": self.container.css(),
                "stroke.border": self.border.css(),
                "stroke.connector": self.line.css(),
                "text.primary": self.text.css(),
                "text.muted": self.line.css(),
                "text.title": self.text.css(),
            },
            "typography": {
                "sans": fonts,
                "code_family": "sans",
            },
            "form": { "edge_label_bg": "canvas" },
            "appearances": {
                (appearance.as_str()): {
                    "data": { "ink": series, "fill": series, "fill_ink": "auto" },
                },
            },
        });
        let theme = ThemeCompiler::new()
            .with_auto_fix_contrast(true)
            .compile(&serde_json::from_value(document)?, Some(appearance))?;
        Ok(ThemeSelection::compiled(theme))
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Font<'a> {
    pub family: &'a str,
    pub size: f32,
    pub weight: &'a str,
    pub style: &'a str,
}

pub fn draw<T>(
    code: &str,
    style: &Style,
    text_width: impl Fn(&str, &Font<'_>) -> f32 + Send + Sync + 'static,
    rasterize: impl FnOnce(&str) -> Result<T>,
) -> Result<T> {
    catch_unwind(AssertUnwindSafe(|| {
        rasterize(&svg(code, style, text_width)?)
    }))
    .unwrap_or_else(|_| Err(anyhow!("the renderer failed")))
}

fn svg(
    code: &str,
    style: &Style,
    text_width: impl Fn(&str, &Font<'_>) -> f32 + Send + Sync + 'static,
) -> Result<String> {
    let widths = Mutex::new(HashMap::new());
    let measure = move |text: &str, style: &TextStyle| {
        let font = Font {
            family: style.font_family.as_deref().unwrap_or("sans-serif"),
            size: style.font_size as f32,
            weight: style.font_weight.as_deref().unwrap_or("normal"),
            style: style.font_style.as_deref().unwrap_or("normal"),
        };
        let key = (
            text.to_string(),
            format!("{}/{}/{}", font.family, font.weight, font.style),
            font.size.to_bits(),
        );
        let mut widths = widths.lock().unwrap_or_else(PoisonError::into_inner);
        *widths
            .entry(key)
            .or_insert_with(|| f64::from(text_width(text, &font)))
    };
    let profile = TextMeasurementProfile::new(
        TextMeasurementProfileIdentity::new(MeasurementProfileId::new("loom.svg")?, "1")?,
        DeterministicTextMeasurer::default().with_width_callback(measure),
    );
    let request = SvgRequest {
        environment: SvgEnvironment::deterministic()
            .with_text_measurement_policy(TextMeasurementPolicy::uniform(profile))
            .with_resource_policy(RenderResourcePolicy::interactive()),
        ..SvgRequest::default()
    }
    .with_native_theme(style.selection()?);
    let control = OperationControl::new().with_deadline(TIME_LIMIT);
    let render = |request, html_labels| {
        Renderer::new()
            .with_presentation_engine(MermaidEngine::new().with_site_config(config(html_labels)))
            .render_svg_data(RenderRequest::svg(code, control.clone(), request))
    };
    let compact = request
        .clone()
        .with_output_profile(SvgOutputProfile::NativeCompact);
    let svg = match render(compact, false) {
        Err(RenderError::Svg(SvgError::UnsupportedSvgOutputProfile { .. })) => {
            let request = request
                .with_output_profile(SvgOutputProfile::MermaidV12Parity)
                .with_pipeline(SvgPipeline::resvg_safe());
            render(request, true)
        }
        svg => svg,
    };
    svg?.context("no diagram")
}

fn config(html_labels: bool) -> SourcePresentationConfig {
    let mut locked = merman::default_site_config()
        .as_value()
        .get("secure")
        .and_then(|keys| keys.as_array())
        .cloned()
        .unwrap_or_default();
    locked.extend(["look", "layout", "htmlLabels"].map(serde_json::Value::from));
    SourcePresentationConfig::from_value(serde_json::json!({
        "secure": locked,
        "look": "classic",
        "htmlLabels": html_labels,
        "flowchart": { "htmlLabels": html_labels },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style() -> Style {
        Style {
            dark: false,
            font: "Noto Sans".into(),
            canvas: Color(0xffffffff),
            node: Color(0xe5e5e5ff),
            container: Color(0xfafafaff),
            border: Color(0x808080ff),
            line: Color(0x707070ff),
            text: Color(0x0a0a0aff),
            accent: Color(0x3b82f6ff),
            warning: Color(0xeab308ff),
            danger: Color(0xef4444ff),
            series: [
                Color(0x3b82f6ff),
                Color(0x22c55eff),
                Color(0xeab308ff),
                Color(0xa855f7ff),
                Color(0x06b6d4ff),
                Color(0xef4444ff),
            ],
        }
    }

    fn svg_of(code: &str) -> Result<String> {
        let width = |text: &str, font: &Font<'_>| text.chars().count() as f32 * font.size * 0.6;
        draw(code, &style(), width, |svg| Ok(svg.to_string()))
    }

    #[test]
    fn html_tags_in_labels_are_not_shown() {
        let svg = svg_of("flowchart LR\n  A[\"One <b>bold</b><br/>line\"] --> B").unwrap();
        assert!(svg.contains("bold") && svg.contains("line"), "{svg}");
        assert!(!svg.contains("&lt;b"), "{svg}");
    }

    #[test]
    fn an_invalid_diagram_is_an_error() {
        let error = svg_of("flowchart LR\n  A[Start --> B").unwrap_err();
        assert!(format!("{error:#}").contains("Unterminated"), "{error:#}");
    }

    #[test]
    fn a_panic_is_an_error() {
        let drawn: Result<()> = draw("pie\n  \"A\" : 1", &style(), |_, _| 8., |_| panic!("no"));
        assert_eq!(drawn.unwrap_err().to_string(), "the renderer failed");
    }
}
