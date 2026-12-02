use std::ops::Range;

const FIRST_LINE_CHARS: usize = 160;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Section {
    pub level: usize,
    pub title: String,
    pub bytes: Range<usize>,
    pub first_line: Option<String>,
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let level = line.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let rest = &line[level..];
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    Some((level, rest.trim().trim_end_matches('#').trim_end()))
}

fn is_fence(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("```") || line.starts_with("~~~")
}

fn short(line: &str) -> String {
    let line = line.trim();
    let line = line
        .strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))
        .unwrap_or(line);
    if line.chars().count() <= FIRST_LINE_CHARS {
        return line.to_owned();
    }
    let mut cut: String = line.chars().take(FIRST_LINE_CHARS).collect();
    cut.push('…');
    cut
}

pub(crate) fn sections(text: &str) -> Vec<Section> {
    let mut lines = Vec::new();
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        lines.push((start, line.trim_end_matches(['\n', '\r'])));
        start += line.len();
    }
    let mut heads: Vec<(usize, usize, String)> = Vec::new();
    let mut fenced = false;
    for (index, (_, line)) in lines.iter().enumerate() {
        if is_fence(line) {
            fenced = !fenced;
        } else if !fenced && let Some((level, title)) = heading(line) {
            heads.push((index, level, title.to_owned()));
        }
    }
    let first_line = |from: usize, to: usize| {
        lines[from..to]
            .iter()
            .map(|(_, line)| *line)
            .find(|line| !line.trim().is_empty())
            .map(short)
    };
    let mut sections = Vec::new();
    let first_head = heads.first().map_or(lines.len(), |(index, _, _)| *index);
    if let Some(first) = first_line(0, first_head) {
        sections.push(Section {
            level: 0,
            title: String::new(),
            bytes: 0..lines
                .get(first_head)
                .map_or(text.len(), |(start, _)| *start),
            first_line: Some(first),
        });
    }
    for (n, (index, level, title)) in heads.iter().enumerate() {
        let next_head = heads.get(n + 1).map_or(lines.len(), |(next, _, _)| *next);
        let end = heads[n + 1..]
            .iter()
            .find(|(_, other, _)| other <= level)
            .and_then(|(next, _, _)| lines.get(*next))
            .map_or(text.len(), |(start, _)| *start);
        sections.push(Section {
            level: *level,
            title: title.clone(),
            bytes: lines[*index].0..end,
            first_line: first_line(index + 1, next_head),
        });
    }
    sections
}

pub(crate) fn outline(text: &str) -> String {
    let mut out = format!(
        "The notes are {} bytes, so here are their headings with the size and first line of each section. Read a section with notes_read {{\"section\": \"<heading>\"}}, or all of the notes with notes_read {{\"all\": true}}.\n",
        text.len()
    );
    for section in sections(text) {
        let size = section.bytes.len();
        let line = if section.level == 0 {
            format!("\n(text before the first heading, {size} bytes)")
        } else {
            format!(
                "\n{} {} ({size} bytes)",
                "#".repeat(section.level),
                section.title
            )
        };
        out.push_str(&line);
        if let Some(first) = section.first_line {
            out.push_str(&format!("\n  {first}"));
        }
    }
    out
}

fn normalize(title: &str) -> String {
    title.trim().trim_start_matches('#').trim().to_lowercase()
}

pub(crate) fn find(text: &str, query: &str) -> Vec<String> {
    let query = normalize(query);
    if query.is_empty() {
        return Vec::new();
    }
    let all: Vec<Section> = sections(text)
        .into_iter()
        .filter(|section| section.level > 0)
        .collect();
    let mut found: Vec<&Section> = all
        .iter()
        .filter(|section| normalize(&section.title) == query)
        .collect();
    if found.is_empty() {
        found = all
            .iter()
            .filter(|section| normalize(&section.title).contains(&query))
            .collect();
    }
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for section in found {
        if !ranges
            .iter()
            .any(|range| range.start <= section.bytes.start && section.bytes.end <= range.end)
        {
            ranges.push(section.bytes.clone());
        }
    }
    ranges
        .into_iter()
        .map(|range| text[range].to_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTES: &str = "\
Shared facts first.

# Parser
- Status: done, merged as abc123.
## Findings
- the lexer is slow
```
# not a heading
```
# Flags
Waiting for the user.
#no-heading
";

    #[test]
    fn sections_hold_their_subsections() {
        let found: Vec<_> = sections(NOTES)
            .into_iter()
            .map(|s| (s.level, s.title, s.first_line))
            .collect();
        assert_eq!(
            found,
            [
                (0, String::new(), Some("Shared facts first.".to_owned())),
                (
                    1,
                    "Parser".into(),
                    Some("Status: done, merged as abc123.".into())
                ),
                (2, "Findings".into(), Some("the lexer is slow".into())),
                (1, "Flags".into(), Some("Waiting for the user.".into())),
            ]
        );
        let parser = &sections(NOTES)[1];
        assert!(NOTES[parser.bytes.clone()].starts_with("# Parser\n"));
        assert!(NOTES[parser.bytes.clone()].ends_with("```\n"));
    }

    #[test]
    fn the_outline_lists_headings_with_sizes_and_first_lines() {
        let outline = outline(NOTES);
        assert!(outline.starts_with(&format!("The notes are {} bytes", NOTES.len())));
        assert!(
            outline.contains("\n(text before the first heading, 21 bytes)\n  Shared facts first.")
        );
        assert!(outline.contains("\n# Parser ("));
        assert!(outline.contains("\n## Findings ("));
        assert!(outline.contains("\n# Flags (42 bytes)\n  Waiting for the user."));
        assert!(!outline.contains("not a heading"));
    }

    #[test]
    fn a_section_is_found_by_its_heading_or_a_part_of_it() {
        assert_eq!(
            find(NOTES, "# flags"),
            ["# Flags\nWaiting for the user.\n#no-heading\n"]
        );
        let parser = find(NOTES, "parser");
        assert_eq!(parser.len(), 1);
        assert!(parser[0].contains("## Findings"));
        let findings = &NOTES[NOTES.find("## Findings").unwrap()..NOTES.find("# Flags").unwrap()];
        assert_eq!(find(NOTES, "find"), [findings]);
        assert!(find(NOTES, "missing").is_empty());
        assert!(find(NOTES, " ").is_empty());
    }

    #[test]
    fn a_long_first_line_is_cut() {
        let text = format!("# A\n- {}\n", "x".repeat(200));
        let first = sections(&text)[0].first_line.clone().unwrap();
        assert_eq!(first.chars().count(), FIRST_LINE_CHARS + 1);
        assert!(first.ends_with('…'));
    }
}
