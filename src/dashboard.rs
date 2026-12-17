//! First screen: everything that matters to close the day well, meant to stay open on a side monitor.
use crate::{
    api::{Snapshot, Task},
    config, focus, preview, sidebar, tree,
    wellness::{self, Phase, Timer},
};
use chrono::NaiveDate;
use ratatui::{prelude::*, widgets::*};
use unicode_width::UnicodeWidthStr;

pub struct Dash<'a> {
    pub data: &'a Snapshot,
    pub timer: &'a Timer,
    /// Today's pending tasks, in the same order as the Today view (selection indexes into it).
    pub rows: &'a [tree::Row<'a>],
    pub selected: usize,
    pub focused: bool,
    /// Yesterday's history was requested and has not arrived yet.
    pub yesterday_loading: bool,
    /// Selected habit while the habits panel has the cursor.
    pub habit_cursor: Option<usize>,
    /// Selected task while the done-today panel has the cursor.
    pub done_cursor: Option<usize>,
}

struct Palette {
    fg: Color,
    muted: Color,
    accent: Color,
    success: Color,
    danger: Color,
    selection: Color,
    surface: Color,
    heading: Color,
}

pub const HINTS: &str =
    "j/k move · x / Space done · Enter open · a add · Tab habits · s timer · t activity · n next";
pub const HABIT_HINTS: &str =
    "j/k move · x / Space check habit · Tab done today · Esc tasks · s timer";
pub const DONE_HINTS: &str = "j/k move · x / Space reopen · Tab back to tasks · s timer";

