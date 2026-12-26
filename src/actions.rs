//! A small, in-process action picker. It dispatches existing commands only.
use crate::theme::{Theme, Tone, draw_query, panel_block};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Clear,
};

use std::borrow::Cow;
use unicode_width::UnicodeWidthStr;

/// Shared task vocabulary for menus and help. Labels/keys remain caller-owned.
pub fn metadata(id: &str) -> (&'static str, &'static str, &'static str) {
    match id {
        "open_places" => (
            "Navigation",
            "Recent and pinned host directories",
            "bookmark recent location 地点 书签 最近",
        ),
        "pin_place" => (
            "Navigation",
            "Pin or unpin this working directory",
            "bookmark favorite 固定 收藏",
        ),
        "open_goto" => (
            "Navigation",
            "Enter the path to a directory",
            "jump path cd 跳转 路径",
        ),
        "parent" => (
            "Navigation",
            "Go up and keep your folder position",
            "back up 返回 上级",
        ),
        "open" => (
            "View",
            "Open a directory or preview a file",
            "preview inspect 打开 预览",
        ),
        "open_log" => (
            "View",
            "Follow new lines at the end of a log",
            "tail follow log 日志 跟随",
        ),
        "toggle_structured" => (
            "View",
            "Toggle JSON, CSV or diff formatting",
            "json csv diff table 格式 表格",
        ),
        "open_filter" => ("View", "Narrow the current list", "search find 筛选 查找"),
        "open_preview_search" => (
            "View",
            "Find text in the displayed preview",
            "find text search 查找 搜索",
        ),
        "cycle_sort" | "reverse_sort" => ("View", "Change the visible ordering", "order sort 排序"),
        "toggle_inspector" => (
            "View",
            "Show or hide the contextual inspector",
            "panel details 面板 详情",
        ),
        "toggle_hidden" => ("View", "Show or hide dotfiles", "hidden 隐藏"),
        "toggle_select" => (
            "Files",
            "Toggle the mark on this item",
            "select mark 选择 标记",
        ),
        "select_all" => ("Files", "Mark all visible items", "mark 全选"),
        "clear_selection" => ("Files", "Remove all marks", "unmark deselect 取消选择"),
        "copy" => (
            "Files",
            "Keep items in the copy buffer",
            "copy duplicate 复制",
        ),
        "cut" => ("Files", "Keep items in the cut buffer", "cut 剪切"),
        "paste" => ("Files", "Paste buffered items here", "paste 粘贴"),
        "copy_to" => (
            "Files",
            "Choose a destination for the copy",
            "duplicate 复制到 目录",
        ),
        "move_to" => (
            "Files",
            "Choose a destination for the move",
            "move 移动 目录",
        ),
        "copy_name" => (
            "Files",
            "Copy the name as text",
            "clipboard filename 复制 文件名",
        ),
        "copy_relative_path" => (
            "Files",
            "Copy the path relative to this folder",
            "clipboard 复制 相对路径",
        ),
        "copy_absolute_path" => (
            "Files",
            "Copy the full path as text",
            "clipboard 复制 绝对路径",
        ),
        "edit" => ("View", "Open the file in your editor", "editor 编辑"),
        "rename" => ("Files", "Rename the focused item", "rename 名称 重命名"),
        "open_jobs" => (
            "Tasks",
            "Review recent results and issues",
            "progress result history jobs 任务 进度 结果",
        ),
        "cancel_job" => (
            "Tasks",
            "Stop pending work. Finished items stay",
            "stop cancel 停止 取消",
        ),
        "retry_job" => (
            "Tasks",
            "Recheck unresolved items before retry",
            "retry remaining failed 重试 失败",
        ),
        "export_job" => (
            "Tasks",
            "Export this result to a new file",
            "save export receipt 导出 回执",
        ),
        "toggle_job_filter" => (
            "Tasks",
            "Show failures or all task results",
            "failed 失败 任务",
        ),
        "toggle_log_pause" => ("View", "Pause or resume log updates", "tail log 暂停 日志"),
        "open_trash" | "restore" => (
            "Recovery",
            "Restore without overwriting files",
            "restore recover undo 恢复 回收",
        ),
        "trash" => (
            "Recovery",
            "Confirm to move items to trash",
            "remove trash 回收 删除",
        ),
        "permanent_delete" => (
            "Recovery",
            "Permanent. Type delete to confirm",
            "delete erase permanent 永久 删除",
        ),
        "open_workbench" => (
            "Connect",
            "Open Tersh on the selected host",
            "tersh workbench remote 工作台 连接",
        ),
        "open_session" => (
            "Connect",
            "Open the selected host's shell",
            "ssh shell terminal 终端 连接",
        ),
        "toggle_attention" => (
            "Hosts",
            "Find stale, unknown or warning states",
            "warning attention issue 异常 待处理",
        ),
        "open_events" => (
            "Hosts",
            "Review bounded host state changes",
            "event change history 事件 变化",
        ),
        "open_topology" => (
            "Hosts",
            "Switch between the list and SSH map",
            "network map topology route jump proxy 网络 拓扑 跳板",
        ),
        "show_overview" => (
            "Hosts",
            "Show the host list and route map",
            "overview list hosts 概览 列表",
        ),
        "show_topology_trends" => (
            "Hosts",
            "Show device routes and usage trends",
            "split topology history charts 分栏 拓扑 趋势",
        ),
        "show_topology_meters" => (
            "Hosts",
            "Show full-width usage meters",
            "full width meters graph 全宽 用量 仪表",
        ),
        "toggle_topology_trends" => (
            "Hosts",
            "Toggle trends beside usage meters",
            "history usage meters charts layout 用量 趋势 布局",
        ),
        "topology_parent" => (
            "Hosts",
            "Select the parent on this SSH route",
            "jump upstream 上级 跳板",
        ),
        "topology_child" => (
            "Hosts",
            "Select the first visible child device",
            "downstream 下级",
        ),
        "open_hardware" => (
            "Hosts",
            "Inspect CPU, GPU and memory usage",
            "hardware cpu gpu ram memory inventory device 硬件 设备 内存 显卡",
        ),
        "open_detail" => (
            "Hosts",
            "Inspect the host and its trends",
            "details charts 详情 趋势",
        ),
        "clear_filter" => ("Hosts", "Return to the full list", "reset clear 取消筛选"),
        "toggle_pause" => (
            "Hosts",
            "Pause or resume automatic refresh",
            "pause refresh 暂停 刷新",
        ),
        "refresh_all" | "refresh_selected" | "refresh" => {
            ("View", "Request fresh data", "reload refresh 刷新")
        }
        "open_help" => (
            "Help",
            "Show shortcuts for this view",
            "help keys 帮助 按键",
        ),
        _ => ("Actions", "", ""),
    }
}

