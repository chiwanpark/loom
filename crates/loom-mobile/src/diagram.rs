use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use anyhow::Context as _;
use loom_mermaid::{Color, Font, Style};
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{Group, Node, Options, Tree, fontdb};

use crate::error::{LoomError, Result};

const FONT: &str = "Roboto";
const FONT_DIRS: [&str; 2] = ["/system/fonts", "/product/fonts"];
const SVG_NAMESPACE: &str = "http://www.w3.org/2000/svg";
const MAX_SIDE: f32 = 8192.;
const MAX_PIXELS: f32 = 8. * 1024. * 1024.;

static OPTIONS: LazyLock<Arc<Options<'static>>> = LazyLock::new(|| {
    let mut fonts = fontdb::Database::new();
    for dir in FONT_DIRS {
        load_fonts(&mut fonts, Path::new(dir));
    }
    if fonts.is_empty() {
        fonts.load_system_fonts();
    }
    options(fonts)
});

#[derive(Debug, Clone, uniffi::Record)]
pub struct DiagramStyle {
    pub dark: bool,
    pub canvas: u32,
    pub node: u32,
    pub container: u32,
    pub border: u32,
    pub line: u32,
    pub text: u32,
    pub accent: u32,
    pub warning: u32,
    pub danger: u32,
    pub series: Vec<u32>,
}

impl TryFrom<DiagramStyle> for Style {
    type Error = LoomError;

    fn try_from(style: DiagramStyle) -> Result<Self> {
        let color = |argb: u32| Color(argb.rotate_left(8));
        let series: [u32; 6] = style
            .series
            .try_into()
            .map_err(|_| LoomError::invalid("a diagram needs 6 series colors"))?;
        Ok(Self {
            dark: style.dark,
            font: FONT.into(),
            canvas: color(style.canvas),
            node: color(style.node),
            container: color(style.container),
            border: color(style.border),
            line: color(style.line),
            text: color(style.text),
            accent: color(style.accent),
            warning: color(style.warning),
            danger: color(style.danger),
            series: series.map(color),
        })
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct DiagramImage {
    pub width: u32,
    pub height: u32,
    pub natural_width: f32,
    pub pixels: Vec<u8>,
}

#[uniffi::export]
pub fn draw_diagram(code: String, style: DiagramStyle, scale: f32) -> Result<DiagramImage> {
    draw(&code, &style.try_into()?, scale, OPTIONS.clone())
}

fn draw(
    code: &str,
    style: &Style,
    scale: f32,
    options: Arc<Options<'static>>,
) -> Result<DiagramImage> {
    let fonts = options.clone();
    let text_width = move |text: &str, font: &Font<'_>| text_width(text, font, &fonts);
    loom_mermaid::draw(code, style, text_width, |svg| {
        rasterize(&Tree::from_str(svg, &options)?, scale)
    })
    .map_err(|err| LoomError::invalid(format!("{err:#}")))
}

fn rasterize(tree: &Tree, scale: f32) -> anyhow::Result<DiagramImage> {
    let size = tree.size();
    let (width, height) = (size.width() * scale, size.height() * scale);
    let shrink = (MAX_SIDE / width.max(height))
        .min((MAX_PIXELS / (width * height)).sqrt())
        .min(1.);
    let pixels = |side: f32| (side * shrink).round().max(1.) as u32;
    let mut pixmap =
        Pixmap::new(pixels(width), pixels(height)).context("the diagram has no size")?;
    let transform = Transform::from_scale(
        pixmap.width() as f32 / size.width(),
        pixmap.height() as f32 / size.height(),
    );
    resvg::render(tree, transform, &mut pixmap.as_mut());
    Ok(DiagramImage {
        width: pixmap.width(),
        height: pixmap.height(),
        natural_width: width,
        pixels: pixmap.take(),
    })
}

fn options(mut fonts: fontdb::Database) -> Arc<Options<'static>> {
    let has_font = fonts
        .faces()
        .any(|face| face.families.iter().any(|(name, _)| name == FONT));
    if has_font {
        fonts.set_sans_serif_family(FONT);
        fonts.set_serif_family(FONT);
    }
    Arc::new(Options {
        fontdb: Arc::new(fonts),
        ..Options::default()
    })
}

fn load_fonts(fonts: &mut fontdb::Database, dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    files.sort_by_cached_key(|path| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let prefixes = ["Roboto-", "NotoSansCJK", "NotoSans"];
        let rank = prefixes.iter().position(|prefix| name.starts_with(prefix));
        (rank.unwrap_or(prefixes.len()), name.into_owned())
    });
    for file in files {
        if let Err(err) = fonts.load_font_file(&file) {
            tracing::debug!("could not read {}: {err}", file.display());
        }
    }
}

fn text_width(text: &str, font: &Font<'_>, options: &Options<'_>) -> f32 {
    let svg = format!(
        "<svg xmlns='{SVG_NAMESPACE}'><text xml:space='preserve' font-family='{}' \
         font-size='{}' font-weight='{}' font-style='{}'>{}</text></svg>",
        escaped(font.family),
        font.size,
        escaped(font.weight),
        escaped(font.style),
        escaped(text),
    );
    Tree::from_str(&svg, options).map_or(0., |tree| widest(tree.root()))
}

