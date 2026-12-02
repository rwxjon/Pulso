use super::*;
use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Flex, Layout},
    style::{Modifier, Style, Stylize},
    text::{Line, Span, Text},
    widgets::{
        Block, BorderType, Borders, Cell, Clear, LineGauge, List, ListItem, ListState, Paragraph,
        Row, Table, Wrap,
    },
};

use super::theme::Palette;

const BAR_GLYPHS: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];

fn panel<'a>(palette: &Palette, title: &'a str) -> Block<'a> {
    Block::default()
        .title(Line::from(title).fg(palette.muted))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(palette.border))
        .style(Style::default().bg(palette.panel))
}

pub(super) fn draw(frame: &mut Frame, app: &mut App) {
    let palette = app.theme.palette();
    let area = frame.area();
    app.setup_button = Rect::default();
    app.transport_buttons.fill(Rect::default());
    app.seek_bar = Rect::default();
    app.list_rect = Rect::default();
    app.sidebar_rect = Rect::default();
    app.waveform_drawn = false;
    frame.render_widget(
        Block::default().style(
            Style::default()
                .bg(palette.background)
                .fg(palette.foreground),
        ),
        area,
    );
    if area.width < 72 || area.height < 22 {
        frame.render_widget(
            Paragraph::new(
                "PULSO\n\nMake the terminal at least 72 columns × 22 rows.\nPress q to quit.",
            )
            .alignment(Alignment::Center)
            .style(Style::default().fg(palette.accent)),
            area,
        );
        return;
    }
    // A one-row header on short terminals leaves room for every sidebar view.
    let rows = Layout::vertical([
        Constraint::Length(if area.height >= 26 { 2 } else { 1 }),
        Constraint::Fill(1),
        Constraint::Length(if area.height >= 28 { 9 } else { 7 }),
        Constraint::Length(2),
    ])
    .margin(1)
    .split(area);
    let head = Layout::horizontal([Constraint::Fill(1), Constraint::Length(58)]).split(rows[0]);
    frame.render_widget(
        Line::from(vec![
            Span::styled(" ▂▄▆  ", Style::default().fg(palette.accent)),
            Span::styled("PULSO", Style::default().fg(palette.foreground).bold()),
        ]),
        head[0],
    );
    let audio_hint = audio_hint(app);
    let local = app.local_active || (app.nav == LOCAL_NAV && app.playback.item.uri.is_empty());
    let source = if local {
        if app.local_format.is_empty() {
            "LOCAL AUDIO"
        } else {
            app.local_format.as_str()
        }
    } else {
        "SPOTIFY"
    };
    let status = if app.audio_problem().is_some() {
        Some(("Audio needs attention", palette.error))
    } else {
        audio_hint.map(|(status, _)| (status, palette.muted))
    };
    let mut source_line = vec![Span::raw(source).fg(palette.accent).bold()];
    if let Some((status, color)) = status {
        source_line.extend([
            Span::raw("   /   ").fg(palette.border),
            Span::raw(status).fg(color),
        ]);
    }
    frame.render_widget(Line::from(source_line).right_aligned(), head[1]);
    let body = Layout::horizontal([
        Constraint::Length(if area.width >= 100 { 23 } else { 21 }),
        Constraint::Fill(1),
    ])
    .spacing(1)
    .split(rows[1]);
    draw_sidebar(frame, app, body[0]);
    draw_content(frame, app, body[1]);
    draw_player(frame, app, rows[2], audio_hint);
    let message = if app.loading {
        if app.nav == LOCAL_NAV {
            "Reading folder…"
        } else {
            "Loading Spotify…"
        }
    } else {
        &app.message
    };
    let keys: &[(&str, &str)] = if app.needs_catalog_setup() {
        &[("Ctrl+L", "set up Spotify"), ("?", "help"), ("q", "quit")]
    } else {
        match app.nav {
            LOCAL_NAV => &[
                ("Enter", "open/play"),
                ("Backspace", "parent"),
                ("Ctrl+O", "folder"),
                ("Space", "play/pause"),
                ("?", "help"),
            ],
            SERVICES_NAV => &[
                ("Ctrl+L", "account"),
                ("e", "restart audio"),
                (
                    if app.spotify_engine == SpotifyEngine::Soloist {
                        "Shift+K"
                    } else {
                        "Shift+A"
                    },
                    if app.spotify_engine == SpotifyEngine::Soloist {
                        "API key"
                    } else {
                        "authorize audio"
                    },
                ),
                ("?", "help"),
                ("q", "quit"),
            ],
            SETTINGS_NAV => &[
                ("t", "theme"),
                ("v", "playback bars"),
                ("?", "help"),
                ("q", "quit"),
            ],
            _ => &[
                ("/", "search"),
                ("Enter", "open/play"),
                ("Space", "play/pause"),
                ("f", "filter"),
                ("m", "actions"),
                ("?", "help"),
                ("q", "quit"),
            ],
        }
    };
    let mut shortcuts = Vec::new();
    for (index, (key, label)) in keys.iter().enumerate() {
        let highlight = index == 0 && app.needs_catalog_setup();
        shortcuts.push(Span::styled(
            format!(" {key} "),
            if highlight {
                Style::default()
                    .bg(palette.selected)
                    .fg(palette.accent)
                    .bold()
            } else {
                Style::default().fg(palette.accent)
            },
        ));
        shortcuts.push(Span::raw(format!("{label}  ")).fg(palette.muted));
    }
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(message).fg(if app.error {
                palette.error
            } else {
                palette.muted
            }),
            Line::from(shortcuts),
        ]),
        rows[3],
    );
    if matches!(app.modal, Some(Modal::Cover)) {
        draw_cover_modal(frame, app);
    } else if let Some(modal) = &app.modal {
        draw_modal(frame, app, modal);
    }
}

