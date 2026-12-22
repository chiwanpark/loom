use std::path::Path;
use std::sync::Arc;

use gpui::{Image, ImageFormat, ImageSource};
use loom_client::proto::TEMP_DIR;

use crate::ui::media_view::{MediaKind, media_kind};

pub fn is_markdown(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').is_some_and(|(_, extension)| {
        matches!(
            extension.to_ascii_lowercase().as_str(),
            "md" | "markdown" | "mdown" | "mkd" | "mkdn" | "mdwn"
        )
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Url(String),
    File(String),
}

pub fn target(file: &str, url: &str) -> Option<Target> {
    let url = url.trim();
    if let Some(rest) = url.strip_prefix("//") {
        return Some(Target::Url(format!("https://{rest}")));
    }
    if let Some((scheme, _)) = url.split_once(':')
        && is_scheme(scheme)
    {
        return matches!(
            scheme.to_ascii_lowercase().as_str(),
            "http" | "https" | "mailto"
        )
        .then(|| Target::Url(url.to_string()));
    }
    let path = url.split(['#', '?']).next().unwrap_or_default();
    if path.is_empty() {
        return None;
    }
    let path = percent_encoding::percent_decode_str(path)
        .decode_utf8()
        .ok()?;
    let mut parts: Vec<&str> = Vec::new();
    if !path.starts_with('/') {
        parts.extend(file.split('/').filter(|part| !part.is_empty()));
        parts.pop();
    }
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    if parts.is_empty() {
        return None;
    }
    let path = parts.join("/");
    if !file.starts_with('/') {
        return Some(Target::File(path));
    }
    let path = format!("/{path}");
    Path::new(&path)
        .starts_with(TEMP_DIR)
        .then_some(Target::File(path))
}

fn is_scheme(text: &str) -> bool {
    let mut chars = text.chars();
    text.len() > 1
        && chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

pub fn data_image(url: &str) -> Option<ImageSource> {
    let data = data_url::DataUrl::process(url).ok()?;
    let mime = data.mime_type();
    let format = ImageFormat::from_mime_type(&format!("{}/{}", mime.type_, mime.subtype))?;
    let (bytes, _) = data.decode_to_vec().ok()?;
    Some(ImageSource::Image(Arc::new(Image::from_bytes(
        format, bytes,
    ))))
}

pub fn image_format(path: &str) -> Option<ImageFormat> {
    if path.to_ascii_lowercase().ends_with(".svg") {
        return Some(ImageFormat::Svg);
    }
    match media_kind(path)? {
        MediaKind::Image(format) => Some(format),
        MediaKind::Pdf => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str) -> Option<Target> {
        Some(Target::File(path.into()))
    }

    #[test]
    fn markdown_files_are_known_by_their_extension() {
        assert!(is_markdown("README.md"));
        assert!(is_markdown("doc/Guide.MARKDOWN"));
        assert!(!is_markdown("md"));
        assert!(!is_markdown("notes.mdx"));
        assert!(!is_markdown("src/md/lib.rs"));
    }

    #[test]
    fn links_go_to_web_pages_or_workspace_files() {
        assert_eq!(
            target("doc/a.md", "https://example.com/x"),
            Some(Target::Url("https://example.com/x".into()))
        );
        assert_eq!(
            target("a.md", "mailto:me@example.com"),
            Some(Target::Url("mailto:me@example.com".into()))
        );
        assert_eq!(
            target("a.md", "//example.com/x"),
            Some(Target::Url("https://example.com/x".into()))
        );
        assert_eq!(target("a.md", "file:///etc/passwd"), None);
        assert_eq!(target("a.md", "javascript:alert(1)"), None);
        assert_eq!(target("doc/a.md", "b.md"), file("doc/b.md"));
        assert_eq!(target("doc/a.md", "./b.md#usage"), file("doc/b.md"));
        assert_eq!(
            target("doc/a.md", "../src/main.rs?plain=1"),
            file("src/main.rs")
        );
        assert_eq!(target("doc/a.md", "/LICENSE"), file("LICENSE"));
        assert_eq!(target("doc/a.md", "my%20file.md"), file("doc/my file.md"));
        assert_eq!(target("a.md", "c:/x.md"), file("c:/x.md"));
        assert_eq!(target("doc/a.md", "#usage"), None);
        assert_eq!(target("doc/a.md", "../../etc/passwd"), None);
        assert_eq!(target("doc/a.md", ".."), None);
        assert_eq!(target("/tmp/doc/a.md", "b.png"), file("/tmp/doc/b.png"));
        assert_eq!(target("/tmp/doc/a.md", "../b.md"), file("/tmp/b.md"));
        assert_eq!(target("/tmp/doc/a.md", "/tmp/b.md"), file("/tmp/b.md"));
        assert_eq!(target("/tmp/a.md", "../etc/passwd"), None);
        assert_eq!(target("/tmp/a.md", "/etc/passwd"), None);
    }

    #[test]
    fn images_are_read_from_data_urls_and_known_by_their_extension() {
        assert!(data_image("data:image/png;base64,iVBORw0KGgo=").is_some());
        assert!(data_image("data:text/plain;base64,aGVsbG8=").is_none());
        assert_eq!(image_format("logo.SVG"), Some(ImageFormat::Svg));
        assert_eq!(image_format("a/b.png"), Some(ImageFormat::Png));
        assert_eq!(image_format("a.pdf"), None);
        assert_eq!(image_format("a.txt"), None);
    }
}
