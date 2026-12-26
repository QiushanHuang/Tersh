use crate::{
    app::{App, Command, Mode, SortKey},
    fs_core::{FileKind, display_path, escape_display, format_size},
    job_history::HistoryEntry,
    theme::{
        Theme, Tone, base_block, chip, footer_compact, footer_height, footer_rows, kv_line,
        modal_block, panel_block, panel_title, section_line,
    },
};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Borders, Clear, Paragraph, Wrap},
};
use std::borrow::Cow;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub(crate) const INLINE_PREVIEW_WIDTH: u16 = 80;

/// Presentation data is per workbench. Never keep a copy of a job's paths or
/// diagnostics after they have been discarded by the bounded history store.
#[derive(Debug, Default)]
pub(crate) struct PageLayout {
    job: Option<JobIndex>,
    help: Option<HelpIndex>,
}

#[derive(Debug)]
struct JobIndex {
    id: u64,
    newest: u64,
    failures_only: bool,
    rows: RowIndex,
}

#[derive(Debug)]
struct HelpIndex {
    context: String,
    lines: Vec<String>,
    rows: RowIndex,
}

/// Start of each logical item in visual rows, followed by the total count.
#[derive(Debug, Default)]
struct RowIndex {
    width: usize,
    starts: Vec<usize>,
    offset: usize,
    intro: usize,
    at_end: bool,
}

pub fn draw(frame: &mut Frame, app: &App) {
    draw_in(frame, frame.area(), app);
}

pub(crate) fn draw_in(frame: &mut Frame, area: Rect, app: &App) {
    if area.is_empty() {
        return;
    }
    let theme = Theme::current();
    crate::theme::with_frame_colors(theme, || draw_page(frame, area, app, theme));
}

fn draw_page(frame: &mut Frame, area: Rect, app: &App, theme: Theme) {
    let reading = matches!(
        app.mode(),
        Mode::Preview | Mode::PreviewSearch | Mode::Log | Mode::LogSearch
    );
    let footer_height = footer_height(area.width, area.height)
        .saturating_sub(1)
        .min(area.height.saturating_sub(3));
    if app.mode() == Mode::Help && app.actions().is_none() {
        let help = Rect::new(area.x, area.y, area.width, area.height - footer_height);
        let scrollable = draw_help(frame, help, app, theme);
        draw_footer(
            frame,
            Rect::new(area.x, help.bottom(), area.width, footer_height),
            app,
            theme,
            scrollable,
        );
        return;
    }
    let secondary = matches!(
        app.mode(),
        Mode::Jobs | Mode::ExportJob | Mode::Places | Mode::Trash | Mode::ConfirmRestore
    );
    let header_height = if reading || secondary || area.height < 9 {
        1
    } else {
        2
    }
    .min(area.height - footer_height);
    let header = Rect::new(area.x, area.y, area.width, header_height);
    let body = Rect::new(
        area.x,
        header.bottom(),
        area.width,
        area.height - header_height - footer_height,
    );
    let footer = Rect::new(area.x, body.bottom(), area.width, footer_height);
    draw_header(frame, header, app, theme, reading);
    if let Some(progress) = app.transfer_progress() {
        // Keep the source and current marks on screen, but never display
        // navigation or submit hints for this read-only, cancellable phase.
        let cancel = action_key(app, "input", "cancel");
        let height = area.height.min(if area.width >= 64 { 4 } else { 5 });
        let area = Rect::new(area.x, area.bottom() - height, area.width, height);
        if area.y > body.y {
            draw_body(
                frame,
                Rect {
                    height: area.y - body.y,
                    ..body
                },
                app,
                theme,
            );
        }
        if height < 3 {
            frame.render_widget(Clear, area);
            frame.render_widget(
                Line::styled(
                    format!("{cancel} cancel | Checking destination"),
                    theme.bold(Tone::Key),
                ),
                area,
            );
            return;
        }
        let block = panel_block(theme, "Checking destination", Tone::Active).title_bottom(
            Line::styled(format!(" {cancel} cancel "), theme.bold(Tone::Key)),
        );
        let inner = block.inner(area);
        let mut counts = Line::styled(
            format!(
                "{}   {} / {} checked",
                progress.action, progress.checked, progress.total
            ),
            theme.bold(Tone::Value),
        );
        let notice = Span::styled("No files changed yet", theme.style(Tone::Muted));
        let width = inner.width as usize;
        let separate_notice = inner.height > 2;
        if !separate_notice && width >= counts.width() + notice.width() + 3 {
            counts.push_span("   ");
            counts.push_span(notice.clone());
        }
        let mut lines = vec![
            counts,
            Line::from(vec![
                Span::styled("To  ", theme.style(Tone::Key)),
                Span::styled(
                    compact_path(&progress.destination, width.saturating_sub(4)),
                    theme.style(Tone::Path),
                ),
            ]),
        ];
        if separate_notice {
            lines.push(Line::from(notice));
        }
        frame.render_widget(Paragraph::new(lines).block(block), area);
        return;
    }
    if let Some(menu) = app.actions() {
        let limit = usize::from(body.width.saturating_sub(22)).min(48);
        let context = menu
            .selected()
            .filter(|action| action.disabled_reason.is_none())
            .and_then(|action| action_target(app, &action.command, limit));
        crate::actions::draw_in_page(frame, body, menu, theme, context.as_deref());
        draw_footer(frame, footer, app, theme, false);
        return;
    }
    let mut scrollable = false;
    match app.mode() {
        Mode::Preview | Mode::PreviewSearch | Mode::Log | Mode::LogSearch => {
            draw_fullscreen_preview(frame, body, app, theme);
        }
        Mode::Jobs | Mode::ExportJob => scrollable = draw_jobs(frame, body, app, theme),
        Mode::Trash | Mode::ConfirmRestore => draw_trash(frame, body, app, theme),
        Mode::Places => draw_places(frame, body, app, theme),
        _ => draw_body(frame, body, app, theme),
    }
    draw_footer(frame, footer, app, theme, scrollable);
    match app.mode() {
        Mode::Goto
        | Mode::Rename
        | Mode::CopyTo
        | Mode::MoveTo
        | Mode::ConfirmTrash
        | Mode::ConfirmDelete
        | Mode::ConfirmRestore
        | Mode::Conflict
        | Mode::ExportJob => {
            draw_input_modal(frame, command_overlay_rect(area, app.mode()), app, theme)
        }
        _ => {}
    }
}

fn action_target(app: &App, command: &Command, width: usize) -> Option<String> {
    if width == 0 {
        return None;
    }
    match command {
        Command::Copy
        | Command::Cut
        | Command::CopyTo
        | Command::MoveTo
        | Command::Trash
        | Command::PermanentDelete
            if app.selected_len() > 1 =>
        {
            Some(format!("{} marked", app.selected_len()))
        }
        Command::Copy
        | Command::Cut
        | Command::CopyTo
        | Command::MoveTo
        | Command::Trash
        | Command::PermanentDelete => {
            let target = app.operation_target_first()?;
            Some(middle_clip(
                &crate::fs_core::display_os_str(target.file_name()?),
                width,
            ))
        }
        Command::Open
        | Command::Edit
        | Command::Rename
        | Command::ToggleSelect
        | Command::CopyName
        | Command::CopyRelativePath
        | Command::CopyAbsolutePath
        | Command::ToggleStructured
        | Command::OpenLog => app.focused().map(|e| middle_clip(&e.name, width)),
        Command::OpenPreviewSearch
        | Command::PreviewSearchNext
        | Command::PreviewSearchPrev
        | Command::ToggleLogPause => Some(compact_path(&app.preview().path, width)),
        Command::Paste | Command::PinPlace => Some(compact_path(app.cwd(), width)),
        Command::RetryJob | Command::ExportJob | Command::ToggleJobFilter => app
            .selected_job()
            .map(|entry| format!("Task #{}", entry.id)),
        _ => None,
    }
}