/// Sidebar rows: library views on top, services and settings pinned to the bottom
/// below a rule. Views get blank spacing rows when the panel is tall enough.
/// Returns the view on each row (None for spacing) and the index of the rule row.
fn sidebar_rows(height: usize) -> (Vec<Option<usize>>, usize) {
    let split = SIDEBAR
        .iter()
        .position(|&view| view == SERVICES_NAV)
        .unwrap_or(SIDEBAR.len());
    let (library, account) = SIDEBAR.split_at(split);
    let spaced = SIDEBAR.len() * 2 < height;
    let group = |views: &[usize]| -> Vec<Option<usize>> {
        views
            .iter()
            .flat_map(|&view| {
                let gap = spaced.then_some(None);
                std::iter::once(Some(view)).chain(gap)
            })
            .collect()
    };
    let mut rows = group(library);
    let bottom = group(account);
    // Filler so the bottom group sits at the end, then the rule row right above it.
    // Without room for the rule, the groups simply follow each other.
    let filler = height.saturating_sub(rows.len() + bottom.len() + 1);
    let rule = if SIDEBAR.len() < height {
        rows.extend(std::iter::repeat_n(None, filler + 1));
        rows.len() - 1
    } else {
        usize::MAX
    };
    rows.extend(bottom);
    (rows, rule)
}

#[cfg(test)]
pub(super) fn sidebar_rows_for_test(height: usize) -> (Vec<Option<usize>>, usize) {
    sidebar_rows(height)
}

fn draw_sidebar(frame: &mut Frame, app: &mut App, area: Rect) {
    let palette = app.theme.palette();
    frame.render_widget(panel(palette, " LIBRARY "), area);
    let inner = area.inner(ratatui::layout::Margin::new(1, 1));
    let (rows, rule) = sidebar_rows(usize::from(inner.height));
    let items = rows
        .iter()
        .enumerate()
        .map(|(index, row)| match row {
            Some(view) => ListItem::new(Line::from(vec![
                Span::styled(
                    format!(" {}  ", nav_key(*view)),
                    Style::default().fg(palette.muted),
                ),
                Span::raw(NAV[*view]),
            ]))
            .style(if *view == app.nav {
                Style::default().fg(palette.accent)
            } else {
                Style::default().fg(palette.foreground)
            }),
            None if index == rule => ListItem::new(Line::from(format!(
                " {}",
                "─".repeat(usize::from(inner.width.saturating_sub(2)))
            )))
            .fg(palette.border),
            None => ListItem::new(""),
        })
        .collect::<Vec<_>>();
    let selected = if app.sidebar_focus {
        app.nav_cursor
    } else {
        app.nav
    };
    let mut state =
        ListState::default().with_selected(rows.iter().position(|row| *row == Some(selected)));
    frame.render_stateful_widget(
        List::new(items).highlight_style(
            Style::default()
                .bg(palette.selected)
                .fg(palette.accent)
                .add_modifier(Modifier::BOLD),
        ),
        inner,
        &mut state,
    );
    app.sidebar_rect = inner;
    app.sidebar_rows = rows;
    app.sidebar_offset = state.offset();
}

fn draw_content(frame: &mut Frame, app: &mut App, area: Rect) {
    if app.needs_catalog_setup() {
        draw_catalog_setup(frame, app, area);
        return;
    }
    match app.nav {
        SETTINGS_NAV => return draw_settings(frame, app, area),
        SERVICES_NAV => return draw_services(frame, app, area),
        _ => {}
    }
    let list = if let Some(filter) = &app.content.filter {
        let [prompt, list] =
            Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
        let [query, count] =
            Layout::horizontal([Constraint::Fill(1), Constraint::Length(15)]).areas(prompt);
        let caret = if app.filter_edit { "▏" } else { "" };
        let palette = app.theme.palette();
        frame.render_widget(
            Line::from(format!(" f  Filter: {}{caret}", filter.input.text)).fg(palette.accent),
            query,
        );
        let more = if app.content.next.is_some() { "+" } else { "" };
        frame.render_widget(
            Line::from(format!(
                "{}/{}{more} ",
                app.content.visible_len(),
                app.content.items.len()
            ))
            .right_aligned()
            .fg(palette.muted),
            count,
        );
        list
    } else if matches!(app.nav, 0 | LOCAL_NAV) {
        draw_browse_header(frame, app, area)
    } else {
        area
    };
    draw_media_list(frame, app, list);
}