fn widest(group: &Group) -> f32 {
    group
        .children()
        .iter()
        .map(|node| match node {
            Node::Text(text) => text.bounding_box().width(),
            Node::Group(group) => widest(group),
            Node::Path(_) | Node::Image(_) => 0.,
        })
        .fold(0., f32::max)
}

fn escaped(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '\'' => escaped.push_str("&apos;"),
            '\t' | '\n' | '\r' => escaped.push(c),
            '\0'..='\x1f' | '\u{fffe}' | '\u{ffff}' => {}
            _ => escaped.push(c),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style(dark: bool) -> DiagramStyle {
        let [canvas, node, container, border, line, text] = if dark {
            [
                0xff141218, 0xff36343b, 0xff1d1b20, 0xff938f99, 0xffcac4d0, 0xffe6e0e9,
            ]
        } else {
            [
                0xfffef7ff, 0xffe6e0e9, 0xfff7f2fa, 0xff79747e, 0xff49454f, 0xff1d1b20,
            ]
        };
        DiagramStyle {
            dark,
            canvas,
            node,
            container,
            border,
            line,
            text,
            accent: 0xff6750a4,
            warning: 0xff8f5b00,
            danger: 0xffb3261e,
            series: vec![
                0xff0969da, 0xff1a7f37, 0xff9a6700, 0xff8250df, 0xff1b7c83, 0xffcf222e,
            ],
        }
    }

    #[test]
    fn a_diagram_is_drawn_at_the_scale() {
        let draw = |scale| draw_diagram("flowchart LR\n  A --> B".into(), style(false), scale);
        let small = draw(1.).unwrap();
        let large = draw(2.).unwrap();
        assert_eq!(small.pixels.len() as u32, small.width * small.height * 4);
        assert!(small.width > small.height);
        assert_eq!(large.natural_width, small.natural_width * 2.);
        assert!(large.width.abs_diff(small.width * 2) <= 1);
        assert!(small.pixels.chunks(4).any(|pixel| pixel[3] == 255));
    }

    #[test]
    fn a_huge_diagram_has_fewer_pixels() {
        let image = draw_diagram("flowchart LR\n  A --> B".into(), style(false), 100.).unwrap();
        assert!((image.width * image.height) as f32 <= MAX_PIXELS * 1.01);
        assert!(image.natural_width > image.width as f32);
    }

    #[test]
    fn an_invalid_diagram_says_why() {
        let drawn = draw_diagram("flowchart LR\n  A[Start --> B".into(), style(false), 1.);
        assert!(drawn.unwrap_err().to_string().contains("Unterminated"));
    }

    #[test]
    fn special_characters_keep_the_text_valid() {
        let svg = format!(
            "<svg xmlns='{SVG_NAMESPACE}'><text font-family='{0}'>{0}</text></svg>",
            escaped("a < b & 'c' > \"d\"\u{1}")
        );
        assert!(Tree::from_str(&svg, &Options::default()).is_ok());
    }

    #[test]
    #[ignore = "needs the fonts of Android in LOOM_ANDROID_FONTS; writes target/screenshots"]
    fn diagrams_with_the_fonts_of_android() {
        let mut fonts = fontdb::Database::new();
        load_fonts(
            &mut fonts,
            Path::new(&std::env::var("LOOM_ANDROID_FONTS").unwrap()),
        );
        let options = options(fonts);
        let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/screenshots");
        std::fs::create_dir_all(&out).unwrap();
        for (name, code) in [
            (
                "flowchart",
                "---\ntitle: The title 제목\n---\nflowchart TD\n  subgraph Client\n    \
                 A[Desktop] & B[\"<b>Android</b><br/><i>phone</i> 📱\"]\n  end\n  \
                 A & B --> C{Paired?}\n  C -->|yes| D[(Oracle)]\n  C -->|아니요| E[페어링 필요 ✓]",
            ),
            (
                "sequence",
                "sequenceDiagram\n  Client->>+Oracle: Start a codespace\n  \
                 Note over Client,Oracle: 호스트가 컨테이너를 시작\n  loop until ready\n    \
                 Oracle-->>Client: Progress\n  end\n  Oracle-->>-Client: Ready",
            ),
            (
                "class",
                "classDiagram\n  class Session {\n    +String title\n    +prompt(text) Turn\n  }\n  \
                 Session \"1\" *-- \"many\" Turn",
            ),
            (
                "pie",
                "pie title Crates\n  \"Agent\" : 45\n  \"Clients\" : 35",
            ),
        ] {
            for (theme, dark) in [("light", false), ("dark", true)] {
                let style = style(dark).try_into().unwrap();
                let started = std::time::Instant::now();
                let image = draw(code, &style, 2.75, options.clone()).unwrap();
                println!("{name} {theme}: {:?}", started.elapsed());
                let size = resvg::tiny_skia::IntSize::from_wh(image.width, image.height).unwrap();
                let pixmap = Pixmap::from_vec(image.pixels, size).unwrap();
                pixmap
                    .save_png(out.join(format!("android-{name}-{theme}.png")))
                    .unwrap();
            }
        }
    }
}
