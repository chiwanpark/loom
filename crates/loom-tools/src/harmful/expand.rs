use std::collections::VecDeque;

use super::{
    Check, CommandAnalyzer, Parsed, Separator, State, Token, git_subcommand, heredoc_at, is_glob,
    is_valid_name, name_at, simple_operands, split_command_chain, unwrap_command,
};

pub(super) const UNKNOWN_TEXT: char = '\u{e000}';
pub(super) const UNKNOWN_NAME: char = '\u{e001}';

const MAX_CLOSERS: usize = 64;
const MAX_DEPTH: usize = 8;
const MAX_VALUE: usize = 4096;
const NUMERIC_VARIABLES: &[&str] = &[
    "EPOCHSECONDS",
    "EUID",
    "LINENO",
    "PPID",
    "RANDOM",
    "SECONDS",
    "UID",
];

pub(super) struct Expansion {
    pub(super) value: String,
    pub(super) end: usize,
}

pub(super) fn is_unknown(c: char) -> bool {
    c == UNKNOWN_TEXT || c == UNKNOWN_NAME
}

pub(super) fn is_all_unknown(value: &str) -> bool {
    !value.is_empty() && value.chars().all(is_unknown)
}

pub(super) fn unknown_text() -> String {
    UNKNOWN_TEXT.to_string()
}

fn unknown_name() -> String {
    UNKNOWN_NAME.to_string()
}

pub(super) fn limited(value: String) -> String {
    if value.len() > MAX_VALUE {
        unknown_text()
    } else {
        value
    }
}