fn draw_browse_header(frame: &mut Frame, app: &App, area: Rect) -> Rect {
    let palette = app.theme.palette();
    let parts = Layout::vertical([
        Constraint::Length(3),
        Constraint::Length(if app.nav == LOCAL_NAV { 1 } else { 2 }),
        Constraint::Min(0),
    ])
    .split(area);
    let prompt = if app.nav == LOCAL_NAV {
        format!(" {}", catalog::clean(&app.local_folder.to_string_lossy()))
    } else if app.search_edit {
        format!(" / {}▏", app.search.text)
    } else if app.search.text.is_empty() {
        " / Search songs, albums, artists…".into()
    } else {
        format!(" / {}", app.search.text)
    };
    frame.render_widget(
        Paragraph::new(prompt)
            .style(Style::default().fg(if app.search_edit {
                palette.foreground
            } else {
                palette.muted
            }))
            .block(
                panel(
                    palette,
                    if app.nav == LOCAL_NAV {
                        " FOLDER "
                    } else {
                        " DISCOVER "
                    },
                )
                .border_style(Style::default().fg(if app.search_edit {
                    palette.accent
                } else {
                    palette.border
                })),
            ),
        parts[0],
    );
    if app.nav == LOCAL_NAV {
        frame.render_widget(
            Paragraph::new(" Backspace  Parent directory").fg(palette.muted),
            parts[1],
        );
    } else {
        let tabs = TYPES
            .iter()
            .enumerate()
            .flat_map(|(i, (label, _))| {
                [
                    Span::styled(
                        format!(" {label} "),
                        if i == app.search_type {
                            Style::default()
                                .bg(palette.selected)
                                .fg(palette.accent)
                                .bold()
                        } else {
                            Style::default().fg(palette.muted)
                        },
                    ),
                    Span::raw("  "),
                ]
            })
            .collect::<Vec<_>>();
        frame.render_widget(Paragraph::new(Line::from(tabs)), parts[1]);
    }
    parts[2]
}

fn draw_media_list(frame: &mut Frame, app: &mut App, list: Rect) {
    let palette = app.theme.palette();
    let panel_title = if app.content.title.is_empty() {
        " Music ".into()
    } else {
        format!(" {} ", app.content.title)
    };
    if app.content.visible_len() == 0 {
        let load_error = app.content.load_error.as_deref();
        let (title, lines) = if app.loading {
            (
                "Loading",
                vec![if app.nav == LOCAL_NAV {
                    "Reading this folder…"
                } else {
                    "Fetching your music…"
                }],
            )
        } else if let Some(message) = load_error {
            (
                "Could not load this view",
                vec![message, "Press Ctrl+R to retry."],
            )
        } else if app
            .content
            .filter
            .as_ref()
            .is_some_and(|filter| !filter.input.text.trim().is_empty())
        {
            let hint = if app.content.next.is_some() {
                "PageDown loads more · Esc clears the filter."
            } else {
                "Esc clears the filter."
            };
            ("No matches", vec![hint])
        } else if app.nav == LOCAL_NAV {
            ("No audio files here", vec!["Ctrl+O opens another folder."])
        } else if app.nav == 0 && app.search.text.is_empty() {
            (
                "Search Spotify",
                vec![
                    "Press / and search for a song, artist, or album.",
                    "Use [ and ] to switch search categories.",
                    "Enter opens a collection or plays a track.",
                ],
            )
        } else if app.nav == 3 {
            (
                "The queue is empty",
                vec![
                    "Your upcoming tracks will appear here.",
                    "Select a song and press a to add it to the queue.",
                ],
            )
        } else if app.content.next.is_some() {
            (
                "No items on this page",
                vec!["Press PageDown to load more."],
            )
        } else if app
            .content
            .collection
            .as_deref()
            .is_some_and(|uri| uri.starts_with("spotify:playlist:"))
        {
            (
                "No available tracks",
                vec!["Open another playlist from the library."],
            )
        } else {
            ("Nothing here yet", vec!["Try another search or view."])
        };
        let block = panel(palette, &panel_title);
        let inner = block.inner(list);
        frame.render_widget(block, list);
        let mut text = vec![
            Line::from(title)
                .fg(if load_error.is_some() {
                    palette.error
                } else {
                    palette.foreground
                })
                .bold(),
        ];
        text.extend(
            lines
                .into_iter()
                .map(|line| Line::from(line).fg(palette.muted)),
        );
        let message_rows = if load_error.is_some() {
            6
        } else {
            text.len() as u16 + 1
        };
        let [message] = Layout::vertical([Constraint::Max(message_rows)])
            .flex(Flex::Center)
            .areas(inner);
        frame.render_widget(
            Paragraph::new(text)
                .alignment(Alignment::Center)
                .wrap(Wrap { trim: true }),
            message,
        );
        return;
    }
    let show_album = list.width >= 90;
    app.content.selected = app.content.selected.min(app.content.visible_len() - 1);
    app.table.select(Some(app.content.selected));
    let rows = (0..app.content.visible_len())
        .filter_map(|row| app.content.source_index(row))
        .map(|i| {
            let item = &app.content.items[i];
            let current = !item.uri.is_empty() && item.uri == app.playback.item.uri;
            let kind = match item.kind.as_str() {
                "album" => "ALB",
                "artist" => "ART",
                "playlist" => "LIST",
                "directory" => "DIR",
                "local" => "FILE",
                _ => "",
            };
            let mut cells = vec![
                Cell::from(if current {
                    "▶".into()
                } else {
                    format!("{}", i + 1)
                })
                .fg(if current {
                    palette.accent
                } else {
                    palette.muted
                }),
                Cell::from(item.title.clone()).style(if current {
                    Style::default().fg(palette.accent).bold()
                } else {
                    Style::default().fg(palette.foreground)
                }),
                Cell::from(item.artist.clone()).fg(palette.muted),
            ];
            if show_album {
                cells.push(Cell::from(item.album.clone()).fg(palette.muted));
            }
            cells.push(
                Cell::from(if item.duration_ms > 0 {
                    time(item.duration_ms)
                } else {
                    kind.into()
                })
                .fg(palette.muted),
            );
            Row::new(cells)
        });
    let mut widths = vec![
        Constraint::Length(4),
        Constraint::Fill(4),
        Constraint::Fill(3),
    ];
    let mut header = vec!["#", "TITLE", "ARTIST"];
    if show_album {
        widths.push(Constraint::Fill(3));
        header.push("ALBUM");
    }
    widths.push(Constraint::Length(6));
    header.push("TIME");
    let block = panel(palette, &panel_title);
    let inner = block.inner(list);
    app.list_rect = Rect::new(
        inner.x,
        inner.y.saturating_add(2),
        inner.width,
        inner.height.saturating_sub(2),
    );
    frame.render_stateful_widget(
        Table::new(rows, widths)
            .header(Row::new(header).fg(palette.muted).bottom_margin(1))
            .column_spacing(1)
            .row_highlight_style(Style::default().bg(palette.selected))
            .highlight_symbol("▎")
            .block(block),
        list,
        &mut app.table,
    );
}

