use super::expand::unquoted;
use super::{State, name_at};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Block {
    If,
    Loop,
    Case,
    Group,
    Subshell,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Word {
    Open(Block),
    Function,
    Then,
    Elif,
    Else,
    Close(Block),
    Other,
}

struct Frame {
    block: Block,
    entry: Vec<State>,
    finished: Vec<State>,
    always_runs: bool,
    in_branch: bool,
}

pub(super) struct Flow {
    pub(super) states: Vec<State>,
    frames: Vec<Frame>,
}

fn control_word(command: &str) -> Option<(Word, &str)> {
    let command = command.trim_start();
    if let Some(rest) = command.strip_prefix('(') {
        return Some((Word::Open(Block::Subshell), rest));
    }
    if let Some(rest) = function_body(command) {
        return Some((Word::Function, rest));
    }
    let end = command
        .find(|c: char| c.is_whitespace() || "()<>".contains(c))
        .unwrap_or(command.len());
    let (word, rest) = command.split_at(end);
    let word = match word {
        "if" => Word::Open(Block::If),
        "then" => Word::Then,
        "elif" => Word::Elif,
        "else" => Word::Else,
        "fi" => Word::Close(Block::If),
        "while" | "until" => Word::Open(Block::Loop),
        "done" => Word::Close(Block::Loop),
        "case" => Word::Open(Block::Case),
        "esac" => Word::Close(Block::Case),
        "{" => Word::Open(Block::Group),
        "}" => Word::Close(Block::Group),
        "do" | "!" => Word::Other,
        _ => return None,
    };
    Some((word, rest))
}

fn function_body(command: &str) -> Option<&str> {
    let (keyword, rest) = match command.strip_prefix("function ") {
        Some(rest) => (true, rest.trim_start()),
        None => (false, command),
    };
    let end = rest
        .find(|c: char| c.is_whitespace() || "(){}<>$'\"=".contains(c))
        .unwrap_or(rest.len());
    let (name, rest) = rest.split_at(end);
    let rest = rest.trim_start();
    let after_parens = rest
        .strip_prefix('(')
        .and_then(|rest| rest.trim_start().strip_prefix(')'));
    if name.is_empty() || !(keyword || after_parens.is_some()) {
        return None;
    }
    let rest = after_parens.unwrap_or(rest).trim_start();
    rest.strip_prefix('{')
}

fn case_branch(command: &str) -> Option<(&str, &str)> {
    let chars: Vec<char> = command.chars().collect();
    let paren = unquoted(&chars)
        .into_iter()
        .find(|index| matches!(chars[*index], '(' | ')'))?;
    if chars[paren] == '(' {
        return None;
    }
    let offset: usize = chars[..paren].iter().map(|c| c.len_utf8()).sum();
    Some((&command[..offset], &command[offset + 1..]))
}

pub(super) fn paren_balance(command: &str) -> i32 {
    let chars: Vec<char> = command.chars().collect();
    unquoted(&chars)
        .into_iter()
        .map(|index| match chars[index] {
            '(' => 1,
            ')' => -1,
            _ => 0,
        })
        .sum()
}

pub(super) fn is_for(command: &str) -> bool {
    let chars: Vec<char> = command.chars().collect();
    let word: String = chars[..name_at(&chars, 0)].iter().collect();
    word == "for" || word == "select"
}

pub(super) fn add_states(states: &mut Vec<State>, others: impl IntoIterator<Item = State>) {
    for state in others {
        if !states.contains(&state) {
            states.push(state);
        }
    }
}

impl Flow {
    pub(super) fn new(state: State) -> Self {
        Self {
            states: vec![state],
            frames: Vec::new(),
        }
    }

    pub(super) fn open(&mut self, block: Block, always_runs: bool) {
        self.frames.push(Frame {
            block,
            entry: self.states.clone(),
            finished: Vec::new(),
            always_runs,
            in_branch: false,
        });
    }

    pub(super) fn close(&mut self, block: Block) {
        let Some(frame) = self.frames.pop_if(|frame| frame.block == block) else {
            return;
        };
        if block == Block::Subshell {
            self.states = frame.entry;
            return;
        }
        add_states(&mut self.states, frame.finished);
        if !frame.always_runs {
            add_states(&mut self.states, frame.entry);
        }
    }

    fn top(&mut self, block: Block) -> Option<&mut Frame> {
        self.frames.last_mut().filter(|frame| frame.block == block)
    }

    fn next_branch(&mut self, block: Block, last: bool) {
        let mut states = std::mem::take(&mut self.states);
        if let Some(frame) = self.top(block) {
            let entry = frame.entry.clone();
            if frame.in_branch {
                add_states(&mut frame.finished, states);
            }
            frame.in_branch = true;
            frame.always_runs |= last;
            states = entry;
        }
        self.states = states;
    }

    pub(super) fn enter<'a>(&mut self, command: &'a str) -> (&'a str, bool) {
        let mut rest = command;
        let mut opened = false;
        loop {
            if let Some((word, after)) = control_word(rest) {
                rest = after;
                match word {
                    Word::Open(block) => {
                        self.open(block, matches!(block, Block::Group | Block::Subshell));
                        opened = true;
                    }
                    Word::Function => {
                        self.open(Block::Group, false);
                        opened = true;
                    }
                    Word::Then => {
                        let states = self.states.clone();
                        if let Some(frame) = self.top(Block::If) {
                            frame.entry = states;
                            frame.in_branch = true;
                        }
                    }
                    Word::Elif => self.next_branch(Block::If, false),
                    Word::Else => self.next_branch(Block::If, true),
                    Word::Close(block) => self.close(block),
                    Word::Other => {}
                }
                continue;
            }
            if self.top(Block::Case).is_some()
                && let Some((pattern, after)) = case_branch(rest)
            {
                let pattern = pattern.split_whitespace().next_back();
                self.next_branch(Block::Case, pattern == Some("*"));
                rest = after;
                opened = true;
                continue;
            }
            return (rest.trim_start(), opened);
        }
    }
}