fn draw_header(frame: &mut Frame, area: Rect, app: &App, theme: Theme, reading: bool) {
    let palette = theme.palette();
    let compact = area.width < INLINE_PREVIEW_WIDTH;
    let host = middle_clip(
        &escape_display(app.place_host()),
        if compact { 10 } else { 24 },
    );
    let path = if reading {
        app.preview().path.as_path()
    } else {
        app.cwd()
    };
    let mut location = if compact {
        vec![Span::styled(
            format!("Tersh@{host} "),
            theme.bold(Tone::Accent),
        )]
    } else {
        vec![
            Span::styled(" Tersh ", theme.chip(palette.text, palette.accent)),
            Span::styled(format!("  {host}  "), theme.fg_bold(palette.accent_alt)),
        ]
    };
    let width = usize::from(area.width);
    let left = location.iter().map(Span::width).sum();
    location.push(Span::styled(
        compact_path(path, width.saturating_sub(left)),
        theme.fg(palette.path),
    ));
    frame.render_widget(
        Line::from(location),
        Rect::new(area.x, area.y, area.width, 1),
    );
    if area.height < 2 {
        return;
    }

    let selected = if compact || app.selected_len() == 0 || app.mode() == Mode::Filter {
        app.selected_len().to_string()
    } else {
        format!("{} {}", app.selected_len(), selection_size(app))
    };
    let marks = chip(
        "sel",
        selected,
        if app.selected_len() > 0 {
            theme.chip(palette.text, palette.accent_alt)
        } else {
            theme.fg(palette.muted)
        },
    );
    let buffer = chip(
        "buf",
        app.copy_buffer_label(),
        if app.copy_buffer_len() > 0 {
            theme.chip(palette.text, palette.accent)
        } else {
            theme.fg(palette.muted)
        },
    );
    let items = chip("items", app.visible_count(), theme.fg_bold(palette.value));
    let mut line = if compact {
        vec![marks, Span::raw(" "), buffer]
    } else {
        vec![items.clone(), Span::raw(" "), marks, Span::raw(" "), buffer]
    };
    let mut used: usize = line.iter().map(Span::width).sum();
    let mut add = |item: Span<'static>| {
        if used + item.width() < width {
            used += item.width() + 1;
            line.push(Span::raw(" "));
            line.push(item);
        }
    };
    if app.show_hidden() {
        add(chip("hidden", "ON", theme.fg_bold(palette.warn)));
    }
    if !compact {
        add(chip("sort", app.sort_label(), theme.fg(palette.key)));
    } else {
        add(items);
    }
    let status = Rect::new(area.x, area.y + 1, area.width, 1);
    frame.render_widget(Line::from(line), status);
    if app.job_progress().is_some() && !compact {
        let text = job_banner(app);
        if display_width(&text) + used < width {
            frame.render_widget(
                Line::from(Span::styled(text, job_ink(app, theme))).right_aligned(),
                status,
            );
        }
    }
}

fn draw_body(frame: &mut Frame, area: Rect, app: &App, theme: Theme) {
    if area.width >= INLINE_PREVIEW_WIDTH {
        let inspector = area.width >= 120 && app.inspector_visible();
        let panel = if inspector {
            (area.width / 5).clamp(24, 42)
        } else {
            0
        };
        let split = ((area.width - panel) as u32 * 46 / 100) as u16;
        let left = Rect::new(area.x, area.y, split, area.height);
        let right = Rect::new(area.right() - panel, area.y, panel, area.height);
        let middle = Rect::new(
            left.right() + 1,
            area.y,
            right.x - left.right() - 1 - u16::from(inspector),
            area.height,
        );
        draw_files(frame, left, app, theme);
        draw_preview(frame, middle, app, theme);
        if inspector {
            draw_info(frame, right, app, theme);
        }
    } else if area.height >= 6 && area.width >= 60 {
        let files = Rect::new(area.x, area.y, area.width, area.height - 1);
        draw_files(frame, files, app, theme);
        draw_compact_info(
            frame,
            Rect::new(area.x, files.bottom(), area.width, 1),
            app,
            theme,
        );
    } else {
        draw_files(frame, area, app, theme);
    }
}

fn draw_files(frame: &mut Frame, area: Rect, app: &App, theme: Theme) {
    if area.is_empty() {
        return;
    }
    let palette = theme.palette();
    let width = area.width.saturating_sub(2) as usize;
    let height = area.height.saturating_sub(2) as usize;
    let show_value = area.width >= 43 || (area.width >= 32 && app.sort_key() != SortKey::Kind);
    let modified = app.sort_key() == SortKey::Modified;
    let now = std::time::SystemTime::now();
    let show_kind = area.width >= 59;
    let metadata_width = usize::from(show_value) * 11 + usize::from(show_kind) * 11;
    let name_width = width.saturating_sub(4 + metadata_width);
    let editing = app.mode() == Mode::Filter;
    let mut lines = Vec::with_capacity(height);
    let filter = app.filter().to_lowercase();
    if editing {
        lines.push(Line::default());
    } else if !filter.is_empty() {
        let label = format!("filter: {}", escape_display(app.filter()));
        lines.push(Line::styled(
            middle_clip(&label, width),
            theme.bold(Tone::Accent),
        ));
    } else if height >= 4 && !app.directory_loading() {
        lines.push(Line::styled(
            format!(
                "    {:<name_width$}{}{}",
                "NAME",
                if show_kind { " KIND  MODE" } else { "" },
                if !show_value {
                    ""
                } else if modified {
                    "        AGE"
                } else {
                    "       SIZE"
                }
            ),
            theme.fg_bold(palette.key),
        ));
    }
    if app.directory_loading() {
        lines.push(Line::styled("Loading directory", theme.fg(palette.warn)));
    }
    let entry_capacity = height.saturating_sub(lines.len());
    let visible_start = app.file_view_start(entry_capacity);
    for (index, entry) in app
        .visible_rows()
        .enumerate()
        .skip(visible_start)
        .take(entry_capacity)
    {
        let current = index == app.cursor();
        let cursor = if current { ">" } else { " " };
        let mark = if app.is_selected(&entry.path) {
            "*"
        } else {
            " "
        };
        let buffer_mark = app.transfer_marker_for(&entry.path);
        let suffix = match entry.kind {
            FileKind::Directory => "/",
            FileKind::Symlink => "@",
            _ => "",
        };
        let name = middle_clip(&entry.name, name_width.saturating_sub(suffix.len()));
        let padding = name_width.saturating_sub(display_width(&name) + suffix.len());
        let style = if current {
            theme.selected()
        } else {
            file_row_style(theme, entry.kind, entry.readonly, buffer_mark)
        };
        let mut row = vec![Span::styled(format!("{cursor}{mark}{buffer_mark} "), style)];
        if !filter.is_empty()
            && name.len() == entry.name_lower.len()
            && let Some(start) = entry.name_lower.find(&filter)
            && let Some(segment) = name.get(start..start + filter.len())
            && segment.to_lowercase() == filter
        {
            row.extend([
                Span::styled(name[..start].to_owned(), style),
                Span::styled(
                    segment.to_owned(),
                    style.add_modifier(Modifier::UNDERLINED | Modifier::BOLD),
                ),
                Span::styled(name[start + filter.len()..].to_owned(), style),
            ]);
        } else {
            row.push(Span::styled(name, style));
        }
        row.push(Span::styled(
            format!("{suffix}{}", " ".repeat(padding)),
            style,
        ));
        let mut metadata = String::new();
        if show_kind {
            let perm = if entry.readonly { "RO" } else { "RW" };
            metadata.push_str(&format!(" {:<5} {:<4}", entry.kind_marker(), perm));
        }
        if show_value {
            let size = if modified {
                age_at(entry.modified, now)
            } else if entry.kind == FileKind::Directory {
                "-".into()
            } else {
                entry_size(entry)
            };
            metadata.push_str(&format!(" {size:>10}"));
        }
        if !metadata.is_empty() {
            row.push(Span::styled(
                metadata,
                if current {
                    style
                } else {
                    theme.fg(palette.muted)
                },
            ));
        }
        lines.push(Line::from(row));
    }
    if app.visible_count() == 0 && !app.directory_loading() {
        if let Some(error) = app.navigation_error() {
            lines.push(Line::styled(
                middle_clip(&escape_display(error), width),
                theme.danger(),
            ));
        } else {
            lines.push(Line::from(if filter.is_empty() {
                "Empty directory"
            } else {
                "No matching files"
            }));
        }
        if !editing {
            let hints = if filter.is_empty() {
                format!(
                    "{} refresh | {} parent",
                    action_key(app, "files", "refresh"),
                    action_key(app, "files", "parent")
                )
            } else {
                format!(
                    "{} edit filter | {} clear",
                    action_key(app, "files", "open_filter"),
                    action_key(app, "files", "cancel")
                )
            };
            lines.push(Line::styled(hints, theme.fg(palette.muted)));
        }
    }
    let mut block = panel_block(theme, "Files", Tone::Active);
    let count = app.visible_count();
    let position = if count == 0 { 0 } else { app.cursor() + 1 };
    let position = format!(" {position}/{count} ");
    if position.len() + 7 <= width {
        block = block.title_top(Line::styled(position, theme.fg(palette.value)).right_aligned());
    }
    if !editing {
        let job = app.job_progress().is_some() && frame.area().width < 120;
        let latest = app.logs().last().filter(|s| {
            !s.starts_with("sort ") && (!s.starts_with("copied ") || app.copy_buffer_len() == 0)
        });
        let status = if job {
            Some((job_banner(app), job_ink(app, theme)))
        } else if let Some(message) =
            latest.filter(|_| frame.area().width < 120 || !app.inspector_visible())
        {
            Some((escape_display(message), log_style(theme, message)))
        } else if !show_value {
            app.focused().map(|entry| {
                let size = if entry.kind == FileKind::Directory {
                    "directory".into()
                } else {
                    entry_size(entry)
                };
                (size, theme.fg(palette.key))
            })
        } else {
            None
        };
        let used = if let Some((message, ink)) = status.filter(|_| width >= 5) {
            let status = format!(" {} ", middle_clip(&message, width.saturating_sub(2)));
            let used = display_width(&status);
            block = block.title_bottom(Line::styled(status, ink));
            used
        } else {
            0
        };
        if frame.area().width < INLINE_PREVIEW_WIDTH {
            let sort = format!(" sort {} ", app.sort_label());
            if used + sort.len() < width {
                block =
                    block.title_bottom(Line::styled(sort, theme.fg(palette.muted)).right_aligned());
            }
        }
    }
    frame.render_widget(Paragraph::new(lines).block(block), area);
    if editing && area.height > 2 {
        let input = Rect::new(area.x + 1, area.y + 1, area.width.saturating_sub(2), 1);
        draw_input_field(frame, input, theme, "Filter  ", app);
    }
}