fn draw_catalog_setup(frame: &mut Frame, app: &mut App, area: Rect) {
    let palette = app.theme.palette();
    let block = panel(palette, " ACCOUNT SETUP ").border_style(Style::default().fg(palette.accent));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .flex(Flex::Center)
    .split(inner);
    frame.render_widget(
        Paragraph::new("Set up Spotify")
            .centered()
            .fg(palette.foreground)
            .bold(),
        rows[0],
    );
    frame.render_widget(
        Paragraph::new("Sign in to browse and play your music.")
            .centered()
            .fg(palette.muted),
        rows[1],
    );
    let action = Line::from(vec![
        Span::styled(
            " Enter / Ctrl+L ",
            Style::default()
                .bg(palette.accent)
                .fg(palette.background)
                .bold(),
        ),
        Span::styled(
            " Connect Spotify ",
            Style::default()
                .bg(palette.selected)
                .fg(palette.accent)
                .bold(),
        ),
    ]);
    let [button] = Layout::horizontal([Constraint::Length(action.width() as u16)])
        .flex(Flex::Center)
        .areas(rows[3]);
    frame.render_widget(action, button);
    app.setup_button = button;
}

/// Section heading inside a panel.
fn section<'a>(palette: &Palette, title: &'a str) -> Line<'a> {
    Line::from(format!(" {title}")).fg(palette.accent).bold()
}

/// One aligned row: shortcut, label and current value.
fn entry<'a>(palette: &Palette, key: &'a str, label: &'a str, value: Span<'a>) -> Line<'a> {
    Line::from(vec![
        Span::raw(format!("   {key:<9}")).fg(palette.accent),
        Span::raw(format!("{label:<18}")).fg(palette.foreground),
        value,
    ])
}

fn display_folder(path: &std::path::Path) -> String {
    let text = path.to_string_lossy();
    match home_dir().and_then(|home| path.strip_prefix(home).ok().map(PathBuf::from)) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => catalog::clean(&format!("~/{}", rest.to_string_lossy())),
        None => catalog::clean(&text),
    }
}

fn draw_settings(frame: &mut Frame, app: &App, area: Rect) {
    let palette = app.theme.palette();
    let on_off = |on: bool| if on { "On" } else { "Off" };
    let mut lines = vec![
        Line::from(""),
        section(palette, "APPEARANCE"),
        entry(
            palette,
            "t",
            "Theme",
            Span::raw(app.theme.name()).fg(palette.foreground),
        ),
        entry(
            palette,
            "v",
            "Playback bars",
            Span::raw(on_off(app.show_waveform)).fg(palette.foreground),
        ),
    ];
    if SIDEBAR.contains(&LOCAL_NAV) {
        lines.extend([
            Line::from(""),
            section(palette, "LOCAL FILES"),
            entry(
                palette,
                "− / +",
                "Volume",
                Span::raw(format!("{}%", app.local_volume)).fg(palette.foreground),
            ),
            entry(
                palette,
                "",
                "Last folder",
                Span::raw(display_folder(&app.local_folder)).fg(palette.muted),
            ),
        ]);
    }
    lines.extend([
        Line::from(""),
        Line::from(format!(
            " Accounts and audio engines are in Services ({}).",
            nav_key(SERVICES_NAV)
        ))
        .fg(palette.muted),
    ]);
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(panel(palette, " SETTINGS ")),
        area,
    );
}

/// Current state of the Spotify audio engine, for the Services view.
fn audio_status(app: &App) -> (&'static str, ratatui::style::Color) {
    let palette = app.theme.palette();
    if app.audio_problem().is_some() {
        ("● Needs attention", palette.error)
    } else if app.playback.logged_in {
        ("● Ready to play", palette.accent)
    } else if !app.signed_in {
        ("○ Connect the account first", palette.muted)
    } else if app.spotify_engine == SpotifyEngine::Librespot && !app.streaming_authorized {
        ("○ Not authorized", palette.muted)
    } else if app.playback.connected {
        ("◌ Waiting for pairing", palette.secondary)
    } else {
        ("○ Not running", palette.muted)
    }
}

