use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, Global, Hsla, InteractiveElement, IntoElement,
    ParentElement, RenderImage, SMOOTH_SVG_SCALE_FACTOR, SharedString, StatefulInteractiveElement,
    Styled, SvgRenderer, SvgTextFont, Task, Window, div, img, px,
};
use gpui_component::clipboard::Clipboard;
use gpui_component::text::markdown_ast::Node;
use gpui_component::text::{MarkdownNode, MarkdownParseContext, MarkdownPlugin, TextView};
use gpui_component::{ActiveTheme, Theme, h_flex, v_flex};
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

use crate::ui::messages::with_copy_buttons;

const NAME: &str = "mermaid";
const FALLBACK_FONTS: &[&str] = if cfg!(target_os = "macos") {
    &["Helvetica"]
} else if cfg!(target_os = "windows") {
    &["Segoe UI"]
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
const TIME_LIMIT: Duration = Duration::from_secs(5);
const MAX_CACHED_BYTES: usize = 256 * 1024 * 1024;
const MIN_IDLE: Duration = Duration::from_secs(30);
const MIN_SCALE: f32 = 0.6;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Style {
    dark: bool,
    font: SharedString,
    canvas: Hsla,
    node: Hsla,
    container: Hsla,
    border: Hsla,
    line: Hsla,
    text: Hsla,
    accent: Hsla,
    warning: Hsla,
    danger: Hsla,
    series: [Hsla; 6],
}

impl Style {
    fn new(theme: &Theme) -> Self {
        let solid = |color: Hsla| theme.background.blend(color);
        Self {
            dark: theme.is_dark(),
            font: theme.font_family.clone(),
            canvas: theme.background,
            node: solid(theme.secondary),
            container: solid(theme.muted.opacity(0.5)),
            border: solid(theme.border),
            line: solid(theme.muted_foreground),
            text: solid(theme.foreground),
            accent: solid(theme.blue),
            warning: solid(theme.warning),
            danger: solid(theme.danger),
            series: [
                theme.blue,
                theme.green,
                theme.yellow,
                theme.magenta,
                theme.cyan,
                theme.red,
            ]
            .map(solid),
        }
    }

    fn selection(&self) -> Result<ThemeSelection> {
        let appearance = if self.dark {
            Appearance::Dark
        } else {
            Appearance::Light
        };
        let font = self.font.as_ref();
        let fallbacks = FALLBACK_FONTS.iter().copied().chain(["sans-serif"]);
        let fonts: Vec<&str> = [font]
            .into_iter()
            .chain(fallbacks.filter(|name| *name != font))
            .collect();
        let document = serde_json::json!({
            "schema_version": 2,
            "seed": {
                "canvas": self.canvas,
                "surface": self.node,
                "ink": self.text,
                "accent": self.accent,
                "warn": self.warning,
                "danger": self.danger,
            },
            "roles": {
                "surface.node": self.node,
                "surface.container": self.container,
                "stroke.border": self.border,
                "stroke.connector": self.line,
                "text.primary": self.text,
                "text.muted": self.line,
                "text.title": self.text,
            },
            "typography": {
                "sans": fonts,
                "code_family": "sans",
            },
            "form": { "edge_label_bg": "canvas" },
            "appearances": {
                (appearance.as_str()): {
                    "data": { "ink": self.series, "fill": self.series, "fill_ink": "auto" },
                },
            },
        });
        let theme = ThemeCompiler::new()
            .with_auto_fix_contrast(true)
            .compile(&serde_json::from_value(document)?, Some(appearance))?;
        Ok(ThemeSelection::compiled(theme))
    }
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

fn svg(code: &str, style: &Style, fonts: SvgRenderer) -> Result<String> {
    let widths = Mutex::new(HashMap::new());
    let measure = move |text: &str, style: &TextStyle| {
        let family = style.font_family.as_deref().unwrap_or("sans-serif");
        let weight = style.font_weight.as_deref().unwrap_or("normal");
        let slant = style.font_style.as_deref().unwrap_or("normal");
        let size = style.font_size as f32;
        let key = (
            text.to_string(),
            format!("{family}/{weight}/{slant}"),
            size.to_bits(),
        );
        let mut widths = widths.lock().unwrap_or_else(PoisonError::into_inner);
        *widths.entry(key).or_insert_with(|| {
            let font = SvgTextFont {
                family,
                size,
                weight,
                style: slant,
            };
            f64::from(fonts.measure_text_width(text, &font).unwrap_or_default())
        })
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

fn draw(code: &str, style: &Style, renderer: SvgRenderer) -> Result<Arc<RenderImage>> {
    catch_unwind(AssertUnwindSafe(|| {
        let svg = svg(code, style, renderer.clone())?;
        Ok(renderer.render_single_frame(svg.as_bytes(), 1.)?)
    }))
    .unwrap_or_else(|_| Err(anyhow!("the renderer failed")))
}

#[derive(Clone)]
enum Diagram {
    Pending,
    Ready(Arc<RenderImage>),
    Failed(SharedString),
}

struct Entry {
    diagram: Diagram,
    used: Instant,
    _task: Task<()>,
}

impl Entry {
    fn bytes(&self) -> usize {
        match &self.diagram {
            Diagram::Ready(image) => image.as_bytes(0).map_or(0, <[u8]>::len),
            Diagram::Pending | Diagram::Failed(_) => 0,
        }
    }
}

#[derive(Default)]
pub struct Diagrams {
    entries: HashMap<(SharedString, Style), Entry>,
}

struct Shared(Entity<Diagrams>);

impl Global for Shared {}

impl Diagrams {
    pub fn shared(cx: &mut App) -> Entity<Self> {
        if let Some(shared) = cx.try_global::<Shared>() {
            return shared.0.clone();
        }
        let diagrams = cx.new(|_| Self::default());
        cx.set_global(Shared(diagrams.clone()));
        diagrams
    }

    fn get(&mut self, code: &SharedString, cx: &mut Context<Self>) -> Diagram {
        let now = cx.background_executor().now();
        let key = (code.clone(), Style::new(cx.theme()));
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.used = now;
            return entry.diagram.clone();
        }
        self.evict(now);
        let renderer = cx.svg_renderer();
        let task = cx.spawn({
            let key = key.clone();
            async move |this, cx| {
                let (code, style) = key.clone();
                let drawn = cx
                    .background_spawn(async move { draw(&code, &style, renderer) })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(entry) = this.entries.get_mut(&key) {
                        entry.diagram = match drawn {
                            Ok(image) => Diagram::Ready(image),
                            Err(err) => Diagram::Failed(format!("{err:#}").into()),
                        };
                        cx.notify();
                    }
                });
            }
        });
        self.entries.insert(
            key,
            Entry {
                diagram: Diagram::Pending,
                used: now,
                _task: task,
            },
        );
        Diagram::Pending
    }

    fn evict(&mut self, now: Instant) {
        let mut bytes: usize = self.entries.values().map(Entry::bytes).sum();
        while bytes > MAX_CACHED_BYTES {
            let oldest = self
                .entries
                .iter()
                .filter(|(_, entry)| now.duration_since(entry.used) >= MIN_IDLE)
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone());
            let Some(entry) = oldest.and_then(|key| self.entries.remove(&key)) else {
                return;
            };
            bytes -= entry.bytes();
        }
    }
}