fn draw_fullscreen_preview(frame: &mut Frame, area: Rect, app: &App, theme: Theme) {
    let palette = theme.palette();
    let preview = app.preview();
    let is_log = matches!(app.mode(), Mode::Log | Mode::LogSearch);
    let finding = matches!(app.mode(), Mode::PreviewSearch | Mode::LogSearch);
    let title = if is_log {
        if app.log_paused() {
            "Log | paused"
        } else {
            "Log | following"
        }
    } else if app.structured_preview() {
        "Preview | structured"
    } else {
        "Preview | raw"
    };
    let mut block = panel_block(theme, title, Tone::Active);
    let inner = block.inner(area);
    let width = usize::from(inner.width);
    let matches = app.preview_matches();
    let active_match = app.preview_active_match();
    let active_line = active_match.and_then(|i| matches.get(i)).copied();
    let query = app.preview_search_query();
    let has_query = finding || !query.is_empty();
    let search_row = has_query && inner.height > 1;
    let text_height = inner.height.saturating_sub(u16::from(search_row));
    let rows = app.preview_rows(width, usize::from(text_height));
    let position = format!(
        " {}/{} ",
        (app.preview_offset() + 1).min(preview.lines.len()),
        preview.lines.len()
    );
    if position.width() + title.width() < width {
        block = block.title_top(Line::styled(position, theme.style(Tone::Value)).right_aligned());
    }
    let notice = if let Some(log) = app.log_snapshot() {
        let status = log
            .status
            .strip_prefix("Following; ")
            .unwrap_or(&log.status);
        let summary = if status == "Following" {
            format!("{} buffered", format_size(log.byte_count as u64))
        } else {
            status.to_owned()
        };
        let omitted = if log.omitted_lines > 0 {
            format!(" | {} omitted", log.omitted_lines)
        } else if log.truncated && status == "Following" {
            " | truncated".into()
        } else {
            String::new()
        };
        Some((
            format!("{summary}{omitted}"),
            if status.starts_with("Read error") {
                Tone::Danger
            } else if log.truncated || status != "Following" {
                Tone::Warn
            } else {
                Tone::Muted
            },
        ))
    } else if app.preview_loading() {
        Some(("Verifying preview".to_owned(), Tone::Warn))
    } else if preview.truncated {
        Some(("Preview truncated".to_owned(), Tone::Warn))
    } else {
        None
    };
    if let Some((status, tone)) = notice {
        block = block.title_bottom(Line::styled(
            format!(" {} ", middle_clip(&status, width.saturating_sub(2))),
            theme.style(tone),
        ));
    }
    frame.render_widget(block, area);
    if inner.is_empty() {
        return;
    }
    let mut lines = Vec::with_capacity(usize::from(text_height));
    for (index, line) in rows {
        let mut style = if matches.binary_search(&index).is_ok() {
            theme.chip(palette.selected_fg, palette.search_match)
        } else if preview.kind == crate::preview::PreviewKind::Error {
            theme.danger()
        } else {
            Style::default()
        };
        if Some(index) == active_line {
            style = style.add_modifier(Modifier::UNDERLINED | Modifier::BOLD);
        }
        if is_log && line.width() > width {
            let excerpt = if Some(index) == active_line && !query.is_empty() {
                log_match_excerpt(line, query, width)
            } else {
                truncate_display_width(line, width)
            };
            lines.push(Line::styled(excerpt, style));
        } else if !is_log && style == Style::default() {
            lines.push(preview_line(line, index, preview, theme));
        } else {
            lines.push(Line::styled(line, style));
        }
    }
    let body = Rect::new(
        inner.x,
        inner.y + u16::from(search_row),
        inner.width,
        text_height,
    );
    frame.render_widget(Paragraph::new(lines), body);
    if search_row {
        let field = Rect::new(inner.x, inner.y, inner.width, 1);
        if finding {
            let prompt = if is_log {
                "Find in paused log  "
            } else {
                "Find in preview  "
            };
            draw_input_field(frame, field, theme, prompt, app);
        } else {
            let label = if app.search_pending() {
                "Searching".to_owned()
            } else if matches.is_empty() {
                "No match".to_owned()
            } else {
                format!(
                    "match: {}/{}",
                    active_match.map_or(0, |i| i + 1),
                    matches.len()
                )
            };
            let prefix = format!("{label} | search: ");
            let query = middle_clip(&escape_display(query), width.saturating_sub(prefix.width()));
            frame.render_widget(
                Line::from(vec![
                    Span::styled(
                        prefix,
                        theme.bold(if matches.is_empty() {
                            Tone::Warn
                        } else {
                            Tone::Accent
                        }),
                    ),
                    Span::styled(query, theme.style(Tone::Value)),
                ]),
                field,
            );
        }
    }
}

fn log_match_excerpt(line: &str, query: &str, width: usize) -> String {
    let start = crate::viewport::Anchor::at_match(0, line, query).byte();
    if line[..start].width() + query.width() + 3 <= width {
        return truncate_display_width(line, width);
    }
    format!(
        "...{}",
        truncate_display_width(&line[start..], width.saturating_sub(3))
    )
}

fn display_width(value: &str) -> usize {
    UnicodeWidthStr::width(value)
}

fn truncate_display_width(value: &str, max_width: usize) -> String {
    if display_width(value) <= max_width {
        return value.to_string();
    }
    if max_width <= 3 {
        return ".".repeat(max_width);
    }
    let content_width = max_width - 3;
    let mut used = 0;
    let mut truncated = String::new();
    for ch in value.graphemes(true) {
        let width = ch.width();
        if used + width > content_width {
            break;
        }
        truncated.push_str(ch);
        used += width;
    }
    truncated.push_str("...");
    truncated
}

/// Clip in terminal cells, keeping identifying suffixes (versions, extensions)
/// and never cutting through a grapheme cluster.
fn middle_clip(value: &str, budget: usize) -> String {
    if value.width() <= budget {
        return value.to_owned();
    }
    if budget <= 3 {
        return ".".repeat(budget);
    }
    let room = budget - 3;
    let mut remaining = room;
    let mut end = value.len();
    for (i, g) in value.grapheme_indices(true).rev() {
        if remaining.saturating_sub(g.width()) < room / 2 || g.width() > remaining {
            break;
        }
        remaining -= g.width();
        end = i;
    }
    let mut start = 0;
    for g in value[..end].graphemes(true) {
        if g.width() > remaining {
            break;
        }
        remaining -= g.width();
        start += g.len();
    }
    format!("{}...{}", &value[..start], &value[end..])
}

fn compact_path(path: &std::path::Path, max_width: usize) -> String {
    compact_display_path(&display_path(path), max_width)
}

pub(crate) fn compact_display_path(full: &str, max_width: usize) -> String {
    if full.width() <= max_width || max_width <= 4 {
        return middle_clip(full, max_width);
    }
    // Prefer whole trailing components so sibling folders remain distinguishable.
    let mut start = None;
    for (idx, _) in full.rmatch_indices('/') {
        if full[idx..].width() + 3 > max_width {
            break;
        }
        start = Some(idx);
    }
    if let Some(idx) = start {
        return format!("...{}", &full[idx..]);
    }
    let name = full.rsplit('/').next().unwrap_or(full);
    middle_clip(name, max_width)
}