fn draw_services(frame: &mut Frame, app: &App, area: Rect) {
    let palette = app.theme.palette();
    let soloist = app.spotify_engine == SpotifyEngine::Soloist;
    let (account, account_color) = if app.signed_in {
        ("● Connected", palette.accent)
    } else {
        ("○ Not connected", palette.muted)
    };
    let (audio, audio_color) = audio_status(app);
    let mut lines = vec![
        Line::from(""),
        section(palette, "SPOTIFY"),
        entry(
            palette,
            "Ctrl+L",
            "Account",
            Span::raw(account).fg(account_color),
        ),
        entry(
            palette,
            "e",
            if soloist {
                "Audio · Soloist"
            } else {
                "Audio · librespot"
            },
            Span::raw(audio).fg(audio_color),
        ),
        if soloist {
            entry(
                palette,
                "Shift+K",
                "Soloist API key",
                Span::raw("Save or replace").fg(palette.muted),
            )
        } else {
            entry(
                palette,
                "Shift+A",
                "Audio sign-in",
                Span::raw("Authorize again").fg(palette.muted),
            )
        },
    ];
    if soloist && let Some(build) = &app.soloist_build {
        let (expiry, color) = match build.days_left {
            days if days <= 0 => ("expired".to_owned(), palette.error),
            1 => ("expires tomorrow".to_owned(), palette.secondary),
            days if days <= updates::SOLOIST_WARNING_DAYS => {
                (format!("expires in {days} days"), palette.secondary)
            }
            days => (format!("expires in {days} days"), palette.muted),
        };
        lines.push(entry(
            palette,
            "",
            "Soloist build",
            Span::raw(format!("{} · {expiry}", build.version)).fg(color),
        ));
        if build.days_left <= updates::SOLOIST_WARNING_DAYS {
            lines.push(command_hint(palette, updates::soloist_update_command()));
        }
    }
    if SIDEBAR.contains(&LOCAL_NAV) {
        lines.extend([
            Line::from(""),
            section(palette, "LOCAL FILES"),
            entry(
                palette,
                "",
                "Status",
                Span::raw("● Available").fg(palette.accent),
            ),
            entry(
                palette,
                "",
                "Folder",
                Span::raw(display_folder(&app.local_folder)).fg(palette.muted),
            ),
        ]);
    }
    let current = concat!("v", env!("CARGO_PKG_VERSION"));
    lines.extend([Line::from(""), section(palette, "PULSO")]);
    match &app.new_version {
        Some(tag) => {
            lines.push(entry(
                palette,
                "",
                "Version",
                Span::raw(format!("{current} · {tag} available")).fg(palette.secondary),
            ));
            lines.push(command_hint(palette, &updates::update_command()));
        }
        None => lines.push(entry(
            palette,
            "",
            "Version",
            Span::raw(current).fg(palette.muted),
        )),
    }
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(panel(palette, " SERVICES ")),
        area,
    );
}

/// A command to run, aligned under the value column of `entry` rows.
fn command_hint<'a>(palette: &Palette, command: &str) -> Line<'a> {
    Line::from(vec![
        Span::raw(" ".repeat(30)),
        Span::raw(command.to_owned()).fg(palette.foreground),
    ])
}

fn audio_hint(app: &App) -> Option<(&'static str, &'static str)> {
    if app.local_active || app.playback.logged_in {
        None
    } else if app.nav == LOCAL_NAV {
        Some(("Local playback", "Choose an audio file and press Enter."))
    } else if !app.signed_in {
        Some((
            "Sign in to play",
            "Press Ctrl+L to connect your Spotify account.",
        ))
    } else if app.spotify_engine == SpotifyEngine::Soloist {
        if app.playback.connected {
            Some((
                "Pair Pulso with Spotify",
                "Use the Spotify mobile app on the same Wi-Fi. Under Connect, choose Pulso.",
            ))
        } else {
            Some((
                "Waiting for audio",
                "In Services, press e to retry or Shift+K to set up the key.",
            ))
        }
    } else if !app.streaming_authorized {
        Some((
            "Authorize Spotify audio",
            "Press Enter on a track, or press e in Services.",
        ))
    } else {
        Some((
            "Waiting for native audio",
            "To retry the connection, press e in Services.",
        ))
    }
}

fn draw_player(frame: &mut Frame, app: &mut App, area: Rect, audio_hint: Option<(&str, &str)>) {
    let palette = app.theme.palette();
    frame.render_widget(
        panel(palette, " NOW PLAYING ")
            .border_style(Style::default().fg(palette.strong_border))
            .style(Style::default().bg(palette.player)),
        area,
    );
    let inner = area.inner(ratatui::layout::Margin::new(2, 1));
    let [details, progress, transport] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(inner);
    draw_transport(frame, app, transport);
    let problem = app.audio_problem();
    if let Some((heading, hint)) = problem
        .map(|message| ("Audio needs attention", message))
        .or(audio_hint)
        .or_else(|| {
            app.playback.item.uri.is_empty().then_some(
                if app.local_active && app.playback.buffering {
                    ("Opening file", "Starting the local audio output.")
                } else {
                    (
                        "Ready to play",
                        "Select a track and press Enter to play it here.",
                    )
                },
            )
        })
    {
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(heading)
                    .fg(if problem.is_some() {
                        palette.error
                    } else {
                        palette.accent
                    })
                    .bold(),
                Line::from(hint).fg(palette.foreground),
            ])
            .wrap(Wrap { trim: true }),
            details,
        );
        return;
    }
    let metadata = if app.show_waveform {
        let [metadata, bars] = Layout::horizontal([
            Constraint::Fill(1),
            Constraint::Length(if area.width >= 100 { 25 } else { 21 }),
        ])
        .spacing(2)
        .areas(details);
        draw_waveform(frame, app, bars);
        metadata
    } else {
        details
    };
    let metadata = if let Some(image) = &app.cover_image
        && metadata.width >= 58
        && metadata.height >= 3
    {
        let [cover, text] = Layout::horizontal([
            Constraint::Length(app.cover_display.inline_width(metadata.height)),
            Constraint::Fill(1),
        ])
        .spacing(2)
        .areas(metadata);
        if app.modal.is_none() {
            app.cover_display.draw(frame, cover, image);
        }
        text
    } else {
        metadata
    };
    let item = &app.playback.item;
    let subtitle = [&item.artist, &item.album]
        .into_iter()
        .filter(|value| !value.is_empty())
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join("  ·  ");
    let (state, state_color) = if app.playback.buffering {
        ("◌ BUFFERING", palette.secondary)
    } else if app.playback.playing {
        ("▶ PLAYING", palette.accent)
    } else if app.playback.ended {
        ("■ FINISHED", palette.muted)
    } else {
        ("Ⅱ PAUSED", palette.muted)
    };
    let mut playing_status = vec![
        Span::raw(state).fg(state_color).bold(),
        Span::raw("   "),
        Span::raw(format!("Volume {}%", app.playback.volume)).fg(palette.muted),
    ];
    if item.cover_url.is_some() && (app.cover_image.is_some() || app.cover_loading) {
        playing_status.push(Span::raw("   c Cover").fg(palette.muted));
    }
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(item.title.as_str())
                .fg(palette.foreground)
                .bold(),
            Line::from(subtitle).fg(palette.muted),
            Line::from(playing_status),
        ]),
        metadata,
    );
    let pos = app.playback.position();
    let [elapsed, seek, duration] = Layout::horizontal([
        Constraint::Length(7),
        Constraint::Fill(1),
        Constraint::Length(7),
    ])
    .spacing(1)
    .areas(progress);
    frame.render_widget(Line::from(time(pos)).fg(palette.foreground), elapsed);
    let ratio = if item.duration_ms > 0 {
        app.seek_bar = seek;
        pos as f64 / item.duration_ms as f64
    } else {
        0.0
    };
    frame.render_widget(
        LineGauge::default()
            .label("")
            .ratio(ratio.clamp(0.0, 1.0))
            .filled_style(Style::default().fg(palette.accent))
            .unfilled_style(Style::default().fg(palette.strong_border)),
        seek,
    );
    frame.render_widget(
        Line::from(time(item.duration_ms))
            .right_aligned()
            .fg(palette.muted),
        duration,
    );
}