#[derive(Debug, Clone)]
pub struct Action<C> {
    pub label: &'static str,
    pub key: String,
    pub command: C,
    pub danger: bool,
    pub group: &'static str,
    pub description: &'static str,
    pub keywords: &'static str,
    pub disabled_reason: Option<&'static str>,
}

impl<C> Action<C> {
    pub fn new(label: &'static str, key: impl Into<String>, command: C) -> Self {
        Self {
            label,
            key: key.into(),
            command,
            danger: false,
            group: "Actions",
            description: "",
            keywords: if label.to_ascii_lowercase().contains("recovery") {
                "restore recover undo 恢复 回收"
            } else {
                ""
            },
            disabled_reason: None,
        }
    }
    pub fn described(
        mut self,
        group: &'static str,
        description: &'static str,
        keywords: &'static str,
    ) -> Self {
        self.group = group;
        self.description = description;
        self.keywords = keywords;
        self
    }
    pub fn disabled(mut self, reason: &'static str) -> Self {
        self.disabled_reason = Some(reason);
        self
    }
    pub fn with_metadata(mut self, id: &str) -> Self {
        let info = metadata(id);
        self.group = info.0;
        self.description = info.1;
        self.keywords = info.2;
        self
    }
    pub fn dangerous(mut self) -> Self {
        self.danger = true;
        self
    }
}