pub fn completed_on(data: &Snapshot, day: NaiveDate) -> Vec<&Task> {
    let mut tasks: Vec<&Task> = data
        .completed
        .iter()
        .filter(|t| !t.is_note() && completed_day(t, data) == Some(day))
        .collect();
    tasks.sort_by(|a, b| completed_time(b).cmp(completed_time(a)));
    tasks.dedup_by(|a, b| a.id == b.id);
    tasks
}
fn completed_time(task: &Task) -> &str {
    task.extra
        .get("completedTime")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
}
fn completed_day(task: &Task, data: &Snapshot) -> Option<NaiveDate> {
    let value = task.extra.get("completedTime")?.as_str()?;
    sidebar::date(value, &Task::default(), data)
}
/// Local "HH:MM" of an RFC 3339 timestamp, in the account's time zone.
fn local_time(value: &str, data: &Snapshot) -> Option<String> {
    let parsed = chrono::DateTime::parse_from_rfc3339(value)
        .or_else(|_| chrono::DateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S%.f%z"))
        .ok()?;
    Some(
        match data
            .time_zone
            .as_deref()
            .and_then(|s| s.parse::<chrono_tz::Tz>().ok())
        {
            Some(tz) => parsed.with_timezone(&tz).format("%H:%M").to_string(),
            None => parsed
                .with_timezone(&chrono::Local)
                .format("%H:%M")
                .to_string(),
        },
    )
}
/// Short schedule label: overdue date, or the time for timed tasks due today.
fn when(task: &Task, data: &Snapshot, today: NaiveDate) -> Option<(String, bool)> {
    let raw = task.due_date.as_deref()?;
    let day = sidebar::date(raw, task, data)?;
    if day < today {
        let days = (today - day).num_days();
        return Some((
            if days == 1 {
                "yesterday".into()
            } else {
                day.format("%d/%m").to_string()
            },
            true,
        ));
    }
    let all_day = task.extra.get("isAllDay").and_then(|v| v.as_bool()) == Some(true);
    (!all_day)
        .then(|| local_time(raw, data))
        .flatten()
        .map(|t| (t, false))
}
fn project_name(data: &Snapshot, id: &str) -> String {
    if data.inbox_id.as_deref() == Some(id) || id == "inbox" {
        return "Inbox".into();
    }
    data.projects
        .iter()
        .find(|p| p.id == id)
        .map(|p| p.name.clone())
        .unwrap_or_default()
}
fn fit(text: &str, width: usize) -> String {
    let text = text.replace(['\n', '\r'], " ");
    if text.width() <= width {
        return text;
    }
    let mut out = String::new();
    for ch in text.chars() {
        if out.width() + ch.to_string().width() + 1 > width {
            break;
        }
        out.push(ch);
    }
    out.push('…');
    out
}
fn bar(ratio: f64, width: usize) -> String {
    let filled = ((ratio.clamp(0.0, 1.0) * width as f64).round() as usize).min(width);
    format!("{}{}", "━".repeat(filled), "─".repeat(width - filled))
}

pub fn draw(f: &mut Frame, area: Rect, dash: &Dash, theme: &config::Theme) {
    let c = |s: &String| preview::color(s);
    let p = Palette {
        fg: c(&theme.foreground),
        muted: c(&theme.muted),
        accent: c(&theme.accent),
        success: c(&theme.success),
        danger: c(&theme.danger),
        selection: c(&theme.selection),
        surface: c(&theme.code_background),
        heading: c(&theme.heading),
    };
    let data = dash.data;
    let today = sidebar::today(data);
    let yesterday = today.pred_opt().unwrap_or(today);
    let done_today = completed_on(data, today);
    let pending = dash.rows.iter().filter(|r| !r.task.is_note()).count();
    let focus_today = focus::summarize(today, data, &data.focus_records).unwrap_or_default();
    let focus_seconds: u64 = focus_today.iter().map(|t| t.seconds).sum();
    let yesterday_focus = data.focus_days.iter().find(|d| d.day == yesterday);
    let habits = wellness::habits(data);
    let habits_done = habits
        .iter()
        .filter(|h| wellness::habit_done(data, h))
        .count();

    let parts = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(if area.height >= 22 { 4 } else { 0 }),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .split(area);

    // Header: date and the day's progress.
    let total = done_today.len() + pending;
    let ratio = if total == 0 {
        0.0
    } else {
        done_today.len() as f64 / total as f64
    };
    let header = Layout::horizontal([
        Constraint::Min(0),
        Constraint::Length((area.width / 4).min(36)),
    ])
    .spacing(2)
    .split(parts[0].inner(Margin::new(1, 0)));
    f.render_widget(
        Paragraph::new(vec![
            Line::from(vec![
                Span::styled(
                    today.format("%A, %d %B").to_string(),
                    Style::default().fg(p.heading).bold(),
                ),
                Span::styled(
                    match (pending, done_today.len()) {
                        (0, 0) => "   ·   nothing scheduled today".to_string(),
                        (0, _) => "   ·   all done for today ✓".to_string(),
                        (n, _) => format!("   ·   {n} left to close the day"),
                    },
                    Style::default().fg(if pending == 0 { p.success } else { p.muted }),
                ),
            ]),
            Line::default(),
        ]),
        header[0],
    );
    let gauge_width = header[1].width.saturating_sub(10) as usize;
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(
                bar(ratio, gauge_width),
                Style::default().fg(if pending == 0 && total > 0 {
                    p.success
                } else {
                    p.accent
                }),
            ),
            Span::styled(
                format!(" {:>3.0}% ", ratio * 100.0),
                Style::default().fg(p.fg).bold(),
            ),
        ]))
        .alignment(Alignment::Right),
        header[1],
    );

    // Stat tiles.
    if parts[1].height > 0 {
        let tiles = Layout::horizontal([Constraint::Ratio(1, 4); 4])
            .spacing(1)
            .split(parts[1]);
        let yesterday_seconds = yesterday_focus.map(|d| d.totals.iter().map(|t| t.seconds).sum());
        let tile = |f: &mut Frame, area: Rect, title: &str, value: String, note: String, color| {
            let block = wellness::shell(title, theme);
            let inner = block.inner(area);
            f.render_widget(block, area);
            f.render_widget(
                Paragraph::new(vec![
                    Line::styled(value, Style::default().fg(color).bold()),
                    Line::styled(note, Style::default().fg(p.muted)),
                ])
                .alignment(Alignment::Center),
                inner,
            );
        };
        tile(
            f,
            tiles[0],
            "TO DO TODAY",
            pending.to_string(),
            format!(
                "{} overdue",
                dash.rows
                    .iter()
                    .filter(|r| when(r.task, data, today).is_some_and(|(_, late)| late))
                    .count()
            ),
            if pending == 0 { p.success } else { p.accent },
        );
        tile(
            f,
            tiles[1],
            "DONE TODAY",
            done_today.len().to_string(),
            format!(
                "yesterday {}",
                if data.report_days.contains(&yesterday) {
                    completed_on(data, yesterday).len().to_string()
                } else {
                    "—".into()
                }
            ),
            p.success,
        );
        tile(
            f,
            tiles[2],
            "FOCUS TODAY",
            focus::duration(focus_seconds),
            format!(
                "yesterday {}",
                yesterday_seconds.map_or("—".into(), focus::duration)
            ),
            p.accent,
        );
        tile(
            f,
            tiles[3],
            "HABITS",
            if habits.is_empty() {
                "—".into()
            } else {
                format!("{habits_done}/{}", habits.len())
            },
            if habits.is_empty() {
                "none today".into()
            } else if habits_done == habits.len() {
                "all checked ✓".into()
            } else {
                format!("{} to go", habits.len() - habits_done)
            },
            if !habits.is_empty() && habits_done == habits.len() {
                p.success
            } else {
                p.fg
            },
        );
    }

    f.render_widget(
        Paragraph::new(if dash.done_cursor.is_some() {
            DONE_HINTS
        } else if dash.habit_cursor.is_some() {
            HABIT_HINTS
        } else if (area.width as usize) < HINTS.width() {
            "Space done · Enter open · s timer · t activity"
        } else {
            HINTS
        })
        .alignment(Alignment::Center)
        .style(Style::default().fg(p.muted)),
        parts[3],
    );

    let wide = parts[2].width >= 90;
    let cols = Layout::horizontal(if wide {
        vec![
            Constraint::Min(0),
            Constraint::Length(parts[2].width * 2 / 5),
        ]
    } else {
        vec![Constraint::Min(0)]
    })
    .spacing(1)
    .split(parts[2]);

    // Left column: today's tasks, then what is already done.
    // The focused list takes the room; the other shrinks to its content (up to a third).
    let small = |n: usize| (n as u16 + 2).min(cols[0].height / 3).max(3);
    let (tasks_size, done_size) = if dash.done_cursor.is_some() {
        (
            Constraint::Length(small(dash.rows.len())),
            Constraint::Min(4),
        )
    } else {
        (
            Constraint::Min(4),
            Constraint::Length(small(done_today.len())),
        )
    };
    let habits_height = if habits.is_empty() {
        0
    } else {
        (habits.len() as u16 + 2).min(10)
    };
    let left = Layout::vertical([
        tasks_size,
        Constraint::Length(if wide { 0 } else { habits_height }),
        done_size,
    ])
    .spacing(1)
    .split(cols[0]);
    draw_tasks(f, left[0], dash, &p, theme, today);
    if !wide {
        draw_habits(f, left[1], &habits, dash, &p, theme);
    }
    draw_done(
        f,
        left[2],
        &done_today,
        data,
        "DONE TODAY",
        "Nothing completed yet · x on a task to close it",
        dash.done_cursor,
        &p,
        theme,
    );

    if !wide {
        return;
    }
    let timer_height = if cols[1].height >= 24 { 11 } else { 7 };
    let lists_height = (focus_today.len().max(1) as u16 + 2).min(8);
    let right = Layout::vertical([
        Constraint::Length(timer_height),
        Constraint::Length(habits_height),
        Constraint::Length(lists_height),
        Constraint::Min(3),
    ])
    .spacing(1)
    .split(cols[1]);
    draw_timer(f, right[0], dash, &p, theme);
    draw_habits(f, right[1], &habits, dash, &p, theme);
    draw_focus_lists(f, right[2], &focus_today, data, &p, theme);
    let yesterday_done = completed_on(data, yesterday);
    let title = format!(
        "YESTERDAY · {} done · {} focus",
        if data.report_days.contains(&yesterday) {
            yesterday_done.len().to_string()
        } else {
            "—".into()
        },
        yesterday_focus
            .map(|d| focus::duration(d.totals.iter().map(|t| t.seconds).sum()))
            .unwrap_or_else(|| "—".into())
    );
    let empty = if dash.yesterday_loading {
        "Loading yesterday's history…"
    } else if data.report_days.contains(&yesterday) {
        "Nothing completed yesterday"
    } else {
        "History unavailable · r to retry"
    };
    draw_done(
        f,
        right[3],
        &yesterday_done,
        data,
        &title,
        empty,
        None,
        &p,
        theme,
    );
}