fn draw_waveform(frame: &mut Frame, app: &mut App, area: Rect) {
    let palette = app.theme.palette();
    let [caption, meter] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(area.height.saturating_sub(1).min(3)),
    ])
    .areas(area);
    if meter.is_empty() {
        return;
    }
    app.waveform_drawn = true;
    let label = if app.local_active {
        "AUDIO LEVELS"
    } else {
        "PLAYBACK MOTION"
    };
    frame.render_widget(Line::from(label).centered().fg(palette.muted), caption);
    let playing = app.playback.playing && !app.playback.buffering;
    let heights = match (playing, app.local_active) {
        (false, _) => [0; local::WAVEFORM_BARS],
        (true, true) => app.waveform,
        (true, false) => playback_motion(app.playback.position()),
    };
    let gap = usize::from(meter.width >= 24);
    let columns = heights.len() + (heights.len() / 2 - 1) * gap;
    let left = meter.x + meter.width.saturating_sub(columns as u16) / 2;
    for (index, height) in heights.into_iter().enumerate() {
        let x = left + (index + (index / 2) * gap) as u16;
        if x >= meter.right() {
            break;
        }
        let steps = u16::from(height) * 8 * meter.height / u16::from(local::WAVEFORM_MAX);
        let accent = palette.meter[index * palette.meter.len() / local::WAVEFORM_BARS];
        for row in 0..meter.height {
            let fill = steps.saturating_sub(row * 8).min(8) as usize;
            let y = meter.bottom() - 1 - row;
            if let Some(cell) = frame.buffer_mut().cell_mut((x, y)) {
                if fill > 0 {
                    cell.set_symbol(BAR_GLYPHS[fill]).set_fg(accent);
                } else if row == 0 {
                    cell.set_symbol("·").set_fg(palette.muted);
                }
            }
        }
    }
}

fn playback_motion(position_ms: u64) -> local::Waveform {
    let time = (position_ms % 120_000) as f32 * 0.001;
    std::array::from_fn(|index| {
        let x = index as f32;
        let swell = (time * 3.2 + x * 0.68).sin();
        let ripple = (time * (5.0 + (index % 4) as f32 * 0.36) - x * 0.39).sin();
        let envelope = 0.66 + (x * 0.19 + 0.2).sin().abs() * 0.34;
        ((12.0 + 7.0 * swell + 4.0 * ripple) * envelope).round() as u8
    })
}

fn draw_transport(frame: &mut Frame, app: &mut App, area: Rect) {
    let palette = app.theme.palette();
    let labels = [
        " Mix ",
        " Prev ",
        " −10s ",
        if app.playback.playing {
            " Pause "
        } else {
            " Play "
        },
        " +10s ",
        " Next ",
        match app.playback.repeat.as_str() {
            "context" => " Loop all ",
            "track" => " Loop 1 ",
            _ => " Loop ",
        },
    ];
    let buttons =
        Layout::horizontal(labels.map(|label| Constraint::Length(label.chars().count() as u16)))
            .flex(Flex::Center)
            .spacing(1)
            .split(area);
    for (index, ((action, label), rect)) in TRANSPORT
        .into_iter()
        .zip(labels)
        .zip(buttons.iter().copied())
        .enumerate()
    {
        let enabled = app.transport_ready(action);
        let active = match action {
            Transport::Shuffle => app.playback.shuffle,
            Transport::Repeat => app.playback.repeat != "off",
            Transport::TogglePlay => true,
            _ => false,
        };
        let style = match (enabled, active, action) {
            (false, _, _) => Style::default().fg(palette.muted),
            (true, _, Transport::TogglePlay) => Style::default()
                .bg(palette.accent)
                .fg(palette.background)
                .bold(),
            (true, true, _) => Style::default()
                .bg(palette.selected)
                .fg(palette.accent)
                .bold(),
            _ => Style::default().bg(palette.border).fg(palette.foreground),
        };
        if enabled {
            app.transport_buttons[index] = rect;
        }
        frame.render_widget(Line::from(label).style(style), rect);
    }
}