#[derive(Debug, Clone)]
pub struct ActionMenu<C> {
    actions: Vec<Action<C>>,
    index: Vec<SearchText>,
    // Ranked action indices. Navigation, drawing and dispatch share this order.
    results: Vec<(u8, usize)>,
    query: String,
    cursor: usize,
    cancel_label: String,
    submit_label: String,
    up_label: String,
    down_label: String,
    backspace_label: String,
}

#[derive(Debug, Clone)]
struct SearchText {
    label: String,
    keywords: String,
    description: String,
}

impl SearchText {
    fn new<C>(action: &Action<C>) -> Self {
        Self {
            label: action.label.to_lowercase(),
            keywords: action.keywords.to_lowercase(),
            description: action.description.to_lowercase(),
        }
    }

    fn rank(&self, key: &str, query: &str, folded: &str, words: &[&str]) -> Option<u8> {
        // Shortcuts are case-sensitive: `d` and `D` can have different consequences.
        // Keep word searches literal so unrelated letters cannot suggest a deletion.
        if key == query && key != "unbound" {
            Some(0)
        } else if self.label == folded {
            Some(1)
        } else if self.label.starts_with(folded) {
            Some(2)
        } else if self.label.contains(folded)
            || (key != "unbound" && key.eq_ignore_ascii_case(query))
        {
            Some(3)
        } else {
            // Every word must match. Prefer visible names to aliases, and
            // explicit task words to incidental mentions in a description.
            let mut rank = 4;
            for word in words {
                if words.len() > 1 && self.label.contains(word) {
                    continue;
                }
                if self.keywords.contains(word) {
                    rank = rank.max(5);
                } else if self.description.contains(word) {
                    rank = 6;
                } else {
                    return None;
                }
            }
            Some(rank)
        }
    }
}

pub enum MenuResult<C> {
    Pending,
    Cancel,
    Run(C),
}

impl<C: Clone> ActionMenu<C> {
    pub fn new(mut actions: Vec<Action<C>>) -> Self {
        actions.sort_by_key(|a| match a.group {
            "Navigation" => 0,
            "Connect" => 1,
            "View" => 2,
            "Hosts" => 3,
            "Files" => 4,
            "Tasks" => 5,
            "Recovery" => 6,
            "Help" => 8,
            _ => 7,
        });
        Self {
            results: (0..actions.len()).map(|i| (0, i)).collect(),
            actions,
            index: Vec::new(),
            query: String::new(),
            cursor: 0,
            cancel_label: "Esc".into(),
            submit_label: "Enter".into(),
            up_label: "Up".into(),
            down_label: "Down".into(),
            backspace_label: "Backspace".into(),
        }
    }

    pub fn with_bindings(mut self, map: &crate::keymap::Keymap) -> Self {
        let label = |action| crate::bindings::label(map, "actions", action).unwrap_or_default();
        self.cancel_label = label("cancel");
        self.submit_label = label("submit");
        self.up_label = label("up");
        self.down_label = label("down");
        self.backspace_label = label("backspace");
        self
    }

    fn update_results(&mut self) {
        self.cursor = 0;
        self.results.clear();
        let query = self.query.trim();
        if query.is_empty() {
            self.results.extend((0..self.actions.len()).map(|i| (0, i)));
            return;
        }
        // Only build the index when the user actually searches.
        if self.index.is_empty() {
            self.index = self.actions.iter().map(SearchText::new).collect();
        }
        let folded = query.to_lowercase();
        let words: Vec<_> = folded.split_whitespace().collect();
        for (i, text) in self.index.iter().enumerate() {
            if let Some(rank) = text.rank(&self.actions[i].key, query, &folded, &words) {
                self.results.push((rank, i));
            }
        }
        // Original menu position breaks ties, including across repeated edits.
        self.results.sort_unstable();
    }

    pub(crate) fn selected(&self) -> Option<&Action<C>> {
        self.results
            .get(self.cursor)
            .map(|&(_, i)| &self.actions[i])
    }