fn draw_preview(frame: &mut Frame, area: Rect, app: &App, theme: Theme) {
    use crate::preview::PreviewKind;
    let preview = app.preview();
    let width = area.width.saturating_sub(2) as usize;
    let rows = area.height.saturating_sub(2) as usize;
    let mut block = panel_block(theme, "Preview", Tone::Inactive);
    let mut lines = Vec::with_capacity(rows);
    // A missing or changing selection should never label the previous preview
    // as if it described the next file.
    if app.directory_loading() || app.focused().is_none() {
        let status = if app.directory_loading() {
            "Loading directory"
        } else if app.filter().is_empty() {
            "No file selected"
        } else {
            "No matching files"
        };
        frame.render_widget(
            Paragraph::new(status)
                .style(theme.style(Tone::Muted))
                .block(block),
            area,
        );
        return;
    }
    let name = preview
        .path
        .file_name()
        .map(crate::fs_core::display_os_str)
        .unwrap_or_default();
    let name = middle_clip(&name, width.saturating_sub(11));
    if !name.is_empty() {
        block = block
            .title_top(Line::styled(format!(" {name} "), theme.bold(Tone::Path)).right_aligned());
    }
    let formatted = app.structured_preview()
        && preview.kind == PreviewKind::Text
        && preview.lines.first().is_some_and(|line| {
            line.starts_with("[CSV") || line.starts_with("[JSON") || line.starts_with("[Diff")
        });
    let banner = if app.preview_loading() {
        Some(("Verifying".to_string(), Tone::Warn))
    } else if preview.kind == PreviewKind::Directory
        && (preview.truncated || preview.lines.len() > rows)
    {
        Some(("Folder sample".to_string(), Tone::Warn))
    } else if preview.truncated {
        Some(("Preview truncated".to_string(), Tone::Warn))
    } else if formatted {
        let label = preview.lines[0]
            .trim_start_matches('[')
            .split(';')
            .next()
            .unwrap_or_default();
        Some((label.replace(" · ", " | "), Tone::Muted))
    } else if preview.kind == PreviewKind::Text {
        Some((
            format!(
                "{} {}",
                preview.lines.len(),
                if preview.lines.len() == 1 {
                    "line"
                } else {
                    "lines"
                }
            ),
            Tone::Muted,
        ))
    } else {
        None
    };
    if let Some((message, tone)) = banner {
        block = block.title_bottom(Line::styled(format!(" {message} "), theme.style(tone)));
    }
    let skip = usize::from(formatted && !preview.truncated && !app.preview_loading());
    for (index, text) in preview.lines.iter().enumerate().skip(skip).take(rows) {
        if preview.kind == PreviewKind::Directory {
            let tone = if text.ends_with('/') {
                Tone::Accent
            } else if text.ends_with('@') {
                Tone::AccentAlt
            } else {
                Tone::Text
            };
            lines.push(Line::styled(middle_clip(text, width), theme.style(tone)));
        } else if preview.kind == PreviewKind::Error {
            lines.push(Line::styled(text.as_str(), theme.danger()));
        } else {
            lines.push(preview_line(text, index, preview, theme));
        }
    }
    let pane = Paragraph::new(lines).block(block);
    frame.render_widget(
        if preview.kind == PreviewKind::Directory {
            pane
        } else {
            pane.wrap(Wrap { trim: false })
        },
        area,
    );
}

/// Style only rows emitted by the built-in formatter. Preserve the exact
/// characters and whitespace so selection, search and raw data agree.
fn preview_line<'a>(
    text: &'a str,
    index: usize,
    preview: &crate::preview::Preview,
    theme: Theme,
) -> Line<'a> {
    let first = preview.lines.first().map_or("", String::as_str);
    if preview.kind != crate::preview::PreviewKind::Text {
        return Line::from(text);
    }
    if index == 0 && first.starts_with('[') {
        return Line::styled(
            text,
            theme.style(if first.contains("unavailable") {
                Tone::Warn
            } else {
                Tone::Title
            }),
        );
    }
    if first.starts_with("[Diff") {
        let tone = if text.starts_with("@@") {
            Tone::Accent
        } else if text.starts_with('+') {
            Tone::Ok
        } else if text.starts_with('-') {
            Tone::Danger
        } else {
            Tone::Text
        };
        return Line::styled(text, theme.style(tone));
    }
    if first.starts_with("[CSV") && text.contains(" | ") {
        let mut spans = Vec::new();
        for (i, column) in text.split(" | ").enumerate() {
            if i > 0 {
                spans.push(Span::styled(" | ", theme.style(Tone::Separator)));
            }
            spans.push(Span::styled(
                column,
                if i == 0 {
                    theme.style(Tone::Accent)
                } else {
                    theme.style(Tone::Value)
                },
            ));
        }
        return Line::from(spans);
    }
    if !first.starts_with('[')
        && let Some(full) = preview.lines.get(index)
        && full.starts_with(text)
    {
        let digits = text
            .trim_start()
            .bytes()
            .take_while(u8::is_ascii_digit)
            .count();
        let prefix_len = text.len() - text.trim_start().len() + digits;
        if digits > 0 && text[prefix_len..].starts_with("  ") {
            return Line::from(vec![
                Span::styled(&text[..prefix_len], theme.style(Tone::Muted)),
                Span::raw(&text[prefix_len..]),
            ]);
        }
    }
    Line::from(text)
}

fn draw_info(frame: &mut Frame, area: Rect, app: &App, theme: Theme) {
    let width = usize::from(area.width.saturating_sub(2));
    let focused = app.focused();
    let mut lines = Vec::new();
    if let Some(entry) = focused {
        lines.push(Line::styled(
            middle_clip(&entry.name, width),
            theme.bold(Tone::Title),
        ));
        lines.push(kv_line(theme, "Kind", entry.kind_marker()));
        lines.push(kv_line(theme, "Size", entry_size(entry)));
        lines.push(kv_line(
            theme,
            "Age",
            age_at(entry.modified, std::time::SystemTime::now()),
        ));
        lines.push(kv_line(
            theme,
            "Mode",
            if entry.readonly {
                "read-only"
            } else {
                "writable"
            },
        ));
        if let Some(target) = &entry.symlink_target {
            lines.push(Line::styled(
                format!("-> {}", compact_path(target, width.saturating_sub(3))),
                theme.style(Tone::Path),
            ));
        }
    } else {
        lines.push(Line::styled(
            if app.directory_loading() {
                "Loading directory"
            } else {
                "No item"
            },
            theme.style(Tone::Muted),
        ));
    }
    if app.job_active() {
        lines.push(Line::default());
        lines.push(section_line(theme, "TASK"));
        lines.push(Line::from(job_banner(app)));
        if app.job_progress().is_some_and(|p| p.cancelling) {
            lines.push(Line::from("Waiting for safe cleanup"));
        }
    } else if app.copy_buffer_len() > 0 {
        lines.push(Line::default());
        lines.push(section_line(theme, "TRANSFER"));
        for path in app.buffer_paths().take(3) {
            let name = path
                .file_name()
                .map(crate::fs_core::display_os_str)
                .unwrap_or_default();
            lines.push(Line::from(middle_clip(&name, width)));
        }
        if app.copy_buffer_len() > 3 {
            lines.push(Line::styled(
                format!("+ {} more", app.copy_buffer_len() - 3),
                theme.style(Tone::Muted),
            ));
        }
        lines.push(Line::styled(
            format!("To  {}", compact_path(app.cwd(), width.saturating_sub(4))),
            theme.style(Tone::Path),
        ));
        if let Some(hint) = crate::bindings::hint(app.keymap(), "files", "paste", "paste here") {
            lines.push(Line::styled(hint, theme.bold(Tone::Accent)));
        }
    } else if app.selected_len() > 0 {
        lines.push(Line::default());
        lines.push(section_line(theme, "MARKED"));
        for target in app.operation_target_labels(3) {
            lines.push(Line::from(compact_display_path(&target, width)));
        }
        if app.selected_len() > 3 {
            lines.push(Line::from(format!("+ {} more", app.selected_len() - 3)));
        }
    }
    let recent = app
        .logs()
        .iter()
        .rev()
        .filter(|log| !log.starts_with("copied ") && !log.starts_with("sort "))
        .take(2);
    for (i, log) in recent.enumerate() {
        if i == 0 {
            lines.push(Line::default());
            lines.push(section_line(theme, "RECENT"));
        }
        lines.push(Line::styled(escape_display(log), log_style(theme, log)));
    }
    frame.render_widget(
        Paragraph::new(lines)
            .block(panel_block(theme, "Inspector", Tone::Inactive))
            .wrap(Wrap { trim: false }),
        area,
    );
}

fn draw_compact_info(frame: &mut Frame, area: Rect, app: &App, theme: Theme) {
    let focused = app.focused();
    let target = focused
        .map(|entry| format!("{} {}", entry.kind_marker(), entry.name))
        .unwrap_or_else(|| "no item".to_string());
    let text = format!(
        "Status  {target} | selected {} | buf {}",
        app.selected_len(),
        app.copy_buffer_label()
    );
    let paragraph = Paragraph::new(truncate_display_width(
        &text,
        area.width.saturating_sub(2) as usize,
    ))
    .style(theme.fg(theme.palette().muted));
    frame.render_widget(paragraph, area);
}

fn action_key(app: &App, context: &str, action: &str) -> String {
    crate::bindings::label(app.keymap(), context, action).unwrap_or_else(|| "unbound".into())
}

fn job_ink(app: &App, theme: Theme) -> Style {
    if app.job_active() {
        return theme.bold(Tone::Accent);
    }
    let tone = match app.job_history().entries().front() {
        Some(entry) if entry.counts.failed > 0 => Tone::Danger,
        Some(entry) if entry.cancelled || entry.counts.skipped + entry.counts.remaining > 0 => {
            Tone::Warn
        }
        _ => Tone::Ok,
    };
    theme.bold(tone)
}