fn is_closed(source: &str) -> bool {
    let Some(mark) = source.chars().next().filter(|c| matches!(c, '`' | '~')) else {
        return false;
    };
    let fence = source.chars().take_while(|c| *c == mark).count();
    source
        .trim_end()
        .rsplit_once('\n')
        .is_some_and(|(_, last)| {
            let last = last.trim_start_matches(|c: char| c == '>' || c.is_whitespace());
            last.len() >= fence && last.chars().all(|c| c == mark)
        })
}

pub struct MermaidPlugin;

impl MarkdownPlugin for MermaidPlugin {
    fn is_block(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        NAME
    }

    fn parse(&self, node: &Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let Node::Code(code) = node else {
            return None;
        };
        let source = cx.node_source(node)?;
        if !code.lang.as_deref()?.eq_ignore_ascii_case(NAME) || !is_closed(source) {
            return None;
        }
        Some(
            MarkdownNode::new(NAME, SharedString::from(code.value.clone()))
                .text(code.value.clone())
                .markdown(source.to_string()),
        )
    }

    fn render(&self, node: &MarkdownNode, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let code = node.data::<SharedString>().cloned().unwrap_or_default();
        let start = node.source_range().map_or(0, |range| range.start);
        match Diagrams::shared(cx).update(cx, |diagrams, cx| diagrams.get(&code, cx)) {
            Diagram::Ready(image) => diagram(start, code, image, cx),
            Diagram::Pending => source(start, &code),
            Diagram::Failed(error) => v_flex()
                .w_full()
                .gap_1()
                .child(source(start, &code))
                .child(
                    div()
                        .debug_selector(|| "mermaid-error".into())
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("This diagram cannot be drawn: {error}")),
                )
                .into_any_element(),
        }
    }
}