    pub fn has_matches(&self) -> bool {
        !self.results.is_empty()
    }

    pub fn has_multiple_matches(&self) -> bool {
        self.results.len() > 1
    }

    pub fn can_run(&self) -> bool {
        self.selected().is_some_and(|a| a.disabled_reason.is_none())
    }

    /// Invalidate commands whose original target disappeared while the menu
    /// was open. Keep the query, cursor and keyboard focus until dismissal.
    pub(crate) fn disable_where(&mut self, matches: impl Fn(&C) -> bool, reason: &'static str) {
        for action in &mut self.actions {
            if matches(&action.command) {
                action.disabled_reason = Some(reason);
            }
        }
    }

    pub fn input_char(&mut self, ch: char) {
        if !ch.is_control() && self.query.chars().count() < 64 {
            self.query.push(ch);
            self.update_results();
        }
    }

    pub fn handle_action(&mut self, action: &str) -> MenuResult<C> {
        match action {
            "cancel" => return MenuResult::Cancel,
            "submit" => {
                if let Some(action) = self.selected()
                    && action.disabled_reason.is_none()
                {
                    return MenuResult::Run(action.command.clone());
                }
            }
            "down" => {
                self.cursor = self
                    .cursor
                    .saturating_add(1)
                    .min(self.results.len().saturating_sub(1))
            }
            "up" => self.cursor = self.cursor.saturating_sub(1),
            "first" => self.cursor = 0,
            "last" => self.cursor = self.results.len().saturating_sub(1),
            "backspace" if self.query.pop().is_some() => self.update_results(),
            _ => {}
        }
        MenuResult::Pending
    }

    pub fn matches(&self) -> Vec<&Action<C>> {
        self.results
            .iter()
            .map(|&(_, i)| &self.actions[i])
            .collect()
    }

    /// Default controls for standalone use. Both workbenches route the
    /// configured keymap through `handle_action` and `input_char` instead.
    pub fn handle_key(&mut self, key: KeyEvent) -> MenuResult<C> {
        if key.kind == KeyEventKind::Release {
            return MenuResult::Pending;
        }
        let action = match key.code {
            KeyCode::Esc => "cancel",
            KeyCode::Char('g' | 'G') if key.modifiers.contains(KeyModifiers::CONTROL) => "cancel",
            KeyCode::Enter => "submit",
            KeyCode::Down | KeyCode::Tab => "down",
            KeyCode::Up | KeyCode::BackTab => "up",
            KeyCode::Home => "first",
            KeyCode::End => "last",
            KeyCode::Backspace => "backspace",
            _ => {
                if let Some(ch) = crate::bindings::printable(key) {
                    self.input_char(ch);
                }
                return MenuResult::Pending;
            }
        };
        self.handle_action(action)
    }
}

pub fn draw<C: Clone>(frame: &mut Frame, area: Rect, menu: &ActionMenu<C>, theme: Theme) {
    draw_menu(frame, area, menu, theme, None, true);
}

pub(crate) fn draw_in_page<C: Clone>(
    frame: &mut Frame,
    area: Rect,
    menu: &ActionMenu<C>,
    theme: Theme,
    target: Option<&str>,
) {
    draw_menu(frame, area, menu, theme, target, false);
}