fn draw_cover_modal(frame: &mut Frame, app: &mut App) {
    let palette = app.theme.palette();
    let area = frame.area();
    let width = area.width.saturating_sub(6).min(100);
    let height = area.height.saturating_sub(4).min(50);
    let rect = Rect::new(
        (area.width - width) / 2,
        (area.height - height) / 2,
        width,
        height,
    );
    frame.render_widget(Clear, rect);
    let block = panel(palette, " COVER ");
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let [header, art, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(inner);
    frame.render_widget(
        Line::from(app.playback.item.title.as_str()).centered(),
        header,
    );
    if let Some(image) = &app.cover_image {
        app.cover_display.draw(frame, art, image);
    } else {
        let message = if app.cover_loading {
            "Loading cover…"
        } else {
            "No cover is available for this track."
        };
        frame.render_widget(Line::from(message).centered().fg(palette.muted), art);
    }
    frame.render_widget(Line::from("Esc Close").centered().fg(palette.muted), footer);
}

fn draw_modal(frame: &mut Frame, app: &App, modal: &Modal) {
    if matches!(modal, Modal::Help) {
        return draw_help(frame, app);
    }
    let palette = app.theme.palette();
    let error = app.error.then_some(app.message.as_str());
    let area = frame.area();
    let width = area.width.saturating_sub(6).min(88);
    let max_height = match modal {
        Modal::Actions(menu) => menu.actions.len() as u16 + 5,
        _ => 18,
    };
    let height = area.height.saturating_sub(4).min(max_height);
    let rect = Rect::new(
        (area.width - width) / 2,
        (area.height - height) / 2,
        width,
        height,
    );
    frame.render_widget(Clear, rect);
    let (title, lines, input, hidden) = match modal {
        Modal::Cover => unreachable!("cover uses its own layout"),
        Modal::Actions(menu) => {
            let block = panel(palette, " TRACK ACTIONS ");
            let inner = block.inner(rect);
            frame.render_widget(block, rect);
            let mut rows = vec![
                Line::from(menu.item.title.as_str())
                    .fg(palette.foreground)
                    .bold(),
                Line::from(""),
            ];
            rows.extend(menu.actions.iter().enumerate().map(|(index, action)| {
                if index == menu.selected {
                    Line::from(format!(" › {}", action.label()))
                        .bg(palette.selected)
                        .fg(palette.accent)
                } else {
                    Line::from(format!("   {}", action.label())).fg(palette.foreground)
                }
            }));
            rows.push(Line::from(" ↑↓ Select · Enter run · Esc close").fg(palette.muted));
            frame.render_widget(Paragraph::new(rows), inner);
            return;
        }
        Modal::Help => unreachable!("help uses its own layout"),
        Modal::Client(input) => (
            " CONNECT SPOTIFY ",
            vec![
                "Authorize playback, search and your music library.",
                "",
                "Enter your Spotify app's Client ID (not the Client Secret).",
                "Dashboard: https://developer.spotify.com/dashboard",
                "Redirect URI: http://127.0.0.1:8898/callback",
                "",
                "Press Enter to open Spotify. Keep Pulso open while signing in.",
                "",
                "CLIENT ID",
            ],
            Some(input),
            false,
        ),
        Modal::Callback { input, .. } => (
            " WAITING FOR SPOTIFY ",
            vec![
                "Approve access in your browser, then return to Pulso.",
                "Pulso picks up the response automatically on this computer.",
                "",
                "Ctrl+O  Reopen browser     Esc  Cancel",
                "",
                "Browser on another computer? Paste its return URL and press Enter.",
            ],
            (!input.text.is_empty()).then_some(input),
            true,
        ),
        Modal::Exchanging => (
            " CONNECTING SPOTIFY ",
            vec!["Spotify's response arrived. Finishing sign-in…"],
            None,
            false,
        ),
        Modal::AudioSignIn => (
            " CONNECT SPOTIFY AUDIO ",
            vec![
                "Authorize streaming once in your browser.",
                "Return to Pulso to play music from this terminal.",
                "",
                "Enter  Open Spotify     Esc  Cancel",
            ],
            None,
            false,
        ),
        Modal::SoloistKey(input) => (
            " SOLOIST API KEY ",
            vec![
                "Paste your Spotify Soloist API key and press Enter.",
                "Input stays hidden and the key is stored locally.",
                "",
                "SOLOIST API KEY",
            ],
            Some(input),
            true,
        ),
        Modal::SignInError(message) => (
            " SPOTIFY SIGN-IN ",
            vec![message.as_str(), "", "Enter  Try again     Esc  Close"],
            None,
            false,
        ),
        Modal::Reference(input) => (
            " OPEN MUSIC ",
            vec![
                "Paste a Spotify track, album, or playlist link / URI.",
                "",
                "SPOTIFY LINK",
            ],
            Some(input),
            false,
        ),
        Modal::Folder(input) => (
            " OPEN LOCAL FOLDER ",
            vec![
                "Type or paste a folder path, then press Enter.",
                "",
                "FOLDER PATH",
            ],
            Some(input),
            false,
        ),
    };
    frame.render_widget(
        panel(palette, title).border_style(Style::default().fg(palette.secondary)),
        rect,
    );
    let inner = rect.inner(ratatui::layout::Margin::new(2, 1));
    let mut text = lines
        .into_iter()
        .map(|line| Line::from(line).fg(palette.muted))
        .collect::<Vec<_>>();
    if let Some(input) = input {
        let shown = if hidden {
            "•".repeat(input.text.chars().count().min(64))
        } else {
            input.text.clone()
        };
        let limit = inner.width.saturating_sub(3) as usize;
        let tail = shown
            .chars()
            .rev()
            .take(limit)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<String>();
        text.push(Line::from(format!("> {tail}▏")).fg(palette.accent));
    }
    if let Some(error) = error {
        text.push(Line::from(""));
        text.push(Line::from(error).fg(palette.error));
    }
    frame.render_widget(
        Paragraph::new(Text::from(text)).wrap(Wrap { trim: false }),
        inner,
    );
}

type HelpSection = (&'static str, &'static [(&'static str, &'static str)]);

const HELP_LEFT: [HelpSection; 2] = [
    (
        "NAVIGATION",
        &[
            ("1–9", "Open a view"),
            ("Tab", "Sidebar / list"),
            ("↑ ↓  j k", "Move"),
            ("Enter", "Open / play"),
            ("Backspace", "Back"),
            ("PageDown", "More results"),
            ("/", "Search"),
            ("[ ]", "Search category"),
        ],
    ),
    (
        "LISTS",
        &[
            ("f", "Filter list"),
            ("m", "Item actions"),
            ("M", "Playing actions"),
            ("a", "Add to queue"),
            ("Ctrl+Enter", "Play collection"),
        ],
    ),
];

const HELP_RIGHT: [HelpSection; 2] = [
    (
        "PLAYBACK",
        &[
            ("Space", "Play / pause"),
            ("n  p", "Next / previous"),
            ("←  →", "Seek 10 s"),
            ("−  +", "Volume"),
            ("s", "Shuffle"),
            ("r", "Repeat"),
            ("c", "Cover art"),
            ("v", "Playback bars"),
        ],
    ),
    (
        "APP",
        &[
            ("Ctrl+L", "Spotify account"),
            ("Ctrl+O", "Open link/folder"),
            ("Ctrl+R", "Reload view"),
            ("Esc", "Close / cancel"),
            ("?", "This help"),
            ("q", "Quit"),
        ],
    ),
];

/// Lines for one help column. Blank lines between sections only when there is room.
fn help_column(palette: &Palette, sections: &[HelpSection], spaced: bool) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for (index, (title, keys)) in sections.iter().enumerate() {
        if index > 0 && spaced {
            lines.push(Line::from(""));
        }
        lines.push(Line::from(*title).fg(palette.accent).bold());
        lines.extend(keys.iter().map(|(key, label)| {
            Line::from(vec![
                Span::raw(format!("  {key:<11}"))
                    .fg(palette.foreground)
                    .bold(),
                Span::raw(*label).fg(palette.muted),
            ])
        }));
    }
    lines
}

