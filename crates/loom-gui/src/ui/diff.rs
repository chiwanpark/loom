use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AsyncApp, Context, Entity, FocusHandle, Focusable, FontWeight,
    InteractiveElement, IntoElement, ListAlignment, ListHorizontalSizingBehavior, ListOffset,
    ListState, MouseDownEvent, ParentElement, Pixels, Render, ScrollEvent, SharedString, Styled,
    Subscription, UniformListScrollHandle, Window, div, list, point, prelude::FluentBuilder, px,
    uniform_list,
};
use gpui_component::scroll::{ScrollableElement, ScrollbarAxis, ScrollbarHandle};
use gpui_component::{ActiveTheme, h_flex, v_flex};
use loom_client::proto::{
    FileChange as GitChange, FileDiff, SessionId, SessionInfo, WorkspaceChanges,
};
use unicode_width::UnicodeWidthChar;

use crate::changes::{
    DiffLine, DiffLineKind, FileChange, change_lines, diff_lines, display_path, session_changes,
};
use crate::conversation::{Conversation, short_id};
use crate::layout::SavedTab;
use crate::state::AgentConnection;
use crate::ui::file_view::wrap_button;
use crate::ui::workspace::ToggleLineWrap;

const ROW_HEIGHT: f32 = 20.;
/// How far past the visible rows the wrapping list lays out, so rows don't
/// pop in while scrolling.
const OVERDRAW: f32 = 400.;
/// Spaces a tab is shown as.
const TAB_WIDTH: usize = 4;
const MAX_LOADS: usize = 4;
const MAX_PLACEHOLDERS: usize = 200;
const SCROLLBAR_WIDTH: f32 = 16.;

/// What a diff view shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiffKind {
    /// The changes that a session made to a file.
    Session,
    /// The uncommitted changes of a file, against `HEAD`.
    Uncommitted,
    /// The changes of a file in the branch's commits since its base.
    Committed,
}

type SectionKey = (DiffKind, PathBuf);

struct Section {
    kind: DiffKind,
    path: PathBuf,
    relative: String,
    old_path: Option<String>,
    added: usize,
    removed: usize,
    lines: Option<Vec<DiffLine>>,
    widest: usize,
    error: Option<String>,
    fresh: bool,
    loading: bool,
}

impl Section {
    fn git(kind: DiffKind, path: PathBuf, change: &GitChange) -> Self {
        Self {
            kind,
            path,
            relative: change.path.clone(),
            old_path: change.old_path.clone(),
            added: 0,
            removed: 0,
            lines: None,
            widest: 0,
            error: None,
            fresh: false,
            loading: false,
        }
    }

    fn session(change: &FileChange, relative: String) -> Self {
        let mut section = Self {
            kind: DiffKind::Session,
            path: change.path.clone(),
            relative,
            old_path: None,
            added: change.added,
            removed: change.removed,
            lines: None,
            widest: 0,
            error: None,
            fresh: true,
            loading: false,
        };
        section.set_lines(change_lines(change));
        section
    }

    fn key(&self) -> SectionKey {
        (self.kind, self.path.clone())
    }

    fn is(&self, key: &SectionKey) -> bool {
        self.kind == key.0 && self.path == key.1
    }

    fn label(&self) -> String {
        match &self.old_path {
            Some(old) => format!("{old} → {}", self.relative),
            None => self.relative.clone(),
        }
    }

    fn set_lines(&mut self, lines: Vec<DiffLine>) {
        self.widest = widest_line(&lines);
        self.lines = Some(lines);
    }

    fn body_len(&self) -> usize {
        match &self.lines {
            Some(lines) => lines.len(),
            None if self.error.is_some() => 1,
            None => (self.added + self.removed).clamp(1, MAX_PLACEHOLDERS),
        }
    }

    fn placeholder(&self, line: usize) -> String {
        match &self.error {
            _ if line > 0 => String::new(),
            Some(error) => format!("Could not load the diff: {error}"),
            None => "Loading…".into(),
        }
    }
}

enum Row {
    Heading(SharedString),
    File(usize),
    Line(usize, usize),
}

struct Anchor {
    key: SectionKey,
    line: Option<usize>,
    rows_below_top: usize,
}

struct SessionSource {
    conversation: Entity<Conversation>,
    revision: Option<u64>,
    _subscription: Subscription,
}

pub struct DiffView {
    connection: Entity<AgentConnection>,
    directory: Option<String>,
    root: PathBuf,
    session: Option<SessionId>,
    source: Option<SessionSource>,
    listing: Option<Rc<WorkspaceChanges>>,
    listing_loading: bool,
    error: Option<String>,
    sections: Vec<Section>,
    headings: Vec<(usize, SharedString)>,
    rows: Vec<Row>,
    starts: Vec<usize>,
    loads: usize,
    waiting: bool,
    target: Option<SectionKey>,
    focus: FocusHandle,
    /// Whether long lines wrap. Unwrapped lines are shown by `scroll`, which
    /// needs rows of one height and scrolls sideways; wrapped ones by `list`,
    /// which measures each row.
    wrap: bool,
    scroll: UniformListScrollHandle,
    list: ListState,
    /// The line that takes the most columns, which sets how far unwrapped
    /// lines scroll sideways.
    widest: usize,
    _subscription: Subscription,
}