fn draw_menu<C: Clone>(
    frame: &mut Frame,
    area: Rect,
    menu: &ActionMenu<C>,
    theme: Theme,
    target: Option<&str>,
    standalone: bool,
) {
    let width = if standalone {
        area.width.min(84)
    } else {
        area.width
    };
    let max_height = if standalone {
        area.height.min(24)
    } else {
        area.height
    };
    // Keep the search field anchored while the results shrink.
    let height = if standalone {
        max_height.min(menu.results.len().clamp(1, 19) as u16 + 5)
    } else {
        max_height
    };
    let rect = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - max_height) / 2,
        width,
        height,
    );
    let selected = menu.selected();
    let position = selected.map_or(0, |_| menu.cursor + 1);
    let mut title = format!("Actions {position}/{}", menu.results.len());
    let close = format!(" {} close ", menu.cancel_label);
    let space = usize::from(width.saturating_sub(2));
    let show_close = standalone && title.width() + close.width() < space;
    let scope = target.filter(|name| title.width() + 4 + name.width() <= space);
    // Inline categories save a row per group. Smaller screens keep the label
    // column for commands and show just the current group in the title.
    let group_width = if space >= 56 { 12 } else { 0 };
    if group_width == 0
        && scope.is_none()
        && let Some(action) = selected
        && action.group != "Actions"
        && title.width() + 3 + action.group.width() + close.width() < space
    {
        title.push_str(" | ");
        title.push_str(action.group);
    }
    let mut block = panel_block(theme, title, Tone::Active);
    if let Some(scope) = scope {
        block = block.title_top(
            Line::from(Span::styled(format!(" {scope} "), theme.bold(Tone::Path))).right_aligned(),
        );
    } else if show_close {
        block = block
            .title_top(Line::from(Span::styled(close, theme.style(Tone::Key))).right_aligned());
    }
    frame.render_widget(Clear, rect);
    let inner = if rect.height >= 4 {
        let inner = block.inner(rect);
        frame.render_widget(block, rect);
        inner
    } else {
        rect
    };
    if inner.is_empty() {
        return;
    }

    let row = |y| Rect::new(inner.x, y, inner.width, 1);
    let show_query = inner.height >= 2;
    if show_query {
        draw_query(frame, row(inner.y), theme, "Find: ", &menu.query);
    }
    let show_hint = standalone && inner.height >= 4;
    let show_description = inner.height >= 3;
    let list_y = inner.y + u16::from(show_query);
    let capacity =
        inner.height - u16::from(show_query) - u16::from(show_hint) - u16::from(show_description);
    draw_results(
        frame,
        Rect::new(inner.x, list_y, inner.width, capacity),
        menu,
        group_width,
        theme,
    );
    if let Some(action) = selected.filter(|_| show_description) {
        let (description, tone) = match action.disabled_reason {
            Some(reason) => (reason, Tone::Warn),
            None if action.danger => (action.description, Tone::Danger),
            None => (action.description, Tone::Muted),
        };
        frame.render_widget(
            Span::styled(clip(description, inner.width as usize), theme.style(tone)),
            row(if standalone {
                inner.bottom() - 1 - u16::from(show_hint)
            } else {
                list_y + menu.results.len().min(usize::from(capacity)) as u16
            }),
        );
    }
    if show_hint {
        draw_hints(frame, row(inner.bottom() - 1), menu, show_close, theme);
    }
}

fn draw_hints<C: Clone>(
    frame: &mut Frame,
    area: Rect,
    menu: &ActionMenu<C>,
    close_in_title: bool,
    theme: Theme,
) {
    let mut hints = Line::default();
    let mut add = |key: &str, label: &'static str| {
        let gap = if hints.spans.is_empty() { "" } else { " | " };
        if !key.is_empty()
            && hints.width() + gap.len() + key.width() + label.len() <= area.width as usize
        {
            hints.push_span(Span::styled(gap, theme.style(Tone::Separator)));
            hints.push_span(Span::styled(key.to_owned(), theme.bold(Tone::Key)));
            hints.push_span(Span::styled(label, theme.style(Tone::Text)));
        }
    };
    if menu.can_run() {
        add(&menu.submit_label, " run");
    }
    if !close_in_title {
        add(&menu.cancel_label, " close");
    }
    if menu.has_multiple_matches() {
        let arrows = [menu.up_label.as_str(), menu.down_label.as_str()]
            .into_iter()
            .filter(|key| !key.is_empty())
            .collect::<Vec<_>>()
            .join("/");
        add(&arrows, " select");
    }
    if !menu.query.is_empty() {
        add(&menu.backspace_label, " edit");
    }
    frame.render_widget(hints, area);
}