pub(super) fn closing(chars: &[char], open: usize) -> Option<usize> {
    let mut closers = vec![if chars[open] == '{' { '}' } else { ')' }];
    let mut heredocs: VecDeque<(String, bool)> = VecDeque::new();
    let mut index = open + 1;
    while index < chars.len() && closers.len() <= MAX_CLOSERS {
        let c = chars[index];
        let closer = *closers.last()?;
        let quoted = closer == '"';
        let previous = chars[index - 1];
        match c {
            '\\' => index += 1,
            '"' if quoted => {
                closers.pop();
            }
            '"' => closers.push('"'),
            '\'' if !quoted => {
                if let Some(length) = chars[index + 1..].iter().position(|c| *c == '\'') {
                    index += length + 1;
                }
            }
            '(' if previous == '$' || closer == ')' => closers.push(')'),
            '{' if previous == '$' => closers.push('}'),
            '#' if closer == ')' && (previous.is_whitespace() || previous == '(') => {
                index += chars[index..].iter().position(|c| *c == '\n')?;
                continue;
            }
            '<' if closer == ')' => {
                if let Some((delimiter, end)) = heredoc_at(chars, index) {
                    heredocs.push_back(delimiter);
                    index = end;
                    continue;
                }
                if chars[index..].starts_with(&['<', '<', '<']) {
                    index += 2;
                }
            }
            '\n' if !quoted => {
                while let Some((delimiter, strip_tabs)) = heredocs.pop_front() {
                    index = heredoc_end(chars, index + 1, &delimiter, strip_tabs)?;
                }
            }
            _ if c == closer => {
                closers.pop();
                if closers.is_empty() {
                    return Some(index);
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

fn heredoc_end(
    chars: &[char],
    mut start: usize,
    delimiter: &str,
    strip_tabs: bool,
) -> Option<usize> {
    while start < chars.len() {
        let length = chars[start..]
            .iter()
            .position(|c| *c == '\n')
            .unwrap_or(chars.len() - start);
        let line: String = chars[start..start + length].iter().collect();
        let line = if strip_tabs {
            line.trim_start_matches('\t')
        } else {
            &line
        };
        if line.trim_end() == delimiter {
            return Some(start + length);
        }
        start += length + 1;
    }
    None
}

fn closing_backtick(chars: &[char], open: usize) -> Option<usize> {
    let mut index = open + 1;
    while index < chars.len() {
        match chars[index] {
            '\\' => index += 1,
            '`' => return Some(index),
            _ => {}
        }
        index += 1;
    }
    None
}

pub(super) fn substitution_end(chars: &[char], index: usize) -> Option<usize> {
    match (chars[index], chars.get(index + 1)) {
        ('$', Some('(' | '{')) => closing(chars, index + 1),
        ('`', _) => closing_backtick(chars, index),
        _ => None,
    }
}

pub(super) fn arithmetic_loop_end(chars: &[char], index: usize, before: &str) -> Option<usize> {
    let opens = chars[index..].starts_with(&['(', '(']);
    let follows_for = before.split_whitespace().next_back() == Some("for");
    if opens && follows_for {
        closing(chars, index)
    } else {
        None
    }
}

pub(super) fn unquoted(chars: &[char]) -> Vec<usize> {
    let mut positions = Vec::new();
    let mut single = false;
    let mut double = false;
    let mut index = 0;
    while index < chars.len() {
        match chars[index] {
            '\\' if !single => index += 1,
            '\'' if !double => single = !single,
            '"' if !single => double = !double,
            _ if single => {}
            _ => {
                if let Some(end) = substitution_end(chars, index) {
                    index = end;
                } else if !double {
                    positions.push(index);
                }
            }
        }
        index += 1;
    }
    positions
}

fn is_arithmetic(body: &[char]) -> bool {
    body.first() == Some(&'(') && closing(body, 0) == Some(body.len() - 1)
}

fn backtick_body(chars: &[char]) -> String {
    let mut body = String::new();
    let mut chars = chars.iter().copied().peekable();
    while let Some(c) = chars.next() {
        match chars.peek() {
            Some(next) if c == '\\' && matches!(next, '`' | '\\' | '$') => {
                body.push(*next);
                chars.next();
            }
            _ => body.push(c),
        }
    }
    body
}

fn substituted_commands(command: &str) -> Vec<String> {
    let chars: Vec<char> = command.chars().collect();
    let mut commands = Vec::new();
    let mut single = false;
    let mut double = false;
    let mut index = 0;
    while index < chars.len() {
        match chars[index] {
            '\\' if !single => index += 1,
            '\'' if !double => single = !single,
            '"' if !single => double = !double,
            '`' if !single => {
                if let Some(end) = closing_backtick(&chars, index) {
                    commands.push(backtick_body(&chars[index + 1..end]));
                    index = end;
                }
            }
            '$' if !single && chars.get(index + 1) == Some(&'(') => {
                if let Some(end) = closing(&chars, index + 1) {
                    let body = &chars[index + 2..end];
                    if !is_arithmetic(body) {
                        commands.push(body.iter().collect());
                        index = end;
                    }
                }
            }
            _ => {}
        }
        index += 1;
    }
    commands
}

pub(super) fn without_globs(token: &Token) -> String {
    if token.glob {
        token.value.replace(is_glob, &unknown_name())
    } else {
        token.value.clone()
    }
}

fn base_name(value: &str) -> String {
    let name = value.trim_end_matches('/').rsplit('/').next();
    name.unwrap_or_default()
        .replace(UNKNOWN_TEXT, &unknown_name())
}

fn directory_name(value: &str) -> String {
    let trimmed = value.trim_end_matches('/');
    match trimmed.rsplit_once('/') {
        Some(("", _)) => "/".into(),
        Some((directory, _)) => directory.to_owned(),
        None if trimmed.contains(UNKNOWN_TEXT) => unknown_text(),
        None if trimmed.is_empty() && !value.is_empty() => "/".into(),
        None => ".".into(),
    }
}

fn pattern_matches(pattern: &[char], text: &[char]) -> bool {
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if pattern.get(p) == Some(&'*') {
            star = Some((p, t));
            p += 1;
        } else if pattern.get(p).is_some_and(|c| *c == '?' || *c == text[t]) {
            p += 1;
            t += 1;
        } else if let Some((star_pattern, star_text)) = star {
            star = Some((star_pattern, star_text + 1));
            p = star_pattern + 1;
            t = star_text + 1;
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

fn trim_pattern(value: &str, operation: &str) -> Option<String> {
    let suffix = operation.starts_with('%');
    let operator = if suffix { '%' } else { '#' };
    let pattern = operation.strip_prefix(operator)?;
    let longest = pattern.starts_with(operator);
    let pattern = pattern.strip_prefix(operator).unwrap_or(pattern);
    if pattern.contains(['$', '`', '[', '(', '\\']) {
        return None;
    }
    if !suffix && longest && pattern == "*/" && !value.ends_with('/') {
        return Some(base_name(value));
    }
    let pattern: Vec<char> = pattern
        .chars()
        .filter(|c| !matches!(c, '"' | '\''))
        .collect();
    let chars: Vec<char> = value.chars().collect();
    let has_unknown = value.contains(is_unknown);
    let mut lengths: Vec<usize> = (0..=chars.len()).collect();
    if longest {
        lengths.reverse();
    }
    let found = lengths.into_iter().find_map(|length| {
        let (kept, removed) = if suffix {
            chars.split_at(chars.len() - length)
        } else {
            let (removed, kept) = chars.split_at(length);
            (kept, removed)
        };
        pattern_matches(&pattern, removed).then_some((kept, removed))
    });
    match found {
        Some((kept, removed)) => {
            let exact = !removed.iter().copied().any(is_unknown) && (suffix || !longest);
            let is_directory = suffix && pattern == ['/', '*'];
            (!has_unknown || exact || is_directory).then(|| kept.iter().collect())
        }
        None => (suffix || !has_unknown).then(|| value.to_owned()),
    }
}

pub(super) fn loop_values(header: &str, tokens: &[Token]) -> Option<(String, Vec<String>)> {
    let first = tokens.get(1)?;
    let is_arithmetic = header
        .strip_prefix("for")
        .is_some_and(|rest| rest.trim_start().starts_with("(("));
    if is_arithmetic {
        let chars: Vec<char> = first.value.chars().collect();
        let name: String = chars[..name_at(&chars, 0)].iter().collect();
        return (!name.is_empty()).then(|| (name, vec![unknown_name()]));
    }
    if !is_valid_name(&first.value) {
        return None;
    }
    let mut values: Vec<String> = Vec::new();
    if tokens.get(2).is_some_and(|token| token.value == "in") {
        for token in &tokens[3..] {
            let value = without_braces(&without_globs(token));
            if value.contains(char::is_whitespace) {
                values.extend(value.split_whitespace().map(str::to_owned));
            }
            values.push(value);
        }
    }
    if values.is_empty() {
        values.push(unknown_text());
    }
    Some((first.value.clone(), values))
}

fn without_braces(word: &str) -> String {
    let Some((head, rest)) = word.split_once('{') else {
        return word.to_owned();
    };
    let is_range = |inner: &str| {
        inner.contains("..")
            && inner
                .split("..")
                .all(|end| !end.is_empty() && end.chars().all(|c| c.is_ascii_alphanumeric()))
    };
    match rest.split_once('}') {
        Some((inner, tail)) if is_range(inner) && !tail.contains('{') => {
            format!("{head}{UNKNOWN_NAME}{tail}")
        }
        _ => unknown_text(),
    }
}

pub(super) fn summary(values: &[String]) -> String {
    let names = values.iter().all(|value| {
        !value.is_empty() && !value.starts_with('.') && !value.contains(['/', UNKNOWN_TEXT])
    });
    if names {
        unknown_name()
    } else {
        unknown_text()
    }
}

impl State {
    fn nested(&self) -> Option<Self> {
        (self.depth < MAX_DEPTH).then(|| Self {
            depth: self.depth + 1,
            ..self.clone()
        })
    }
}

impl CommandAnalyzer {
    fn lookup(&self, name: &str, state: &State) -> Option<String> {
        if let Some(value) = state.variables.get(name) {
            return Some(value.clone());
        }
        if name == "PWD" {
            return Some(state.cwd.to_string_lossy().into_owned());
        }
        if NUMERIC_VARIABLES.contains(&name) {
            return Some(unknown_name());
        }
        self.env.get(name).cloned()
    }

    pub(super) fn value_of(&self, name: &str, state: &State) -> String {
        self.lookup(name, state).unwrap_or_else(unknown_text)
    }

    pub(super) fn expand_variable(&self, chars: &[char], index: usize, state: &State) -> Expansion {
        let next = chars.get(index + 1).copied();
        let expansion = |value: String, end| Expansion { value, end };
        match next {
            Some(open @ ('(' | '{')) => {
                let Some(end) = closing(chars, index + 1) else {
                    return expansion(unknown_text(), index + 1);
                };
                let body = &chars[index + 2..end];
                let value = if open == '{' {
                    self.expand_parameter(body, state)
                } else if is_arithmetic(body) {
                    unknown_name()
                } else {
                    self.capture(&body.iter().collect::<String>(), state)
                };
                return expansion(value, end);
            }
            Some('\'' | '"') => return expansion(unknown_text(), index),
            Some('?' | '#' | '$' | '!') => return expansion(unknown_name(), index + 1),
            Some(c) if c.is_ascii_digit() || "@*-".contains(c) => {
                return expansion(unknown_text(), index + 1);
            }
            _ => {}
        }
        let length = name_at(chars, index + 1);
        if length == 0 {
            return expansion("$".into(), index);
        }
        let name: String = chars[index + 1..=index + length].iter().collect();
        expansion(self.value_of(&name, state), index + length)
    }

    pub(super) fn expand_backticks(
        &self,
        chars: &[char],
        index: usize,
        state: &State,
    ) -> Expansion {
        match closing_backtick(chars, index) {
            Some(end) => Expansion {
                value: self.capture(&backtick_body(&chars[index + 1..end]), state),
                end,
            },
            None => Expansion {
                value: unknown_text(),
                end: index,
            },
        }
    }

    fn expand_parameter(&self, body: &[char], state: &State) -> String {
        if body.first() == Some(&'#') && body.len() > 1 {
            return unknown_name();
        }
        let length = name_at(body, 0);
        if length == 0 {
            return unknown_text();
        }
        let name: String = body[..length].iter().collect();
        let operation: String = body[length..].iter().collect();
        let value = self.lookup(&name, state);
        let (colon, rest) = match operation.strip_prefix(':') {
            Some(rest) => (true, rest),
            None => (false, operation.as_str()),
        };
        match rest.chars().next() {
            None if !colon => value.unwrap_or_else(unknown_text),
            Some('?') => value.unwrap_or_else(unknown_text),
            Some('-' | '=') => match value {
                Some(value) if !(colon && value.is_empty()) => value,
                _ => self.expand_word(&rest[1..], state),
            },
            Some('%' | '#') if !colon => value
                .filter(|value| value.len() <= MAX_VALUE)
                .and_then(|value| trim_pattern(&value, rest))
                .unwrap_or_else(unknown_text),
            _ => unknown_text(),
        }
    }

    fn expand_word(&self, word: &str, state: &State) -> String {
        let Some(state) = state.nested() else {
            return unknown_text();
        };
        self.tokens(word, &state)
            .iter()
            .map(without_globs)
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub(super) fn check_substitutions(&self, command: &str, state: &State) -> Check {
        for body in substituted_commands(command) {
            let Some(state) = state.nested() else {
                return Err("The command has too many nested substitutions to check.".into());
            };
            self.run(&body, state)?;
        }
        Ok(())
    }

    fn capture(&self, body: &str, state: &State) -> String {
        state
            .nested()
            .and_then(|state| self.captured(body, state))
            .map_or_else(unknown_text, limited)
    }

    fn captured(&self, body: &str, mut state: State) -> Option<String> {
        let mut output = None;
        for segment in split_command_chain(body) {
            let command = unwrap_command(&self.tokens(&segment.command, &state))?;
            match segment.before {
                Some(Separator::Or) => {
                    let stops = ["exit", "return", "true", ":"].contains(&command.name.as_str());
                    if !stops && (output.is_none() || self.output(&command, &state) != output) {
                        return None;
                    }
                }
                Some(Separator::Pipe | Separator::Background) => return None,
                _ if output.is_some() => return None,
                _ if command.name == "cd" => state.cwd = self.cd_target(&command, &state.cwd)?,
                _ => output = Some(self.output(&command, &state)?),
            }
        }
        output
    }

    fn output(&self, command: &Parsed, state: &State) -> Option<String> {
        let args = command.args.as_slice();
        let operands: Vec<String> = simple_operands(args).iter().map(without_globs).collect();
        let located = |path: &str| {
            self.locate(path, &state.cwd)
                .map(|path| path.to_string_lossy().into_owned())
        };
        match (command.name.as_str(), operands.as_slice()) {
            ("pwd", _) => Some(state.cwd.to_string_lossy().into_owned()),
            ("echo", _) => {
                let words = match args {
                    [first, rest @ ..] if first.value == "-n" => rest,
                    _ => args,
                };
                let words: Vec<String> = words.iter().map(without_globs).collect();
                let text = words.join(" ");
                (!text.starts_with('-') && !text.contains('\\')).then_some(text)
            }
            ("basename", [path]) if args.len() == 1 => Some(base_name(path)),
            ("basename", [path, suffix]) if args.len() == 2 => {
                let name = base_name(path);
                Some(name.strip_suffix(suffix.as_str()).unwrap_or(&name).into())
            }
            ("dirname", [path]) => Some(directory_name(path)),
            ("realpath", [path]) if args.len() == 1 => located(path),
            ("readlink", [path]) if args.iter().any(|arg| arg.value == "-f") => located(path),
            ("date" | "hostname" | "id" | "nproc" | "seq" | "uname" | "whoami", _) => {
                let is_name = !args
                    .iter()
                    .any(|arg| arg.value.contains(['/', UNKNOWN_TEXT]));
                is_name.then(unknown_name)
            }
            ("mktemp", _) => self.temporary_path(args, state),
            ("git", [first, ..]) if args[0].value == *first => {
                let (name, args) = git_subcommand(args)?;
                let args: Vec<&str> = args.iter().map(|arg| arg.value.as_str()).collect();
                match (name.as_str(), args.as_slice()) {
                    ("rev-parse", ["--show-toplevel"]) => state
                        .cwd
                        .ancestors()
                        .find(|directory| directory.join(".git").exists())
                        .map(|directory| directory.to_string_lossy().into_owned()),
                    ("rev-parse", ["HEAD"] | ["--short", "HEAD"]) => Some(unknown_name()),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn temporary_path(&self, args: &[Token], state: &State) -> Option<String> {
        let mut directory = None;
        let mut template = None;
        let mut temporary = false;
        let mut args = args.iter().map(|arg| arg.value.as_str());
        while let Some(arg) = args.next() {
            if let Some(value) = arg.strip_prefix("--tmpdir=") {
                directory = Some(value.to_owned());
            } else if arg == "--tmpdir" {
                temporary = true;
            } else if arg == "--suffix" {
                args.next();
            } else if arg.starts_with("--") {
                continue;
            } else if let Some(flags) = arg.strip_prefix('-') {
                match flags.split_once('p') {
                    Some((_, "")) => directory = Some(args.next()?.to_owned()),
                    Some(_) => return None,
                    None => temporary |= flags.contains('t'),
                }
            } else {
                template = Some(arg.to_owned());
            }
        }
        if directory.is_none() && !temporary && template.is_some() {
            return template;
        }
        let directory = directory
            .or_else(|| self.lookup("TMPDIR", state))
            .filter(|directory| !directory.is_empty())
            .unwrap_or_else(|| "/tmp".into());
        let name = template.unwrap_or_else(unknown_name);
        Some(format!("{directory}/{name}"))
    }
}