fn job_banner(app: &App) -> String {
    let Some(progress) = app.job_progress() else {
        return String::new();
    };
    let state = if app.job_active() {
        let status = if progress.cancelling {
            "cancelling"
        } else {
            "running"
        };
        format!(
            "{status} {}/{} {}",
            progress.completed,
            progress.total,
            format_size(progress.copied_bytes)
        )
    } else if let Some(entry) = app.job_history().entries().front() {
        let c = entry.counts;
        if c.failed > 0 {
            format!("{} failed", c.failed)
        } else if entry.cancelled {
            format!("cancelled, {} done", c.succeeded)
        } else if c.skipped > 0 {
            format!("{} skipped", c.skipped)
        } else if c.remaining > 0 {
            format!("{} remaining", c.remaining)
        } else {
            format!("{} done", c.succeeded)
        }
    } else {
        "finished".to_owned()
    };
    let jobs = crate::bindings::hint(app.keymap(), "files", "open_jobs", "jobs")
        .map(|key| format!(" | {key}"))
        .unwrap_or_default();
    format!("{} {state}{jobs}", progress.label)
}

impl RowIndex {
    /// Rebuild wraps only on width changes. Preserve the first visible
    /// grapheme, or keep the final page aligned to the end, across a resize.
    fn fit<'a>(
        &mut self,
        app: &App,
        width: usize,
        intro: usize,
        capacity: usize,
        count: usize,
        text: impl Fn(usize) -> Cow<'a, str>,
    ) -> (usize, usize) {
        let unchanged = self.offset > 0 && app.help_offset() == self.offset;
        let anchor = if unchanged
            && !self.at_end
            && self.offset >= self.intro
            && (width != self.width || intro != self.intro)
        {
            let visual = self.offset - self.intro;
            let i = self.starts.partition_point(|&row| row <= visual) - 1;
            let byte = crate::viewport::fragments(&text(i), self.width)
                .nth(visual - self.starts[i])
                .map_or(0, |(start, _)| start);
            Some((i, byte))
        } else {
            None
        };
        if self.width != width {
            self.width = width;
            self.starts = Vec::with_capacity(count + 1);
            let mut rows = 0;
            for i in 0..count {
                self.starts.push(rows);
                let value = text(i);
                // All control characters have been escaped before wrapping.
                rows += if value.len() <= width {
                    1
                } else if value.is_ascii() {
                    value.len().div_ceil(width)
                } else {
                    crate::viewport::fragments(&value, width).count()
                };
            }
            self.starts.push(rows);
        }
        let total = intro + self.total();
        if unchanged && self.at_end {
            app.set_overlay_offset(total.saturating_sub(capacity));
        } else if let Some((i, byte)) = anchor {
            let row = crate::viewport::fragments(&text(i), width)
                .take_while(|(start, _)| *start <= byte)
                .count()
                .saturating_sub(1);
            app.set_overlay_offset(intro + self.starts[i] + row);
        }
        self.offset = app.fit_overlay(total, capacity);
        self.intro = intro;
        self.at_end = total > capacity && self.offset + capacity == total;
        (self.offset, total)
    }

    fn total(&self) -> usize {
        *self.starts.last().expect("row count sentinel")
    }

    fn draw<'a>(
        &self,
        frame: &mut Frame,
        area: Rect,
        offset: usize,
        item: impl Fn(usize) -> (Cow<'a, str>, Style),
    ) {
        if area.is_empty() || offset >= self.total() {
            return;
        }
        let first = self.starts.partition_point(|&row| row <= offset) - 1;
        let mut y = area.y;
        for i in first..self.starts.len() - 1 {
            let (value, style) = item(i);
            let skip = offset.saturating_sub(self.starts[i]);
            for (_, part) in crate::viewport::fragments(&value, self.width).skip(skip) {
                frame.render_widget(
                    Span::styled(part, style),
                    Rect::new(area.x, y, area.width, 1),
                );
                y += 1;
                if y == area.bottom() {
                    return;
                }
            }
        }
    }
}

impl JobIndex {
    fn get<'a>(slot: &'a mut Option<Self>, entry: &HistoryEntry, app: &App) -> &'a mut Self {
        let failures_only = app.job_failures_only();
        // A new receipt can evict the details of an older entry even if its
        // ID stayed selected. The newest ID is the history revision.
        let newest = app.job_history().entries().front().map_or(0, |e| e.id);
        if slot.as_ref().is_none_or(|index| {
            index.id != entry.id || index.newest != newest || index.failures_only != failures_only
        }) {
            *slot = Some(Self {
                id: entry.id,
                newest,
                failures_only,
                rows: RowIndex::default(),
            });
        }
        slot.as_mut().expect("indexed receipt")
    }
}

// The receipt owns all detailed data. Only visible rows incur text allocation
// on subsequent frames, including when scrolling the failures-only view.
fn job_detail(entry: &HistoryEntry, failures_only: bool, i: usize) -> (Cow<'_, str>, Tone) {
    if failures_only {
        if let Some(failure) = entry.failures.get(i) {
            return (
                format!(
                    "FAILED {}: {}",
                    display_path(&failure.path),
                    escape_display(&failure.error)
                )
                .into(),
                Tone::Danger,
            );
        }
        let path = &entry.unprocessed[i - entry.failures.len()];
        return (
            format!("REMAINING {}", display_path(path)).into(),
            Tone::Warn,
        );
    }
    let detail = &entry.details[i];
    // A filename such as failed-report.txt says nothing about job outcome.
    let tone = match detail.split_whitespace().next() {
        Some("Failed") => Tone::Danger,
        Some("Remaining" | "Skipped") => Tone::Warn,
        Some("Succeeded") => Tone::Ok,
        _ => Tone::Text,
    };
    let text = if detail.chars().any(char::is_control) {
        Cow::Owned(escape_display(detail))
    } else {
        Cow::Borrowed(detail.as_str())
    };
    (text, tone)
}

fn add_wrapped(lines: &mut Vec<Line<'static>>, width: usize, value: String, style: Style) {
    if value.width() <= width {
        lines.push(Line::styled(value, style));
    } else {
        lines.extend(
            crate::viewport::fragments(&value, width)
                .map(|(_, part)| Line::styled(part.to_owned(), style)),
        );
    }
}