impl DiffView {
    pub fn new(
        connection: Entity<AgentConnection>,
        directory: Option<String>,
        session: Option<SessionId>,
        wrap: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let root = connection.read(cx).directory_root(directory.as_deref());
        let subscription = cx.observe(&connection, |this, _, cx| this.sync_listing(cx));
        Self {
            connection,
            directory,
            root,
            session,
            source: None,
            listing: None,
            listing_loading: false,
            error: None,
            sections: Vec::new(),
            headings: Vec::new(),
            rows: Vec::new(),
            starts: Vec::new(),
            loads: 0,
            waiting: false,
            target: None,
            focus: cx.focus_handle(),
            wrap,
            scroll: UniformListScrollHandle::new(),
            list: ListState::new(0, ListAlignment::Top, px(OVERDRAW)),
            widest: 0,
            _subscription: subscription,
        }
    }

    pub fn root(&self) -> &PathBuf {
        &self.root
    }

    fn session_info<'a>(&self, cx: &'a App) -> Option<&'a SessionInfo> {
        let conn = self.connection.read(cx);
        let here = |session: &&SessionInfo| {
            !session.archived && conn.directory_root(Some(&session.directory)) == self.root
        };
        conn.sessions
            .iter()
            .filter(here)
            .find(|session| Some(&session.id) == self.session.as_ref())
            .or_else(|| conn.sessions.iter().find(here))
    }

    pub fn session_id(&self, cx: &App) -> Option<SessionId> {
        self.session_info(cx).map(|session| session.id.clone())
    }

    pub fn title(&self, cx: &App) -> String {
        let directory = match self.root.file_name() {
            Some(name) => name.to_string_lossy().into_owned(),
            None => self.root.display().to_string(),
        };
        match self.session_info(cx) {
            Some(session) => {
                let name = session
                    .title
                    .clone()
                    .unwrap_or_else(|| short_id(&session.id.0));
                format!("{directory} · {name}")
            }
            None => directory,
        }
    }

    /// How to open this view again after a restart.
    pub fn saved_tab(&self) -> SavedTab {
        SavedTab::Changes {
            directory: self.directory.clone(),
            session: self.session.as_ref().map(|session| session.0.clone()),
            of_session: self.source.is_some(),
        }
    }

    pub fn show_git(&mut self, session: Option<SessionId>, cx: &mut Context<Self>) {
        self.session = session;
        if self.source.take().is_some() {
            self.update_rows(|this| this.sections.clear());
        }
        self.reload(cx);
    }

    pub fn show_session(&mut self, conversation: Entity<Conversation>, cx: &mut Context<Self>) {
        self.session = Some(conversation.read(cx).info.id.clone());
        if self
            .source
            .as_ref()
            .is_some_and(|source| source.conversation == conversation)
        {
            return;
        }
        let subscription = cx.observe(&conversation, |this, _, cx| this.refresh_session(cx));
        self.source = Some(SessionSource {
            conversation,
            revision: None,
            _subscription: subscription,
        });
        self.listing = None;
        self.error = None;
        self.refresh_session(cx);
    }

    pub fn reveal(&mut self, kind: DiffKind, path: PathBuf, cx: &mut Context<Self>) {
        self.target = Some((kind, path));
        if let Some(row) = self.target_row() {
            self.set_top(row, px(0.));
        }
        cx.notify();
    }

    pub fn current_file(&self) -> Option<(DiffKind, &PathBuf)> {
        let target = self
            .target
            .as_ref()
            .and_then(|key| self.sections.iter().find(|section| section.is(key)));
        let top = self.top().0;
        target
            .or_else(|| {
                self.rows.iter().skip(top).find_map(|row| match row {
                    Row::Heading(_) => None,
                    Row::File(section) | Row::Line(section, _) => self.sections.get(*section),
                })
            })
            .map(|section| (section.kind, &section.path))
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        if self.source.is_some() {
            return;
        }
        for section in &mut self.sections {
            if section.kind != DiffKind::Committed || section.error.is_some() {
                section.fresh = false;
            }
        }
        cx.notify();
        let connection = self.connection.clone();
        if connection.read(cx).git_root() == self.root {
            connection.update(cx, |conn, cx| conn.refresh_changes(cx));
            self.sync_listing(cx);
            return;
        }
        if self.listing_loading {
            return;
        }
        self.listing_loading = true;
        let task = connection
            .read(cx)
            .workspace_changes(self.directory.clone());
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.listing_loading = false;
                match result {
                    Some(Ok(changes)) => this.apply_listing(Some(Rc::new(changes)), None, cx),
                    Some(Err(err)) => this.apply_listing(None, Some(err.to_string()), cx),
                    None => {}
                }
            });
        })
        .detach();
    }

    fn sync_listing(&mut self, cx: &mut Context<Self>) {
        let conn = self.connection.read(cx);
        if conn.git_root() == self.root {
            let (changes, error) = (conn.git.changes.clone(), conn.git.error.clone());
            self.apply_listing(changes, error, cx);
        }
    }

    fn apply_listing(
        &mut self,
        changes: Option<Rc<WorkspaceChanges>>,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.source.is_some() {
            return;
        }
        if self.error != error {
            self.error = error;
            cx.notify();
        }
        let Some(changes) = changes else {
            return;
        };
        if self.listing.as_ref() == Some(&changes) {
            return;
        }
        let commits_moved = self
            .listing
            .as_ref()
            .is_none_or(|old| commit_range(old) != commit_range(&changes));
        self.listing = Some(changes.clone());
        self.update_rows(|this| this.set_listing(&changes, commits_moved));
        cx.notify();
    }

    fn set_listing(&mut self, changes: &WorkspaceChanges, commits_moved: bool) {
        let mut old: HashMap<SectionKey, Section> = std::mem::take(&mut self.sections)
            .into_iter()
            .map(|section| (section.key(), section))
            .collect();
        let root = self.root.clone();
        let mut sections = |kind: DiffKind, files: &[GitChange]| -> Vec<Section> {
            files
                .iter()
                .map(|change| {
                    let path = root.join(&change.path);
                    let mut section = old
                        .remove(&(kind, path.clone()))
                        .filter(|section| section.old_path == change.old_path)
                        .unwrap_or_else(|| Section::git(kind, path, change));
                    section.added = change.added as usize;
                    section.removed = change.removed as usize;
                    if kind == DiffKind::Committed && commits_moved {
                        section.fresh = false;
                    }
                    section
                })
                .collect()
        };
        let truncated =
            |count: usize| SharedString::from(format!("Showing the first {count} files."));
        self.sections = sections(DiffKind::Uncommitted, &changes.files);
        self.headings.clear();
        let committed = changes
            .committed
            .as_ref()
            .filter(|committed| !committed.files.is_empty());
        if committed.is_some() && !self.sections.is_empty() {
            self.headings.push((0, "Uncommitted".into()));
        }
        if changes.truncated {
            let count = self.sections.len();
            self.headings.push((count, truncated(count)));
        }
        if let Some(committed) = committed {
            let heading = format!("Committed since {}", committed.base);
            self.headings.push((self.sections.len(), heading.into()));
            self.sections
                .extend(sections(DiffKind::Committed, &committed.files));
            if committed.truncated {
                self.headings
                    .push((self.sections.len(), truncated(committed.files.len())));
            }
        }
    }

    fn refresh_session(&mut self, cx: &mut Context<Self>) {
        let Some(source) = &mut self.source else {
            return;
        };
        let conversation = source.conversation.read(cx);
        if source.revision == Some(conversation.changes_revision) {
            return;
        }
        source.revision = Some(conversation.changes_revision);
        let workspace = &self.connection.read(cx).info.workspace;
        let sections = session_changes(&conversation.items)
            .iter()
            .map(|change| Section::session(change, display_path(&change.path, workspace)))
            .collect();
        self.update_rows(|this| {
            this.headings.clear();
            this.sections = sections;
        });
        cx.notify();
    }

    fn load(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(section) = self.sections.get_mut(ix) else {
            return;
        };
        if section.fresh || section.loading {
            return;
        }
        if self.loads >= MAX_LOADS {
            self.waiting = true;
            return;
        }
        section.fresh = true;
        section.loading = true;
        self.loads += 1;
        let key = section.key();
        let task = self.connection.read(cx).file_diff(
            self.directory.clone(),
            section.relative.clone(),
            section.old_path.clone(),
            section.kind == DiffKind::Committed,
        );
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| this.finish_load(&key, result, cx));
        })
        .detach();
    }

    fn finish_load(
        &mut self,
        key: &SectionKey,
        result: Option<loom_client::Result<FileDiff>>,
        cx: &mut Context<Self>,
    ) {
        self.loads -= 1;
        if std::mem::take(&mut self.waiting) {
            cx.notify();
        }
        let Some(ix) = self.sections.iter().position(|section| section.is(key)) else {
            return;
        };
        self.sections[ix].loading = false;
        match result {
            Some(Ok(diff)) => {
                let mut lines = diff_lines(&diff.diff);
                if diff.truncated {
                    lines.push(note("The diff is too large and was truncated."));
                }
                let section = &self.sections[ix];
                if section.error.is_none() && section.lines.as_ref() == Some(&lines) {
                    return;
                }
                self.update_rows(|this| {
                    this.sections[ix].error = None;
                    this.sections[ix].set_lines(lines);
                });
            }
            Some(Err(err)) => {
                let error = Some(err.to_string());
                if self.sections[ix].error == error {
                    return;
                }
                self.update_rows(|this| this.sections[ix].error = error);
            }
            None => return,
        }
        cx.notify();
    }

    fn update_rows(&mut self, change: impl FnOnce(&mut Self)) {
        let anchor = self.anchor();
        let (top, inset) = self.top();
        change(self);
        self.build_rows();
        if let Some(row) = self.target_row() {
            self.set_top(row, px(0.));
            return;
        }
        let row = anchor.and_then(|anchor| {
            let ix = self
                .sections
                .iter()
                .position(|section| section.is(&anchor.key))?;
            let line = anchor
                .line
                .map_or(0, |line| (line + 1).min(self.sections[ix].body_len()));
            (self.starts[ix] + line).checked_sub(anchor.rows_below_top)
        });
        self.set_top(row.unwrap_or(top), inset);
    }

    fn build_rows(&mut self) {
        let mut rows = Vec::new();
        let mut starts = Vec::with_capacity(self.sections.len());
        let mut widest = (0, 0);
        let mut headings = self.headings.iter().peekable();
        for (ix, section) in self.sections.iter().enumerate() {
            while let Some((_, text)) = headings.next_if(|(before, _)| *before <= ix) {
                rows.push(Row::Heading(text.clone()));
            }
            let start = rows.len();
            starts.push(start);
            rows.push(Row::File(ix));
            rows.extend((0..section.body_len()).map(|line| Row::Line(ix, line)));
            let mut measure = |row: usize, text: &str| {
                let columns = columns(text);
                if columns > widest.1 {
                    widest = (row, columns);
                }
            };
            measure(start, &section.label());
            if let Some(line) = section.lines.as_ref().and_then(|l| l.get(section.widest)) {
                measure(start + 1 + section.widest, &line.text);
            }
        }
        rows.extend(headings.map(|(_, text)| Row::Heading(text.clone())));
        self.rows = rows;
        self.starts = starts;
        self.widest = widest.0;
        self.list
            .reset_with_uniform_height(self.rows.len(), px(ROW_HEIGHT));
    }

    fn target_row(&self) -> Option<usize> {
        let target = self.target.as_ref()?;
        let ix = self
            .sections
            .iter()
            .position(|section| section.is(target))?;
        self.starts.get(ix).copied()
    }

    fn anchor(&self) -> Option<Anchor> {
        let (top, _) = self.top();
        let height = if self.wrap {
            self.list.viewport_bounds().size.height
        } else {
            self.scroll.viewport_bounds().size.height
        };
        let visible = (height / px(ROW_HEIGHT)).ceil() as usize + 1;
        let loaded = |ix: &usize| match self.rows.get(*ix) {
            Some(Row::File(_)) => true,
            Some(Row::Line(section, _)) => self.sections[*section].lines.is_some(),
            _ => false,
        };
        let row = (top..top + visible).find(loaded).unwrap_or(top);
        let (section, line) = match self.rows.get(row)? {
            Row::Heading(_) => return None,
            Row::File(section) => (*section, None),
            Row::Line(section, line) => (*section, Some(*line)),
        };
        Some(Anchor {
            key: self.sections[section].key(),
            line,
            rows_below_top: row - top,
        })
    }

    fn top(&self) -> (usize, Pixels) {
        if self.wrap {
            let top = self.list.logical_scroll_top();
            (top.item_ix, top.offset_in_item)
        } else {
            let offset = (-ScrollbarHandle::offset(&self.scroll).y).max(px(0.));
            let row = (offset / px(ROW_HEIGHT)).floor();
            (row as usize, offset - px(ROW_HEIGHT) * row)
        }
    }

    fn set_top(&mut self, row: usize, inset: Pixels) {
        if self.wrap {
            self.list.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: inset,
            });
            return;
        }
        let content = px(ROW_HEIGHT) * self.rows.len() as f32;
        let viewport = self.scroll.viewport_bounds().size.height;
        let top = (px(ROW_HEIGHT) * row as f32 + inset)
            .min(content - viewport)
            .max(px(0.));
        let x = ScrollbarHandle::offset(&self.scroll).x;
        ScrollbarHandle::set_offset(&self.scroll, point(x, -top));
    }

    /// Switches between wrapped and unwrapped lines, keeping the top line in
    /// view.
    pub fn toggle_wrap(&mut self, cx: &mut Context<Self>) {
        let (top, _) = self.top();
        self.wrap = !self.wrap;
        self.set_top(top, px(0.));
        cx.notify();
    }

    fn release_target(&mut self, cx: &mut Context<Self>) {
        if self.target.take().is_some() {
            cx.notify();
        }
    }

    fn empty_message(&self) -> Option<String> {
        if !self.sections.is_empty() {
            return None;
        }
        Some(match (&self.source, &self.error, &self.listing) {
            (Some(_), _, _) => "This session has not changed any files.".into(),
            (None, Some(error), _) => format!("Could not list the changes: {error}"),
            (None, None, None) => "Loading…".into(),
            (None, None, Some(listing)) if !listing.repository => {
                "This directory is not in a git repository.".into()
            }
            (None, None, Some(_)) => "No uncommitted changes.".into(),
        })
    }

    fn render_row(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let (section, line) = match self.rows.get(ix) {
            None => return div().into_any_element(),
            Some(Row::Heading(text)) => return render_heading(text.clone(), cx.theme()),
            Some(Row::File(section)) => (*section, None),
            Some(Row::Line(section, line)) => (*section, Some(*line)),
        };
        self.load(section, cx);
        let theme = cx.theme();
        let section = &self.sections[section];
        let Some(line) = line else {
            return render_file(section, self.is_target(section), theme);
        };
        match &section.lines {
            Some(lines) => match lines.get(line) {
                Some(line) => render_line(line.clone(), self.wrap, theme),
                None => div().into_any_element(),
            },
            None => h_flex()
                .h(px(ROW_HEIGHT))
                .px_3()
                .whitespace_nowrap()
                .text_color(theme.muted_foreground)
                .child(section.placeholder(line))
                .into_any_element(),
        }
    }

    fn is_target(&self, section: &Section) -> bool {
        self.target.as_ref().is_some_and(|key| section.is(key))
    }

    fn sticky_section(&self) -> Option<&Section> {
        let (top, inset) = self.top();
        match self.rows.get(top)? {
            Row::Line(section, _) => self.sections.get(*section),
            Row::File(section) if inset > px(0.) => self.sections.get(*section),
            _ => None,
        }
    }

    #[cfg(test)]
    pub fn added_lines(&self, kind: DiffKind, path: &std::path::Path) -> Vec<&str> {
        self.sections
            .iter()
            .filter(|section| section.kind == kind && section.path == path)
            .flat_map(|section| section.lines.iter().flatten())
            .filter(|line| line.kind == DiffLineKind::Added)
            .map(|line| line.text.as_str())
            .collect()
    }

    #[cfg(test)]
    pub fn scroll_by(&mut self, distance: Pixels, cx: &mut Context<Self>) {
        self.release_target(cx);
        let (top, inset) = self.top();
        let offset = (px(ROW_HEIGHT) * top as f32 + inset + distance).max(px(0.));
        let row = (offset / px(ROW_HEIGHT)).floor();
        self.set_top(row as usize, offset - px(ROW_HEIGHT) * row);
        cx.notify();
    }
}