fn draw_tasks(
    f: &mut Frame,
    area: Rect,
    dash: &Dash,
    p: &Palette,
    theme: &config::Theme,
    today: NaiveDate,
) {
    let data = dash.data;
    let mut block = wellness::shell(&format!("TODAY · {}", dash.rows.len()), theme);
    if dash.focused {
        block = block.border_style(Style::default().fg(p.accent));
    }
    let inner = block.inner(area);
    if dash.rows.is_empty() {
        f.render_widget(block, area);
        f.render_widget(
            Paragraph::new(vec![
                Line::styled("✓", Style::default().fg(p.success).bold()),
                Line::styled(
                    "Day clear. a adds a task for today.",
                    Style::default().fg(p.muted),
                ),
            ])
            .alignment(Alignment::Center),
            wellness::center(inner, inner.width, 2),
        );
        return;
    }
    let width = inner.width.saturating_sub(2) as usize;
    let items = dash
        .rows
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let task = row.task;
            let marker_color = match task.priority {
                5 => p.danger,
                3 => p.accent,
                1 => p.fg,
                _ => p.muted,
            };
            let schedule = when(task, data, today);
            let list = if row.depth == 0 {
                project_name(data, &task.project_id)
            } else {
                String::new()
            };
            let mut right = Vec::new();
            if let Some((label, late)) = &schedule {
                right.push(Span::styled(
                    format!(" {label}"),
                    Style::default().fg(if *late { p.danger } else { p.accent }),
                ));
            }
            if !list.is_empty() {
                right.push(Span::styled(
                    format!("  {}", fit(&list, 18)),
                    Style::default().fg(p.muted),
                ));
            }
            let right_width: usize = right.iter().map(|s| s.content.width()).sum();
            let indent = "  ".repeat(row.depth.min(4));
            let left_width = indent.width() + 3;
            let title_width = width.saturating_sub(left_width + right_width + 1);
            let title = fit(&task.title, title_width);
            let gap = width.saturating_sub(left_width + title.width() + right_width);
            let selected = i == dash.selected;
            let mut spans = vec![
                Span::raw(format!(" {indent}")),
                Span::styled(
                    format!("{} ", task.marker()),
                    Style::default().fg(marker_color),
                ),
                Span::styled(
                    title,
                    if selected {
                        Style::default().fg(p.accent).bold()
                    } else {
                        Style::default().fg(p.fg)
                    },
                ),
                Span::raw(" ".repeat(gap)),
            ];
            spans.extend(right);
            ListItem::new(Line::from(spans))
        })
        .collect::<Vec<_>>();
    let mut state = ListState::default()
        .with_selected(Some(dash.selected.min(dash.rows.len().saturating_sub(1))));
    f.render_stateful_widget(
        List::new(items)
            .block(block)
            .highlight_symbol(if dash.focused { "▎" } else { " " })
            .highlight_style(if dash.focused {
                Style::default().bg(p.selection)
            } else {
                Style::default()
            }),
        area,
        &mut state,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_done(
    f: &mut Frame,
    area: Rect,
    tasks: &[&Task],
    data: &Snapshot,
    title: &str,
    empty: &str,
    cursor: Option<usize>,
    p: &Palette,
    theme: &config::Theme,
) {
    let mut block = wellness::shell(title, theme);
    if cursor.is_some() {
        block = block.border_style(Style::default().fg(p.accent));
    }
    let inner = block.inner(area);
    f.render_widget(block, area);
    if tasks.is_empty() {
        f.render_widget(
            Paragraph::new(empty)
                .alignment(Alignment::Center)
                .style(Style::default().fg(p.muted)),
            wellness::center(inner, inner.width, 1),
        );
        return;
    }
    let rows = inner.height as usize;
    let cursor = cursor.map(|c| c.min(tasks.len() - 1));
    // With the cursor here the list scrolls to keep it visible.
    let skip = cursor.map_or(0, |c| (c + 2).saturating_sub(rows));
    let tasks = &tasks[skip.min(tasks.len() - 1)..];
    let mut lines: Vec<Line> = tasks
        .iter()
        .take(if tasks.len() > rows {
            rows.saturating_sub(1)
        } else {
            rows
        })
        .enumerate()
        .map(|(i, t)| {
            let time = local_time(completed_time(t), data).unwrap_or_default();
            let width = (inner.width as usize).saturating_sub(time.width() + 5);
            Line::from(vec![
                Span::styled(" ✓ ", Style::default().fg(p.success)),
                Span::styled(fit(&t.title, width), Style::default().fg(p.fg)),
            ])
            .style(if cursor == Some(i + skip) {
                Style::default().bg(p.selection)
            } else {
                Style::default()
            })
        })
        .collect();
    let times: Vec<Line> = tasks
        .iter()
        .take(lines.len())
        .map(|t| {
            Line::styled(
                format!(
                    "{} ",
                    local_time(completed_time(t), data).unwrap_or_default()
                ),
                Style::default().fg(p.muted),
            )
        })
        .collect();
    if tasks.len() > lines.len() {
        lines.push(Line::styled(
            format!("   + {} more", tasks.len() - lines.len()),
            Style::default().fg(p.muted),
        ));
    }
    f.render_widget(Paragraph::new(lines), inner);
    f.render_widget(Paragraph::new(times).alignment(Alignment::Right), inner);
}

fn draw_timer(f: &mut Frame, area: Rect, dash: &Dash, p: &Palette, theme: &config::Theme) {
    let timer = dash.timer;
    let phase = timer.phase();
    let title = match (timer.is_pomodoro(), timer.target()) {
        (true, Some(_)) => format!(
            "{} · CYCLE {}/4",
            match phase {
                Phase::Focus => "POMODORO",
                Phase::Short => "SHORT BREAK",
                Phase::Long => "LONG BREAK",
            },
            timer.cycle()
        ),
        _ => "STOPWATCH".into(),
    };
    let block = wellness::shell(&title, theme);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let seconds = timer.seconds();
    let finished = timer.finished();
    let resting = timer.is_pomodoro() && phase != Phase::Focus;
    let color = if finished || resting {
        p.success
    } else if timer.running() {
        p.accent
    } else {
        p.fg
    };
    let time = wellness::clock(
        timer
            .target()
            .map_or(seconds, |t| t.saturating_sub(seconds)),
    );
    let large = inner.height >= 9 && inner.width as usize >= time.len() * 4;
    let rows = Layout::vertical([
        Constraint::Length(if large { 3 } else { 1 }),
        Constraint::Length(if large { 1 } else { 0 }),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .split(wellness::center(
        inner,
        inner.width.saturating_sub(2),
        if large { 7 } else { 4 },
    ));
    f.render_widget(
        Paragraph::new(if large {
            wellness::big_clock(&time)
        } else {
            vec![Line::from(time)]
        })
        .alignment(Alignment::Center)
        .style(Style::default().fg(color).bold()),
        rows[0],
    );
    let status = if finished {
        if phase == Phase::Focus {
            "✓ Focus complete · s starts break"
        } else {
            "✓ Break over · s back to focus"
        }
    } else if timer.running() {
        if resting {
            "● Resting"
        } else {
            "● Focusing"
        }
    } else if seconds > 0 {
        "◐ Paused"
    } else {
        "○ Ready · s to start"
    };
    f.render_widget(
        Paragraph::new(status)
            .alignment(Alignment::Center)
            .style(Style::default().fg(if finished { p.success } else { p.fg })),
        rows[2],
    );
    let activity = match timer.task() {
        Some(task) => Line::from(vec![
            Span::styled("◎ ", Style::default().fg(p.accent)),
            Span::styled(
                fit(&task.title, inner.width.saturating_sub(4) as usize),
                Style::default().fg(p.fg).bold(),
            ),
        ]),
        None => Line::styled(
            "Free focus · t to pick a task",
            Style::default().fg(p.muted),
        ),
    };
    f.render_widget(
        Paragraph::new(activity).alignment(Alignment::Center),
        rows[3],
    );
    if let Some(target) = timer.target() {
        let width = rows[4].width.saturating_sub(2) as usize;
        f.render_widget(
            Paragraph::new(Span::styled(
                bar(seconds as f64 / target as f64, width),
                Style::default().fg(color).bg(p.surface),
            ))
            .alignment(Alignment::Center),
            rows[4],
        );
    }
}

fn draw_focus_lists(
    f: &mut Frame,
    area: Rect,
    totals: &[focus::FocusTotal],
    data: &Snapshot,
    p: &Palette,
    theme: &config::Theme,
) {
    let sessions = data
        .focus_records
        .iter()
        .filter(|r| r["status"].as_i64().is_none_or(|s| s == 1))
        .count();
    let pomos = data
        .focus_records
        .iter()
        .filter(|r| r["type"].as_i64() == Some(0))
        .count();
    let block = wellness::shell(
        &format!("FOCUS BY LIST · {sessions} sessions · {pomos} pomos"),
        theme,
    );
    let inner = block.inner(area);
    f.render_widget(block, area);
    if totals.is_empty() {
        f.render_widget(
            Paragraph::new(if data.wellness_error.is_some() {
                "Focus history unavailable · r to retry"
            } else {
                "No focus yet today"
            })
            .alignment(Alignment::Center)
            .style(Style::default().fg(p.muted)),
            wellness::center(inner, inner.width, 1),
        );
        return;
    }
    let max = totals.iter().map(|t| t.seconds).max().unwrap_or(1).max(1);
    let label_width = (inner.width as usize / 3).clamp(6, 18);
    let time_width = 9;
    let bar_width = (inner.width as usize).saturating_sub(label_width + time_width + 3);
    let lines = totals
        .iter()
        .take(inner.height as usize)
        .map(|t| {
            let label = fit(&t.label, label_width);
            Line::from(vec![
                Span::styled(
                    format!(" {label}{} ", " ".repeat(label_width - label.width())),
                    Style::default().fg(p.fg),
                ),
                Span::styled(
                    bar(t.seconds as f64 / max as f64, bar_width).replace('─', " "),
                    Style::default().fg(p.accent),
                ),
                Span::styled(
                    format!("{:>width$}", focus::duration(t.seconds), width = time_width),
                    Style::default().fg(p.muted),
                ),
            ])
        })
        .collect::<Vec<_>>();
    f.render_widget(Paragraph::new(lines), inner);
}

fn draw_habits(
    f: &mut Frame,
    area: Rect,
    habits: &[&serde_json::Value],
    dash: &Dash,
    p: &Palette,
    theme: &config::Theme,
) {
    if area.height == 0 || habits.is_empty() {
        return;
    }
    let data = dash.data;
    let done = habits
        .iter()
        .filter(|h| wellness::habit_done(data, h))
        .count();
    let focused = dash.habit_cursor.is_some();
    let block = wellness::shell(
        &format!(
            "HABITS · {done}/{}{}",
            habits.len(),
            if focused { "" } else { " · Tab to check" }
        ),
        theme,
    )
    .border_style(Style::default().fg(if focused {
        p.accent
    } else {
        preview::color(&theme.border)
    }));
    let width = block.inner(area).width.saturating_sub(4) as usize;
    let items = habits
        .iter()
        .map(|habit| {
            let checked = wellness::habit_done(data, habit);
            let name = habit["name"].as_str().unwrap_or("Habit");
            ListItem::new(Line::from(vec![
                Span::styled(
                    if checked { " ✓ " } else { " ○ " },
                    Style::default().fg(if checked { p.success } else { p.muted }),
                ),
                Span::styled(
                    fit(name, width),
                    if checked {
                        Style::default()
                            .fg(p.muted)
                            .add_modifier(Modifier::CROSSED_OUT)
                    } else {
                        Style::default().fg(p.fg)
                    },
                ),
            ]))
        })
        .collect::<Vec<_>>();
    let mut state = ListState::default().with_selected(
        dash.habit_cursor
            .map(|i| i.min(habits.len().saturating_sub(1))),
    );
    f.render_stateful_widget(
        List::new(items)
            .block(block)
            .highlight_symbol("▎")
            .highlight_style(Style::default().bg(p.selection).fg(p.accent)),
        area,
        &mut state,
    );
}