fn draw_results<C: Clone>(
    frame: &mut Frame,
    area: Rect,
    menu: &ActionMenu<C>,
    group_width: u16,
    theme: Theme,
) {
    if !menu.has_matches() {
        frame.render_widget(Span::styled("No matches", theme.style(Tone::Muted)), area);
        return;
    }
    let capacity = usize::from(area.height);
    let margin = (capacity.saturating_sub(1) / 2).min(2);
    let start = (menu.cursor + 1 + margin)
        .saturating_sub(capacity)
        .min(menu.results.len().saturating_sub(capacity));
    let query = menu.query.to_ascii_lowercase();
    let mut previous = "";
    for (offset, &(_, i)) in menu.results.iter().skip(start).take(capacity).enumerate() {
        let action = &menu.actions[i];
        let mut line = Rect::new(area.x, area.y + offset as u16, area.width, 1);
        if group_width > 0 {
            if action.group != previous {
                frame.render_widget(
                    Span::styled(action.group, theme.bold(Tone::Title)),
                    Rect::new(line.x, line.y, group_width - 1, 1),
                );
                previous = action.group;
            }
            line.x += group_width;
            line.width -= group_width;
        }
        draw_action(
            frame,
            line,
            action,
            start + offset == menu.cursor,
            &query,
            theme,
        );
    }
}

fn draw_action<C>(
    frame: &mut Frame,
    area: Rect,
    action: &Action<C>,
    focused: bool,
    query: &str,
    theme: Theme,
) {
    let style = if focused {
        theme.selected()
    } else if action.disabled_reason.is_some() {
        theme.style(Tone::Muted)
    } else if action.danger {
        theme.danger()
    } else {
        theme.style(Tone::Text)
    };
    let marker = if action.disabled_reason.is_some() {
        "- "
    } else if action.danger {
        "! "
    } else {
        ""
    };
    let lead = if focused { "> " } else { "  " };
    // Never display an incomplete key chord as an executable shortcut.
    let width = usize::from(area.width);
    let key_width = action.key.width();
    let show_key = action.key != "unbound" && key_width > 0 && key_width + 13 <= width;
    let reserved = if show_key { key_width + 1 } else { 0 };
    let label_space = width.saturating_sub(lead.len() + marker.len() + reserved);
    let label = clip(action.label, label_space);
    let mut spans = Vec::with_capacity(3);
    spans.push(Span::raw(lead));
    spans.push(Span::raw(marker));
    if query.is_empty() {
        spans.push(Span::raw(label.as_ref()));
    } else {
        // ASCII case folding preserves byte offsets, including around CJK text.
        let folded = label.to_ascii_lowercase();
        let mut ranges: Vec<_> = query
            .split_whitespace()
            .filter_map(|word| folded.find(word).map(|start| (start, start + word.len())))
            .collect();
        ranges.sort_unstable();
        let mut pos = 0;
        for (start, end) in ranges {
            if start > pos {
                spans.push(Span::raw(&label[pos..start]));
            }
            if end > pos {
                spans.push(Span::styled(
                    &label[start.max(pos)..end],
                    Modifier::UNDERLINED,
                ));
                pos = end;
            }
        }
        spans.push(Span::raw(&label[pos..]));
    }
    frame.render_widget(Line::from(spans).style(style), area);
    if show_key {
        let key_style = if focused {
            style
        } else {
            theme.bold(Tone::Key)
        };
        let key_width = key_width as u16;
        frame.render_widget(
            Span::styled(action.key.as_str(), key_style),
            Rect::new(area.right() - key_width, area.y, key_width, 1),
        );
    }
}

fn clip(text: &str, width: usize) -> Cow<'_, str> {
    if text.width() <= width {
        return text.into();
    }
    if width < 3 {
        return ".".repeat(width).into();
    }
    let mut used = 0;
    let mut result = String::new();
    let span = Span::raw(text);
    for grapheme in span.styled_graphemes(Style::default()) {
        let n = grapheme.symbol.width();
        if used + n > width - 3 {
            break;
        }
        result.push_str(grapheme.symbol);
        used += n;
    }
    result.push_str("...");
    result.into()
}