fn draw_jobs(frame: &mut Frame, area: Rect, app: &App, theme: Theme) -> bool {
    let mut block = panel_block(theme, "File jobs", Tone::Active);
    let inner = block.inner(area);
    if inner.is_empty() {
        frame.render_widget(block, area);
        return false;
    }
    let width = usize::from(inner.width);
    let mut lines = Vec::new();
    if app.job_active()
        && let Some(progress) = app.job_progress()
    {
        let state = if app.exit_after_job() {
            "exiting after cleanup"
        } else if progress.cancelling {
            "cancelling"
        } else {
            "running"
        };
        add_wrapped(
            &mut lines,
            width,
            format!(
                "{} {state} {}/{}",
                progress.label, progress.completed, progress.total
            ),
            theme.bold(if progress.cancelling {
                Tone::Warn
            } else {
                Tone::Accent
            }),
        );
    }
    if let Some(entry) = app.selected_job() {
        let number = format!(
            "{}/{}",
            app.history_index() + 1,
            app.job_history().entries().len()
        );
        let task = format!("#{id} {kind}", id = entry.id, kind = entry.kind.label());
        let title = format!(" RECENT TASK {number} | {task} ");
        let label = if title.len() + 10 <= width {
            title
        } else {
            format!(" {number} | {task} ")
        };
        if label.len() + 10 <= width {
            block = block.title_top(Line::styled(label, theme.bold(Tone::Accent)).right_aligned());
        } else {
            add_wrapped(
                &mut lines,
                width,
                label.trim().to_owned(),
                theme.bold(Tone::Accent),
            );
        }
        let counts = entry.counts;
        let tone = if counts.failed > 0 {
            Tone::Danger
        } else if entry.cancelled || counts.skipped + counts.remaining > 0 {
            Tone::Warn
        } else {
            Tone::Ok
        };
        let mut summary = String::new();
        for (n, what) in [
            (counts.succeeded, "done"),
            (counts.failed, "failed"),
            (counts.skipped, "skipped"),
            (counts.remaining, "remaining"),
        ] {
            if width < 60 && n == 0 && matches!(what, "skipped" | "remaining") {
                continue;
            }
            let word = format!("{n} {what}");
            if !summary.is_empty() {
                if summary.len() + word.len() + 3 <= width {
                    summary.push_str(" / ");
                } else {
                    add_wrapped(
                        &mut lines,
                        width,
                        std::mem::take(&mut summary),
                        theme.bold(tone),
                    );
                }
            }
            summary.push_str(&word);
        }
        add_wrapped(&mut lines, width, summary, theme.bold(tone));
        if entry.cancelled {
            add_wrapped(
                &mut lines,
                width,
                "Cancelled. Completed items remain.".into(),
                theme.style(Tone::Warn),
            );
        }
    }
    // Keep the current task and outcome in view, always leaving at least
    // one row for scrolling on short terminals.
    let pinned = lines.len().min(usize::from(inner.height.saturating_sub(1)));
    if app.job_active()
        && let Some(progress) = app.job_progress()
    {
        let mut stats = format!("Copied {}", format_size(progress.copied_bytes));
        if let Some(elapsed) = app.job_elapsed().filter(|d| d.as_secs_f64() >= 0.5) {
            let speed = (progress.copied_bytes as f64 / elapsed.as_secs_f64()) as u64;
            stats.push_str(&format!(" / mean {}/s", format_size(speed)));
        }
        add_wrapped(&mut lines, width, stats, theme.style(Tone::Value));
        if let Some(path) = &progress.current_path {
            add_wrapped(
                &mut lines,
                width,
                format!("Current: {}", display_path(path)),
                theme.style(Tone::Path),
            );
        }
        add_wrapped(
            &mut lines,
            width,
            "Cancelling keeps completed items.".into(),
            theme.style(Tone::Warn),
        );
    }
    let mut layout = app.page_layout.borrow_mut();
    let mut details = app.selected_job().map(|entry| {
        if entry.omitted_details > 0 || entry.omitted_retry_items > 0 {
            add_wrapped(
                &mut lines,
                width,
                format!(
                    "Omitted: {} details / {} retry paths",
                    entry.omitted_details, entry.omitted_retry_items
                ),
                theme.style(Tone::Warn),
            );
        }
        if entry.omitted_retry_items > 0 || !entry.retry_context_retained {
            add_wrapped(
                &mut lines,
                width,
                "Retry unavailable. Incomplete record.".into(),
                theme.style(Tone::Warn),
            );
        }
        let stats =
            if entry.copied_bytes > 0 || matches!(entry.kind, crate::jobs::JobKind::Copy { .. }) {
                format!(
                    "Copied {} / {:.2}s",
                    format_size(entry.copied_bytes),
                    entry.elapsed.as_secs_f64()
                )
            } else {
                format!("Elapsed {:.2}s", entry.elapsed.as_secs_f64())
            };
        add_wrapped(&mut lines, width, stats, theme.style(Tone::Muted));
        if let Some(path) = &entry.destination {
            add_wrapped(
                &mut lines,
                width,
                format!("Destination: {}", display_path(path)),
                theme.style(Tone::Path),
            );
        }
        let index = JobIndex::get(&mut layout.job, entry, app);
        let count = if index.failures_only {
            entry.failures.len() + entry.unprocessed.len()
        } else {
            entry.details.len()
        };
        if count == 0 {
            let message =
                if index.failures_only && entry.counts.failed + entry.counts.remaining == 0 {
                    "No failed or remaining items."
                } else {
                    "No retained details. Counts are complete."
                };
            add_wrapped(&mut lines, width, message.into(), theme.style(Tone::Muted));
        }
        (entry, index, count)
    });
    if details.is_none() && !app.job_active() {
        add_wrapped(
            &mut lines,
            width,
            "No file jobs yet. Copy, move or recover an item to see its result here.".into(),
            theme.style(Tone::Muted),
        );
    }
    let capacity = usize::from(inner.height) - pinned;
    let intro = lines.len() - pinned;
    let (offset, total) = if let Some((entry, index, count)) = &mut details {
        index.rows.fit(app, width, intro, capacity, *count, |i| {
            job_detail(entry, index.failures_only, i).0
        })
    } else {
        (app.fit_overlay(intro, capacity), intro)
    };
    let mut free = width;
    if total > capacity {
        let range = format!(" {}-{}/{} ", offset + 1, offset + capacity, total);
        free = free.saturating_sub(range.len() + 1);
        block = block.title_bottom(Line::styled(range, theme.style(Tone::Value)).right_aligned());
    }
    if details.is_some() {
        let label = if app.job_failures_only() {
            if free >= 26 {
                " View: failed / remaining "
            } else {
                " Filtered "
            }
        } else if free >= 43
            && !app.job_active()
            && app.keymap().label("jobs", "export_job").is_some()
        {
            " View: all outcomes | Export before exiting "
        } else {
            " All outcomes "
        };
        if label.len() <= free {
            block = block.title_bottom(Line::styled(label, theme.style(Tone::Muted)));
        }
    }
    frame.render_widget(block, area);
    let mut y = inner.y;
    for (i, line) in lines.into_iter().enumerate() {
        if (pinned..pinned + offset).contains(&i) {
            continue;
        }
        if y == inner.bottom() {
            break;
        }
        frame.render_widget(line, Rect::new(inner.x, y, inner.width, 1));
        y += 1;
    }
    if let Some((entry, index, _)) = details {
        let body = Rect::new(inner.x, y, inner.width, inner.bottom() - y);
        index
            .rows
            .draw(frame, body, offset.saturating_sub(intro), |i| {
                let (text, tone) = job_detail(entry, index.failures_only, i);
                (text, theme.style(tone))
            });
    }
    total > capacity
}

fn draw_places(frame: &mut Frame, area: Rect, app: &App, theme: Theme) {
    frame.render_widget(Clear, area);
    let entries = app.places_entries();
    let mut lines = vec![Line::default()];
    if !app.places_enabled() {
        lines.push(Line::from("History off (TERSH_PLACES=off)"));
    } else if entries.is_empty() {
        lines.push(Line::from(if app.places_query().is_empty() {
            "No saved directories"
        } else {
            "No matching places"
        }));
    }
    if let Some(error) = app.navigation_error() {
        lines.push(Line::from(Span::styled(
            truncate_display_width(
                &escape_display(error),
                area.width.saturating_sub(2) as usize,
            ),
            theme.danger(),
        )));
    }
    let capacity = area.height.saturating_sub(2 + lines.len() as u16) as usize;
    let start = visible_entry_start(app.places_cursor(), entries.len(), capacity);
    for (i, place) in entries.iter().enumerate().skip(start).take(capacity) {
        let text = format!(
            "{} {} {}",
            if i == app.places_cursor() { ">" } else { " " },
            if place.pinned { "*" } else { " " },
            compact_path(&place.path, area.width.saturating_sub(7) as usize)
        );
        lines.push(Line::from(Span::styled(
            text,
            if i == app.places_cursor() {
                theme.selected()
            } else {
                theme.fg(theme.palette().path)
            },
        )));
    }
    frame.render_widget(
        Paragraph::new(lines).block(base_block().borders(Borders::ALL).title(panel_title(
            theme,
            format!("Places | {} shown | * pinned", entries.len()),
        ))),
        area,
    );
    if area.height > 2 {
        crate::theme::draw_query(
            frame,
            Rect::new(area.x + 1, area.y + 1, area.width.saturating_sub(2), 1),
            theme,
            "Find: ",
            &escape_display(app.places_query()),
        );
    }
}

fn draw_trash(frame: &mut Frame, area: Rect, app: &App, theme: Theme) {
    frame.render_widget(Clear, area);
    let mut lines = Vec::new();
    if let Some(error) = app.trash_error() {
        lines.push(Line::from(Span::styled(
            escape_display(error),
            theme.danger(),
        )));
    }
    if app.trash_loading() {
        lines.push(Line::styled(
            "Loading recovery entries",
            theme.style(Tone::Warn),
        ));
    } else if app.trash_entries().is_empty() {
        lines.push(Line::from("No restorable items in this work root"));
        lines.push(Line::from(
            "Legacy trash has no recorded original location.",
        ));
    }
    let capacity = area.height.saturating_sub(2 + lines.len() as u16) as usize;
    let start = app
        .trash_cursor()
        .saturating_add(1)
        .saturating_sub(capacity);
    for (index, entry) in app
        .trash_entries()
        .iter()
        .enumerate()
        .skip(start)
        .take(capacity)
    {
        let text = format!(
            "{} {}",
            if index == app.trash_cursor() {
                ">"
            } else {
                " "
            },
            compact_path(&entry.original_path, area.width.saturating_sub(4) as usize)
        );
        lines.push(Line::from(Span::styled(
            text,
            if index == app.trash_cursor() {
                theme.selected()
            } else {
                theme.fg(theme.palette().path)
            },
        )));
    }
    frame.render_widget(
        Paragraph::new(lines).block(base_block().borders(Borders::ALL).title(panel_title(
            theme,
            format!("Trash recovery | {} receipts", app.trash_entries().len()),
        ))),
        area,
    );
}