fn source(start: usize, code: &str) -> AnyElement {
    let longest = code
        .split(|c| c != '`')
        .map(str::len)
        .max()
        .unwrap_or_default();
    let fence = "`".repeat(longest.max(2) + 1);
    let markdown = format!("{fence}{NAME}\n{code}\n{fence}");
    with_copy_buttons(TextView::markdown(("mermaid-source", start), markdown)).into_any_element()
}

fn diagram(start: usize, code: SharedString, image: Arc<RenderImage>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let pixels = image.size(0);
    let width = pixels.width.0 as f32 / SMOOTH_SVG_SCALE_FACTOR;
    let ratio = pixels.width.0 as f32 / pixels.height.0 as f32;
    v_flex()
        .id(("mermaid", start))
        .w_full()
        .p_2()
        .gap_1()
        .border_1()
        .border_color(theme.border)
        .rounded(theme.radius)
        .child(
            h_flex().justify_end().child(
                div().debug_selector(|| "copy-mermaid".into()).child(
                    Clipboard::new("copy")
                        .value(code)
                        .tooltip("Copy diagram source"),
                ),
            ),
        )
        .child(
            div()
                .id("scroll")
                .w_full()
                .overflow_x_scroll()
                .restrict_scroll_to_axis()
                .child(
                    div()
                        .debug_selector(|| "mermaid-diagram".into())
                        .mx_auto()
                        .w(px(width))
                        .max_w_full()
                        .min_w(px(width * MIN_SCALE))
                        .aspect_ratio(ratio)
                        .child(img(image).size_full()),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
pub(crate) fn is_drawing(cx: &mut App) -> bool {
    let diagrams = Diagrams::shared(cx);
    let entries = &diagrams.read(cx).entries;
    entries.is_empty()
        || entries
            .values()
            .any(|entry| matches!(entry.diagram, Diagram::Pending))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_closed_fences_are_diagrams() {
        assert!(is_closed("```mermaid\nflowchart LR\n```"));
        assert!(is_closed("```mermaid\nflowchart LR\n  ```\n"));
        assert!(is_closed("~~~~mermaid\nflowchart LR\n~~~~"));
        assert!(is_closed("```mermaid\n> flowchart LR\n> ```"));
        assert!(!is_closed("```mermaid"));
        assert!(!is_closed("```mermaid\nflowchart LR"));
        assert!(!is_closed("```mermaid\nflowchart LR\n``"));
        assert!(!is_closed("````mermaid\nflowchart LR\n```"));
        assert!(!is_closed("```mermaid\nflowchart LR\n~~~"));
    }

    #[gpui::test]
    fn common_diagrams_are_drawn(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let (style, renderer) = cx.update(|cx| (Style::new(cx.theme()), cx.svg_renderer()));
        for code in [
            "flowchart TD\n  A[\"One<br/>Two\"] -->|yes| B{C?}",
            "flowchart TD\n  A[\"One <b>two</b> <i>x</i>\"] --> B[\"`**md** text`\"]",
            "flowchart TD\n  A --> B\n  click A \"https://example.com\"",
            "flowchart TD\n  A --> B\n  click A callback \"tip\"",
            "flowchart TD\n  A[fa:fa-car Car] --> B@{ shape: cyl, label: \"Db\" }",
            "sequenceDiagram\n  autonumber\n  actor U as User<br/>x\n  U->>B: Hi<br/>there",
            "classDiagram\n  class A\n  link A \"https://example.com\"",
            "erDiagram\n  A ||--o{ B : \"has\"\n  direction LR",
            "flowchart TD\n  A[\"One<br/>Two\"] -->|yes| B{C?}\n  click A \"https://example.com\"",
            "graph LR\n  A --> B\n  style A fill:#f9f,stroke:#333\n  classDef x fill:#eee\n  \
             class B x",
            "%%{init: {'theme': 'dark', 'flowchart': {'htmlLabels': true}}}%%\nflowchart LR\n  \
             A --> B",
            "---\ntitle: T\nconfig:\n  layout: elk\n---\nflowchart LR\n  A --> B",
            "---\nconfig:\n  look: handDrawn\n---\nflowchart LR\n  A --> B",
            "sequenceDiagram\n  A->>B: Hi\n  alt ok\n    B-->>A: Yes\n  else\n    B-->>A: No\n  end",
            "classDiagram\n  Animal <|-- Duck\n  Animal : +int age",
            "stateDiagram-v2\n  [*] --> A\n  state A {\n    B --> C\n  }",
            "erDiagram\n  CUSTOMER ||--o{ ORDER : places\n  ORDER {\n    int id PK\n  }",
            "gantt\n  title Plan\n  dateFormat YYYY-MM-DD\n  section S\n  A :a1, 2027-01-01, 3d\n  \
             B :after a1, 2d",
            "pie\n  \"A\" : 1\n  \"B\" : 2",
            "gitGraph\n  commit\n  branch dev\n  commit\n  checkout main\n  merge dev",
            "mindmap\n  root((Loom))\n    Agent\n    Client",
            "timeline\n  2026 : One\n  2027 : Two",
            "journey\n  title Day\n  section S\n    Work: 5: Me",
            "quadrantChart\n  x-axis Low --> High\n  y-axis Low --> High\n  A: [0.3, 0.6]",
            "xychart-beta\n  x-axis [a, b]\n  bar [1, 2]",
            "C4Context\n  Person(a, \"User\")\n  System(b, \"Loom\")\n  Rel(a, b, \"Uses\")",
            "architecture-beta\n  service db(database)[DB]\n  service s(server)[Server]\n  \
             db:L -- R:s",
            "block-beta\n  columns 2\n  a b",
        ] {
            let image = draw(code, &style, renderer.clone());
            assert!(image.is_ok(), "{code}: {:#}", image.unwrap_err());
        }
    }

    #[gpui::test]
    fn html_tags_in_labels_are_not_shown(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let (style, renderer) = cx.update(|cx| (Style::new(cx.theme()), cx.svg_renderer()));
        let svg = svg(
            "flowchart LR\n  A[\"One <b>bold</b><br/>line\"] --> B",
            &style,
            renderer,
        )
        .unwrap();
        assert!(svg.contains("bold") && svg.contains("line"), "{svg}");
        assert!(!svg.contains("&lt;b"), "{svg}");
    }
}