impl Focusable for DiffView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn commit_range(changes: &WorkspaceChanges) -> Option<(&str, Option<&str>)> {
    let committed = changes.committed.as_ref()?;
    let head = committed.commits.first().map(|commit| commit.id.as_str());
    Some((&committed.since, head))
}

fn note(text: &str) -> DiffLine {
    DiffLine {
        kind: DiffLineKind::Note,
        old: None,
        new: None,
        text: text.into(),
    }
}

fn line_number(number: Option<u32>) -> SharedString {
    number
        .map(|n| SharedString::from(n.to_string()))
        .unwrap_or_default()
}

impl Render for DiffView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let empty = self.empty_message();
        let sticky = self.sticky_section().map(|section| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .w_full()
                .bg(theme.background)
                .child(render_file(section, self.is_target(section), &theme))
        });
        let files = match self.sections.len() {
            1 => "1 file".to_string(),
            n => format!("{n} files"),
        };
        let added: usize = self.sections.iter().map(|section| section.added).sum();
        let removed: usize = self.sections.iter().map(|section| section.removed).sum();
        let body = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .font_family(theme.mono_font_family.clone())
            .text_sm()
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                if event.delta.pixel_delta(px(ROW_HEIGHT)).y != px(0.) {
                    this.release_target(cx);
                }
            }))
            .capture_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                let bounds = if this.wrap {
                    this.list.viewport_bounds()
                } else {
                    this.scroll.viewport_bounds()
                };
                if bounds.contains(&event.position)
                    && event.position.x >= bounds.right() - px(SCROLLBAR_WIDTH)
                {
                    this.release_target(cx);
                }
            }));
        let body = if self.wrap {
            body.child(
                list(
                    self.list.clone(),
                    cx.processor(|this, ix: usize, _, cx| this.render_row(ix, cx)),
                )
                .size_full(),
            )
            .children(sticky)
            .vertical_scrollbar(&self.list)
        } else {
            body.child(
                uniform_list(
                    "diff-lines",
                    self.rows.len(),
                    cx.processor(|this, range: Range<usize>, _, cx| {
                        range.map(|ix| this.render_row(ix, cx)).collect::<Vec<_>>()
                    }),
                )
                .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                .with_width_from_item(Some(self.widest))
                .size_full()
                .track_scroll(&self.scroll),
            )
            .children(sticky)
            .scrollbar(&self.scroll, ScrollbarAxis::Both)
        };
        v_flex()
            .size_full()
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &ToggleLineWrap, _, cx| this.toggle_wrap(cx)))
            .child(
                h_flex()
                    .w_full()
                    .px_3()
                    .py_1()
                    .gap_3()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.title(cx)),
                    )
                    .child(div().text_xs().text_color(theme.muted_foreground).child(
                        match self.source {
                            Some(_) => format!("{files} changed by this session"),
                            None => files,
                        },
                    ))
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.green)
                            .child(format!("+{added}")),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.red)
                            .child(format!("−{removed}")),
                    )
                    .child(
                        wrap_button("diff-wrap", self.wrap)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_wrap(cx))),
                    ),
            )
            .when_some(empty, |el, message| {
                el.child(
                    div()
                        .p_4()
                        .text_color(theme.muted_foreground)
                        .child(message),
                )
            })
            .child(body)
    }
}