fn draw_footer(frame: &mut Frame, area: Rect, app: &App, theme: Theme, scrollable: bool) {
    let context = app.key_context();
    let compact = footer_compact(area.width, 60);
    let mut pieces = Vec::new();
    if app.pending_y() {
        pieces.push("y_".into());
    } else if app.pending_g() {
        pieces.push("g_".into());
    } else if app.mode() == Mode::Filter {
        pieces.push("filter".into());
    }
    let mut add = |action: &str, description: &str| {
        if action == "cancel" {
            pieces.push(format!(
                "{}{}",
                crate::bindings::cancel_label(app.keymap(), context, compact),
                if compact {
                    String::new()
                } else {
                    format!(" {description}")
                }
            ));
        } else if let Some(hint) = crate::bindings::hint(app.keymap(), context, action, description)
        {
            pieces.push(
                if context == "files" && action == "open" && area.width >= 60 {
                    format!("next: {hint}")
                } else {
                    hint
                },
            );
        }
    };
    match context {
        "files" => {
            add("quit", "quit");
            add("open_help", "help");
            add("open_actions", "actions");
            add(
                "cancel",
                if app.selected_len() > 0 {
                    "clear marks"
                } else if !app.filter().is_empty() {
                    "clear filter"
                } else {
                    "clear"
                },
            );
            add("open_filter", "filter");
            if app.pending_y() {
                add("copy", "copy");
                add("copy_name", "name");
                add("copy_relative_path", "rel");
                add("copy_absolute_path", "abs");
            } else if app.pending_g() {
                add("first", "top");
                add("last", "bottom");
            } else {
                if app.job_active() {
                    add("open_jobs", "jobs");
                    add("cancel_job", "cancel job");
                } else if app.copy_buffer_len() > 0 {
                    add("paste", "paste");
                }
                if app.focused().is_some()
                    && (!compact || app.copy_buffer_len() == 0 || app.job_active())
                {
                    add(
                        "open",
                        match app.focused().map(|e| e.kind) {
                            Some(FileKind::Directory) => {
                                if area.width < 60 {
                                    "open"
                                } else {
                                    "open dir"
                                }
                            }
                            Some(FileKind::File) => {
                                if area.width < 60 {
                                    "view"
                                } else {
                                    "preview file"
                                }
                            }
                            _ => "inspect",
                        },
                    );
                }
                let file = app
                    .focused()
                    .is_some_and(|entry| entry.kind == FileKind::File);
                if file && !app.job_active() {
                    add("edit", "edit");
                }
                if app.focused().is_some() {
                    add("toggle_select", "mark");
                    add("copy", "copy");
                }
                add("parent", "parent");
                if !compact {
                    add("cycle_sort", "sort");
                    if !app.job_active() {
                        add("open_jobs", "jobs");
                    }
                    add("open_trash", "trash recovery");
                    add("open_places", "places");
                    if file {
                        add("open_log", "follow log");
                    }
                    if area.width >= 120 {
                        add("toggle_inspector", "inspector");
                    }
                }
            }
        }
        "preview" => {
            add("cancel", "close");
            add("open_actions", "actions");
            add("half_down", "page down");
            add("half_up", "page up");
            add("open_preview_search", "find");
            if !app.preview_matches().is_empty() {
                add("preview_search_next", "next");
                add("preview_search_prev", "previous");
            }
            if app
                .focused()
                .is_some_and(|entry| entry.kind == FileKind::File)
            {
                if !app.job_active() {
                    add("edit", "edit");
                }
                add("toggle_structured", "raw/structured");
                add("open_log", "follow log");
            }
            add("open_jobs", "jobs");
            if app.job_active() {
                add("cancel_job", "cancel job");
            }
        }
        "log" => {
            add("cancel", "close");
            add(
                "toggle_log_pause",
                if app.log_paused() { "resume" } else { "pause" },
            );
            add("open_preview_search", "find");
            add("open_actions", "actions");
            if !app.preview_matches().is_empty() {
                add("preview_search_next", "next");
                add("preview_search_prev", "previous");
            }
            add("half_down", "down");
            add("half_up", "up");
        }
        "places" => {
            add("submit", "open");
            add("cancel", "back");
            add("pin_place", "pin");
            add("remove_place", "forget");
            add("clear_recent", "clear recent");
            add("down", "next");
        }
        "help" => {
            add("cancel", "close");
            if scrollable {
                add("down", "scroll");
                add("up", "up");
            }
        }
        "actions" => {
            add("cancel", "cancel");
            if let Some(menu) = app.actions() {
                if menu.can_run() {
                    add("submit", "run");
                } else {
                    add("backspace", "erase");
                }
                if menu.has_multiple_matches() {
                    add("down", "next");
                    add("up", "previous");
                }
            }
        }
        "trash" => {
            add("cancel", "back");
            if !app.trash_entries().is_empty() {
                add("restore", "restore");
            }
            add("refresh", "refresh");
            add("down", "down");
            add("up", "up");
        }
        "jobs" => {
            add("cancel", "back");
            if app.job_active() {
                add("cancel_job", "cancel job");
            }
            if let Some(entry) = app.selected_job() {
                if !app.job_active() {
                    if entry.retry_context_retained
                        && entry.omitted_retry_items == 0
                        && (!entry.failures.is_empty() || !entry.unprocessed.is_empty())
                    {
                        add(
                            "retry_job",
                            if compact { "retry" } else { "retry unresolved" },
                        );
                    }
                    add("export_job", "export");
                }
                if app.history_index() > 0 {
                    add("previous_job", "newer");
                }
                if app.history_index() + 1 < app.job_history().entries().len() {
                    add("next_job", "older");
                }
                add(
                    "toggle_job_filter",
                    if app.job_failures_only() {
                        "all"
                    } else {
                        "failures"
                    },
                );
                if scrollable {
                    add("down", "scroll");
                }
            }
        }
        _ => {
            add("cancel", "cancel");
            add(
                "submit",
                match app.mode() {
                    Mode::Filter => "apply",
                    Mode::PreviewSearch | Mode::LogSearch => "find",
                    Mode::ExportJob => "export",
                    Mode::ConfirmRestore => "restore",
                    _ => "confirm",
                },
            );
            if app.mode() != Mode::ConfirmRestore {
                add("backspace", "erase");
                if !compact
                    && matches!(
                        app.mode(),
                        Mode::Rename
                            | Mode::MoveTo
                            | Mode::CopyTo
                            | Mode::Goto
                            | Mode::ExportJob
                            | Mode::Filter
                            | Mode::PreviewSearch
                            | Mode::LogSearch
                    )
                {
                    add("clear_before_cursor", "clear left");
                    for (left, right, label) in [
                        ("cursor_left", "cursor_right", "move"),
                        ("line_start", "line_end", "edges"),
                    ] {
                        if let (Some(a), Some(b)) = (
                            crate::bindings::label(app.keymap(), context, left),
                            crate::bindings::label(app.keymap(), context, right),
                        ) {
                            pieces.push(format!("{a}/{b} {label}"));
                        }
                    }
                }
            }
        }
    }
    // Emergency exit is deliberately immutable in the validated keymap.
    pieces.insert(
        1.min(pieces.len()),
        if compact {
            "^C".into()
        } else if app.job_active() {
            "^C exit safely".into()
        } else {
            "^C force".into()
        },
    );
    if let Some(hint) = app.chord_hint() {
        pieces.insert(0, hint);
    }
    let text = pieces.join(" | ");
    frame.render_widget(
        Paragraph::new(footer_rows(theme, &text, area.width, area.height as usize)),
        area,
    );
}

fn draw_help(frame: &mut Frame, area: Rect, app: &App, theme: Theme) -> bool {
    let mut block = panel_block(
        theme,
        format!(
            "Help: {} | {} close",
            app.help_context(),
            action_key(app, "help", "cancel")
        ),
        Tone::Active,
    );
    let inner = block.inner(area);
    if inner.is_empty() {
        frame.render_widget(block, area);
        return false;
    }
    let width = usize::from(inner.width);
    let capacity = usize::from(inner.height);
    let mut layout = app.page_layout.borrow_mut();
    let context = app.help_context();
    // App::set_keymap clears the per-workbench layout before replacing keys.
    if layout.help.as_ref().is_none_or(|h| h.context != context) {
        layout.help = Some(HelpIndex {
            context: context.to_owned(),
            lines: crate::bindings::help_lines(app.keymap(), context),
            rows: RowIndex::default(),
        });
    }
    let help = layout.help.as_mut().expect("indexed help");
    let (offset, total) = help
        .rows
        .fit(app, width, 0, capacity, help.lines.len(), |i| {
            Cow::Borrowed(&help.lines[i])
        });
    if total > capacity {
        let progress = format!(" {}-{}/{} ", offset + 1, offset + capacity, total);
        block =
            block.title_bottom(Line::styled(progress, theme.style(Tone::Value)).right_aligned());
    }
    frame.render_widget(block, area);
    help.rows.draw(frame, inner, offset, |i| {
        (Cow::Borrowed(&help.lines[i]), Style::default())
    });
    total > capacity
}

fn draw_input_field(frame: &mut Frame, area: Rect, theme: Theme, prompt: &str, app: &App) {
    let (before, after) = app.input_parts();
    crate::theme::draw_field(
        frame,
        area,
        theme,
        prompt,
        &escape_display(before),
        &escape_display(after),
    );
}