fn help_height(sections: &[HelpSection], spaced: bool) -> u16 {
    let rows: usize = sections.iter().map(|(_, keys)| keys.len() + 1).sum();
    (rows + if spaced { sections.len() - 1 } else { 0 }) as u16
}

fn draw_help(frame: &mut Frame, app: &App) {
    let palette = app.theme.palette();
    let area = frame.area();
    let width = area.width.saturating_sub(6).min(76);
    let full = help_height(&HELP_LEFT, true).max(help_height(&HELP_RIGHT, true));
    // Border (2) + top padding (1) + body + gap (1) + footer (1).
    let height = (full + 5).min(area.height.saturating_sub(2));
    let rect = Rect::new(
        (area.width - width) / 2,
        (area.height - height) / 2,
        width,
        height,
    );
    frame.render_widget(Clear, rect);
    let block = panel(palette, " KEYBOARD ").border_style(Style::default().fg(palette.secondary));
    let inner = block.inner(rect).inner(ratatui::layout::Margin::new(2, 0));
    frame.render_widget(block, rect);
    let [_, body, _, footer] = Layout::vertical([
        Constraint::Length(u16::from(inner.height > full + 2)),
        Constraint::Fill(1),
        Constraint::Length(u16::from(inner.height > full + 1)),
        Constraint::Length(1),
    ])
    .areas(inner);
    let spaced = body.height >= full;
    let [left, right] = Layout::horizontal([Constraint::Fill(1), Constraint::Fill(1)])
        .spacing(2)
        .areas(body);
    frame.render_widget(
        Paragraph::new(help_column(palette, &HELP_LEFT, spaced)),
        left,
    );
    frame.render_widget(
        Paragraph::new(help_column(palette, &HELP_RIGHT, spaced)),
        right,
    );
    let [hint, version] =
        Layout::horizontal([Constraint::Fill(1), Constraint::Length(16)]).areas(footer);
    frame.render_widget(
        Line::from(vec![
            Span::raw("Esc").fg(palette.foreground).bold(),
            Span::raw(" close").fg(palette.muted),
        ]),
        hint,
    );
    frame.render_widget(
        Line::from(concat!("Pulso v", env!("CARGO_PKG_VERSION")))
            .right_aligned()
            .fg(palette.secondary),
        version,
    );
}

fn time(ms: u64) -> String {
    format!("{}:{:02}", ms / 60000, (ms / 1000) % 60)
}