/// Columns `text` takes in a monospace font, with tabs shown as spaces and
/// wide characters such as Hangul taking two.
fn columns(text: &str) -> usize {
    text.chars()
        .map(|c| match c {
            '\t' => TAB_WIDTH,
            c => c.width().unwrap_or(0),
        })
        .sum()
}

/// The index of the line that takes the most columns, or 0 for no lines.
fn widest_line(lines: &[DiffLine]) -> usize {
    lines
        .iter()
        .enumerate()
        .max_by_key(|(ix, line)| (columns(&line.text), std::cmp::Reverse(*ix)))
        .map_or(0, |(ix, _)| ix)
}

fn render_heading(text: SharedString, theme: &gpui_component::Theme) -> AnyElement {
    h_flex()
        .w_full()
        .h(px(ROW_HEIGHT))
        .px_3()
        .whitespace_nowrap()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.muted_foreground)
        .child(text)
        .into_any_element()
}

fn render_file(section: &Section, selected: bool, theme: &gpui_component::Theme) -> AnyElement {
    h_flex()
        .w_full()
        .h(px(ROW_HEIGHT))
        .px_3()
        .gap_3()
        .whitespace_nowrap()
        .bg(if selected {
            theme.list_active
        } else {
            theme.secondary
        })
        .border_y_1()
        .border_color(theme.border)
        .child(
            div()
                .flex_none()
                .font_weight(FontWeight::SEMIBOLD)
                .child(section.label()),
        )
        .child(
            div()
                .flex_none()
                .text_color(theme.green)
                .child(format!("+{}", section.added)),
        )
        .child(
            div()
                .flex_none()
                .text_color(theme.red)
                .child(format!("−{}", section.removed)),
        )
        .into_any_element()
}