fn draw_input_modal(frame: &mut Frame, area: Rect, app: &App, theme: Theme) {
    frame.render_widget(Clear, area);
    let mode = app.mode();
    let (title, tone, field, submit) = match mode {
        Mode::ConfirmDelete => ("DANGER", Tone::Danger, "typed: ", "delete"),
        Mode::ConfirmTrash => ("TRASH", Tone::Warn, "typed: ", "trash"),
        Mode::Conflict => ("CONFLICT", Tone::Warn, "choice: ", "apply"),
        Mode::ConfirmRestore => ("Restore confirmation", Tone::Active, "", "restore"),
        Mode::Goto => ("Go to directory", Tone::Active, "Path  ", "open"),
        Mode::Rename => ("Rename focused item", Tone::Active, "Name  ", "rename"),
        Mode::CopyTo => ("Copy selected/focused", Tone::Active, "To  ", "copy"),
        Mode::MoveTo => ("Move selected/focused", Tone::Active, "To  ", "move"),
        Mode::ExportJob => ("Export selected task", Tone::Active, "Path  ", "export"),
        _ => return,
    };
    let mut block = modal_block(theme, title, tone);
    let inner = block.inner(area);
    if inner.is_empty() {
        frame.render_widget(block, area);
        return;
    }
    let width = usize::from(inner.width);
    let keys = format!(
        " {} {submit} | {} cancel ",
        action_key(app, "input", "submit"),
        action_key(app, "input", "cancel")
    );
    if keys.width() <= width {
        block = block.title_bottom(Line::styled(keys, theme.bold(Tone::Key)).right_aligned());
    }
    frame.render_widget(block, area);
    let room = inner.height.saturating_sub(u16::from(!field.is_empty())) as usize;
    let mut lines = Vec::new();
    let path_line = |label: &str, path: &std::path::Path| {
        Line::from(vec![
            Span::styled(label.to_owned(), theme.style(Tone::Key)),
            Span::styled(
                compact_path(path, width.saturating_sub(label.width())),
                theme.style(Tone::Path),
            ),
        ])
    };
    match mode {
        Mode::ConfirmTrash | Mode::ConfirmDelete => {
            let (required, prompt, consequence) = if mode == Mode::ConfirmDelete {
                ("delete", "Permanent delete", "Cannot be undone")
            } else {
                (
                    "trash",
                    "Move to .tersh-trash",
                    "Recover from Trash recovery",
                )
            };
            lines.push(Line::styled(
                format!("{prompt}: type {required}"),
                theme.bold(tone),
            ));
            let count = app.operation_target_count();
            let targets = format!("targets: {count} {}", app.operation_target_source());
            let decision = format!("required: {required}");
            lines.push(if targets.width() + decision.width() + 3 <= width {
                Line::from(format!("{targets} | {decision}"))
            } else {
                Line::from(targets)
            });
            let max_shown = room.saturating_sub(lines.len()).min(3);
            for (i, path) in app
                .operation_target_labels(max_shown)
                .into_iter()
                .enumerate()
            {
                let prefix = format!("{}. ", i + 1);
                lines.push(Line::styled(
                    format!(
                        "{prefix}{}",
                        compact_display_path(&path, width.saturating_sub(prefix.len()))
                    ),
                    theme.bold(Tone::Path),
                ));
            }
            if count > max_shown {
                lines.push(Line::from(format!("+ {} more", count - max_shown)));
            }
            lines.push(Line::styled(consequence, theme.style(tone)));
        }
        Mode::ConfirmRestore => {
            if let Some(path) = app.restore_target() {
                if let Some(name) = path.file_name() {
                    lines.push(Line::styled(
                        middle_clip(&escape_display(&name.to_string_lossy()), width),
                        theme.bold(Tone::Value),
                    ));
                }
                lines.push(path_line("Original: ", path));
                lines.push(Line::styled(
                    "Never overwrite an existing item",
                    theme.style(Tone::Warn),
                ));
            }
        }
        Mode::Conflict => {
            let count = app.conflict_count();
            let title = format!("Destination already exists | conflicts: {count}");
            lines.push(Line::styled(
                if title.width() <= width {
                    title
                } else {
                    format!("conflicts: {count} existing")
                },
                theme.bold(Tone::Warn),
            ));
            lines.push(Line::from("type skip to keep existing items"));
            if app.conflict_allows_replace() {
                lines.push(Line::styled(
                    "type replace to overwrite",
                    theme.bold(Tone::Danger),
                ));
            }
            for (i, target) in app.conflict_target_labels(3).into_iter().enumerate() {
                lines.push(Line::styled(
                    format!(
                        "{}. {}",
                        i + 1,
                        compact_display_path(&target, width.saturating_sub(3))
                    ),
                    theme.bold(Tone::Path),
                ));
            }
            if let Some(destination) = app.conflict_destination() {
                lines.push(path_line("To: ", destination));
            }
        }
        Mode::CopyTo | Mode::MoveTo => {
            let count = app.operation_target_count();
            if let Some(first) = app.operation_target_first() {
                lines.push(path_line(
                    &format!("{count} {}  ", app.operation_target_source()),
                    &first,
                ));
            } else {
                lines.push(Line::styled("No items selected", theme.style(Tone::Warn)));
            }
        }
        Mode::ExportJob => lines.push(Line::from("New JSON file only. No overwrite.")),
        Mode::Rename => {
            if let Some(entry) = app.focused() {
                lines.push(path_line("From  ", &entry.path));
            }
        }
        Mode::Goto => lines.push(path_line("From  ", app.cwd())),
        _ => {}
    }
    if let Some(error) = app.navigation_error().filter(|_| {
        matches!(
            mode,
            Mode::Goto | Mode::ExportJob | Mode::CopyTo | Mode::MoveTo | Mode::Rename
        )
    }) {
        let error = Line::styled(middle_clip(&escape_display(error), width), theme.danger());
        lines.truncate(room.saturating_sub(1));
        lines.push(error);
    } else if mode == Mode::Goto && app.directory_loading() {
        lines.push(Line::styled("Loading directory", theme.style(Tone::Warn)));
    }
    frame.render_widget(
        Paragraph::new(lines),
        Rect::new(inner.x, inner.y, inner.width, room as u16),
    );
    if !field.is_empty() {
        draw_input_field(
            frame,
            Rect::new(inner.x, inner.bottom() - 1, inner.width, 1),
            theme,
            field,
            app,
        );
    }
}

fn file_row_style(
    theme: Theme,
    kind: crate::fs_core::FileKind,
    readonly: bool,
    buffer_mark: &str,
) -> Style {
    let palette = theme.palette();
    if buffer_mark == "C" {
        return theme.fg_bold(palette.copy);
    }
    if buffer_mark == "X" {
        return theme.fg_bold(palette.cut);
    }
    if readonly {
        return theme.fg(palette.warn);
    }
    match kind {
        crate::fs_core::FileKind::Directory => theme.fg(palette.accent),
        crate::fs_core::FileKind::File => theme.fg(palette.value),
        crate::fs_core::FileKind::Symlink => theme.fg(palette.accent_alt),
        crate::fs_core::FileKind::Other => theme.fg(palette.inactive),
    }
}

fn log_style(theme: Theme, log: &str) -> Style {
    let palette = theme.palette();
    let lower = log.to_ascii_lowercase();
    if lower.contains("error") || lower.contains("failed") || lower.contains("rejected") {
        theme.fg(palette.danger)
    } else if lower.contains("skipped") || lower.contains("conflict") {
        theme.fg(palette.warn)
    } else if lower.contains("copied")
        || lower.contains("moved")
        || lower.contains("renamed")
        || lower.contains("trashed")
        || lower.contains("pasted")
    {
        theme.fg(palette.ok)
    } else {
        theme.fg(palette.muted)
    }
}

fn visible_entry_start(cursor: usize, total_entries: usize, entry_capacity: usize) -> usize {
    if entry_capacity == 0 || total_entries <= entry_capacity {
        return 0;
    }
    cursor
        .saturating_add(1)
        .saturating_sub(entry_capacity)
        .min(total_entries.saturating_sub(entry_capacity))
}

fn command_overlay_rect(area: Rect, mode: Mode) -> Rect {
    let height = match mode {
        Mode::ConfirmTrash | Mode::ConfirmDelete | Mode::Conflict => 10,
        Mode::ConfirmRestore => 6,
        _ => 5,
    }
    .min(area.height);
    let width = if area.width < 60 {
        area.width
    } else {
        (area.width - 6).min(94)
    };
    Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    )
}

/// A relative age at draw time; never schedule a timer just for this label.
fn age_at(modified: Option<std::time::SystemTime>, now: std::time::SystemTime) -> String {
    let Some(at) = modified else {
        return "--".into();
    };
    let Ok(age) = now.duration_since(at) else {
        return "future".into();
    };
    let seconds = age.as_secs();
    match seconds {
        0..60 => "<1m".into(),
        60..3600 => format!("{}m", seconds / 60),
        3600..86400 => format!("{}h {}m", seconds / 3600, seconds / 60 % 60),
        86400..604800 => format!("{}d {}h", seconds / 86400, seconds / 3600 % 24),
        _ => format!("{}d", seconds / 86400),
    }
}

fn entry_size(entry: &crate::fs_core::FileEntry) -> String {
    if entry.kind == FileKind::Directory {
        "not scanned".into()
    } else {
        format_size(entry.size)
    }
}
fn selection_size(app: &App) -> String {
    if app.selected_len() == 0 {
        return format_size(0);
    }
    let (bytes, dirs) = app.selection_summary();
    if dirs == 0 {
        format_size(bytes)
    } else if bytes == 0 {
        format!("{dirs} dir(s)")
    } else {
        format!("{} + {dirs} dir(s)", format_size(bytes))
    }
}