/// Renders a diff line. Unwrapped rows are one line tall and as wide as their
/// text; wrapped rows fill the width and grow to fit the text.
fn render_line(line: DiffLine, wrap: bool, theme: &gpui_component::Theme) -> AnyElement {
    let (marker, background, color) = match line.kind {
        DiffLineKind::Added => ("+", Some(theme.green.opacity(0.15)), None),
        DiffLineKind::Removed => ("-", Some(theme.red.opacity(0.15)), None),
        DiffLineKind::Hunk => ("", Some(theme.muted), Some(theme.cyan)),
        DiffLineKind::Note | DiffLineKind::File => {
            ("", Some(theme.muted), Some(theme.muted_foreground))
        }
        DiffLineKind::Context => (" ", None, None),
    };
    let gutter = |number: Option<u32>| {
        div()
            .w(px(48.))
            .flex_none()
            .pr_2()
            .text_right()
            .text_color(theme.muted_foreground)
            .child(line_number(number))
    };
    let text = line.text.replace('\t', &" ".repeat(TAB_WIDTH));
    h_flex()
        .w_full()
        .map(|row| {
            if wrap {
                row.items_start()
                    .min_h(px(ROW_HEIGHT))
                    .line_height(px(ROW_HEIGHT))
            } else {
                row.h(px(ROW_HEIGHT)).whitespace_nowrap()
            }
        })
        .when_some(background, |el, bg| el.bg(bg))
        .child(gutter(line.old))
        .child(gutter(line.new))
        .child(
            div()
                .w(px(16.))
                .flex_none()
                .text_color(theme.muted_foreground)
                .child(marker),
        )
        .child(
            div()
                .map(|text| {
                    if wrap {
                        text.flex_1().min_w_0()
                    } else {
                        text.flex_none()
                    }
                })
                .when_some(color, |el, c| el.text_color(c))
                .child(text),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> DiffLine {
        DiffLine {
            kind: DiffLineKind::Context,
            old: None,
            new: None,
            text: text.into(),
        }
    }

    #[test]
    fn counts_columns_like_a_monospace_font() {
        assert_eq!(columns("abc"), 3);
        assert_eq!(columns("\tx"), TAB_WIDTH + 1);
        // Hangul takes two columns per character.
        assert_eq!(columns("한글"), 4);
    }

    #[test]
    fn picks_the_line_taking_the_most_columns() {
        assert_eq!(widest_line(&[]), 0);
        let lines = [line("abcde"), line("한글한"), line("\tab"), line("abcdef")];
        // "한글한" has fewer characters than "abcde" but takes six columns, and
        // the tab line takes six too; the first of the widest wins.
        assert_eq!(widest_line(&lines), 1);
        // Two tabs take eight columns, more than seven letters.
        let lines = [line("abc"), line("\t\t"), line("abcdefg")];
        assert_eq!(widest_line(&lines), 1);
    }
}

#[cfg(test)]
mod view_tests {
    use std::path::PathBuf;

    use gpui::{
        AppContext, Entity, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point, px,
    };
    use gpui_component::scroll::ScrollbarHandle;
    use loom_client::proto::{SessionId, SessionInfo, SessionState};

    use super::{DiffKind, DiffLine, DiffLineKind, DiffView, ROW_HEIGHT, Section};
    use crate::changes::FileChange;
    use crate::test_agent::TestAgent;

    const LINES: usize = 200;
    /// Lines 3 and 4 are far wider than any window: one of words, one a single
    /// token as in minified code.
    const SPACED: usize = 3;
    const UNSPACED: usize = 4;

    fn info() -> SessionInfo {
        SessionInfo {
            id: SessionId("0123456789abcdef".into()),
            model: None,
            reasoning: loom_client::proto::ReasoningEffort::Medium,
            policy_default: loom_client::proto::PolicyAction::Ask,
            comment_guard: true,
            state: SessionState::Idle,
            last_seq: 0,
            created_at: 0,
            title: None,
            archived: false,
            directory: String::new(),
        }
    }

    fn lines(count: usize) -> Vec<DiffLine> {
        (0..count)
            .map(|ix| DiffLine {
                kind: DiffLineKind::Context,
                old: Some(ix as u32 + 1),
                new: Some(ix as u32 + 1),
                text: match ix {
                    SPACED => "word ".repeat(600),
                    UNSPACED => "x".repeat(3000),
                    _ => format!("line {ix}"),
                },
            })
            .collect()
    }

    fn path(name: &str) -> PathBuf {
        PathBuf::from("/w").join(name)
    }

    fn section(name: &str, count: usize) -> Section {
        let change = FileChange {
            path: path(name),
            created: false,
            added: count,
            removed: 0,
            entries: Vec::new(),
        };
        let mut section = Section::session(&change, name.into());
        section.set_lines(lines(count));
        section
    }

    fn open(
        sections: Vec<Section>,
        wrap: bool,
        cx: &mut TestAppContext,
    ) -> (TestAgent, Entity<DiffView>, &mut VisualTestContext) {
        cx.update(gpui_component::init);
        let agent = TestAgent::start();
        let connection = agent.connect(cx);
        let conversation = cx.new(|_| crate::conversation::new(info()));
        let (view, cx) = cx.add_window_view(|_, cx| {
            let mut view = DiffView::new(connection, None, None, wrap, cx);
            view.show_session(conversation, cx);
            view.update_rows(|view| view.sections = sections);
            view
        });
        cx.run_until_parked();
        (agent, view, cx)
    }

    fn redraw(view: &Entity<DiffView>, cx: &mut VisualTestContext) {
        view.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
    }

    #[gpui::test]
    fn unwrapped_lines_scroll_both_ways_with_scrollbars(cx: &mut TestAppContext) {
        let (_agent, view, cx) = open(vec![section("a.rs", LINES)], false, cx);
        assert!(cx.debug_bounds("scrollbar-overlay").is_some());
        view.read_with(cx, |view, _| {
            let viewport = view.scroll.viewport_bounds().size;
            let content = ScrollbarHandle::content_size(&view.scroll);
            assert!(viewport.width > px(0.) && viewport.height > px(0.));
            assert_eq!(content.height, px(ROW_HEIGHT) * (LINES + 1) as f32);
            // The widest line, not the first, sets how far rows scroll.
            assert!(
                content.width > viewport.width * 2.,
                "content {content:?} in viewport {viewport:?}"
            );
        });
    }

    #[gpui::test]
    fn wrapped_lines_grow_instead_of_scrolling_sideways(cx: &mut TestAppContext) {
        let (_agent, view, cx) = open(vec![section("a.rs", LINES)], true, cx);
        assert!(cx.debug_bounds("scrollbar-overlay").is_some());
        view.read_with(cx, |view, _| {
            let height = |line| view.list.bounds_for_item(line + 1).unwrap().size.height;
            assert_eq!(height(0), px(ROW_HEIGHT));
            assert!(height(SPACED) > px(ROW_HEIGHT) * 2., "{:?}", height(SPACED));
            assert!(
                height(UNSPACED) > px(ROW_HEIGHT) * 2.,
                "{:?}",
                height(UNSPACED)
            );
            let viewport = ScrollbarHandle::viewport_bounds(&view.list).size;
            let content = ScrollbarHandle::content_size(&view.list);
            assert!(
                content.width <= viewport.width,
                "{content:?} in {viewport:?}"
            );
            assert!(
                content.height > viewport.height,
                "{content:?} in {viewport:?}"
            );
        });
    }

    #[gpui::test]
    fn toggling_wrap_keeps_the_top_line(cx: &mut TestAppContext) {
        let (_agent, view, cx) = open(vec![section("a.rs", LINES)], false, cx);
        view.update(cx, |view, _| view.set_top(120, px(0.)));
        redraw(&view, cx);
        view.update(cx, |view, cx| view.toggle_wrap(cx));
        redraw(&view, cx);
        view.read_with(cx, |view, _| {
            assert!(view.wrap);
            assert_eq!(view.list.logical_scroll_top().item_ix, 120);
        });
        // Scrolled while wrapped, the unwrapped rows follow rather than going
        // back to where they were.
        view.update(cx, |view, _| view.set_top(60, px(0.)));
        redraw(&view, cx);
        view.update(cx, |view, cx| view.toggle_wrap(cx));
        redraw(&view, cx);
        view.read_with(cx, |view, _| {
            assert!(!view.wrap);
            let offset = ScrollbarHandle::offset(&view.scroll);
            assert_eq!(offset.y, px(-ROW_HEIGHT * 60.));
        });
    }

    fn changes_above_keep_the_top_line(wrap: bool, cx: &mut TestAppContext) {
        let sections = vec![section("a.rs", 50), section("b.rs", LINES)];
        let (_agent, view, cx) = open(sections, wrap, cx);
        view.update(cx, |view, _| view.set_top(151, px(5.)));
        redraw(&view, cx);
        view.update(cx, |view, cx| {
            view.update_rows(|view| view.sections[0].set_lines(lines(80)));
            cx.notify();
        });
        cx.run_until_parked();
        view.read_with(cx, |view, _| assert_eq!(view.top(), (181, px(5.))));
    }

    #[gpui::test]
    fn changes_above_keep_the_top_line_when_unwrapped(cx: &mut TestAppContext) {
        changes_above_keep_the_top_line(false, cx);
    }

    #[gpui::test]
    fn changes_above_keep_the_top_line_when_wrapped(cx: &mut TestAppContext) {
        changes_above_keep_the_top_line(true, cx);
    }

    #[gpui::test]
    fn loading_a_file_above_a_visible_header_keeps_the_header_in_place(cx: &mut TestAppContext) {
        let mut pending = section("a.rs", 50);
        pending.lines = None;
        let (_agent, view, cx) = open(vec![pending, section("b.rs", LINES)], false, cx);
        view.update(cx, |view, _| view.set_top(45, px(0.)));
        redraw(&view, cx);
        view.update(cx, |view, cx| {
            view.update_rows(|view| view.sections[0].set_lines(lines(80)));
            cx.notify();
        });
        cx.run_until_parked();
        view.read_with(cx, |view, _| assert_eq!(view.top().0, 75));
    }

    fn a_revealed_file_stays_until_the_user_scrolls(wrap: bool, cx: &mut TestAppContext) {
        let sections = vec![
            section("a.rs", 100),
            section("b.rs", 100),
            section("c.rs", 1),
        ];
        let (_agent, view, cx) = open(sections, wrap, cx);
        let reveal = |name: &str, cx: &mut VisualTestContext| {
            view.update(cx, |view, cx| {
                view.reveal(DiffKind::Session, path(name), cx)
            });
            cx.run_until_parked();
        };
        let current = |cx: &mut VisualTestContext| {
            view.read_with(cx, |view, _| view.current_file().unwrap().1.clone())
        };
        reveal("b.rs", cx);
        view.read_with(cx, |view, _| assert_eq!(view.top().0, 101));

        reveal("c.rs", cx);
        assert_eq!(current(cx), path("c.rs"));
        view.update(cx, |view, cx| {
            view.update_rows(|view| view.sections[2].set_lines(lines(100)));
            cx.notify();
        });
        cx.run_until_parked();
        view.read_with(cx, |view, _| assert_eq!(view.top().0, 202));

        cx.simulate_event(ScrollEvent {
            position: point(px(200.), px(200.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(200.))),
            ..Default::default()
        });
        cx.run_until_parked();
        assert_eq!(current(cx), path("b.rs"));
    }

    #[gpui::test]
    fn a_revealed_file_stays_until_the_user_scrolls_unwrapped(cx: &mut TestAppContext) {
        a_revealed_file_stays_until_the_user_scrolls(false, cx);
    }

    #[gpui::test]
    fn a_revealed_file_stays_until_the_user_scrolls_wrapped(cx: &mut TestAppContext) {
        a_revealed_file_stays_until_the_user_scrolls(true, cx);
    }
}
