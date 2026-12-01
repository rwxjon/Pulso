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

fn panel(title: &str) -> Block<'_> {
    Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER))
        .style(Style::default().bg(PANEL))
}

pub(super) fn draw(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    app.setup_button = Rect::default();
    app.transport_buttons.fill(Rect::default());
    app.seek_bar = Rect::default();
    app.list_rect = Rect::default();
    app.sidebar_rect = Rect::default();
    frame.render_widget(
        Block::default().style(Style::default().bg(BG).fg(TEXT)),
        area,
    );
    if area.width < 72 || area.height < 22 {
        frame.render_widget(
            Paragraph::new(
                "PULSO\n\nMake the terminal at least 72 columns × 22 rows.\nPress q to quit.",
            )
            .alignment(Alignment::Center)
            .style(Style::default().fg(GREEN)),
            area,
        );
        return;
    }
    let rows = Layout::vertical([
        Constraint::Length(3),
        Constraint::Min(10),
        Constraint::Length(7),
        Constraint::Length(2),
    ])
    .margin(1)
    .split(area);
    let head = Layout::horizontal([
        Constraint::Length(40),
        Constraint::Min(0),
        Constraint::Length(28),
    ])
    .split(rows[0]);
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(vec![
                Span::styled(" ▂▄▆  ", Style::default().fg(GREEN)),
                Span::styled("P U L S O", Style::default().fg(TEXT).bold()),
            ]),
            Line::from("      Your music. Your terminal.").style(Style::default().fg(MUTED)),
        ]),
        head[0],
    );
    let audio_hint = audio_hint(app);
    let local = app.local_active || (app.nav == LOCAL_NAV && app.playback.item.uri.is_empty());
    let source = if local {
        if app.local_format.is_empty() {
            "LOCAL · FLAC"
        } else {
            app.local_format.as_str()
        }
    } else {
        match app.spotify_engine {
            SpotifyEngine::Soloist => "SPOTIFY · SOLOIST",
            SpotifyEngine::Librespot => "SPOTIFY · LIBRESPOT",
        }
    };
    let status = if app.audio_problem().is_some() {
        "◌ Audio needs attention"
    } else if local && app.playback.buffering {
        "◌ Opening file"
    } else {
        audio_hint.map_or("● Audio ready", |(status, _)| status)
    };
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(source).fg(GREEN).bold(),
            Line::from(status).fg(MUTED),
        ])
        .alignment(Alignment::Right),
        head[2],
    );
    let body = Layout::horizontal([Constraint::Length(24), Constraint::Min(0)])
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
    let shortcuts = if app.needs_catalog_setup() {
        vec![
            Span::styled(" Ctrl+L ", Style::default().bg(ACTIVE).fg(GREEN).bold()),
            Span::raw(" set up Spotify   "),
            Span::styled("7", Style::default().fg(GREEN)),
            Span::raw(" local files   "),
            Span::styled("?", Style::default().fg(GREEN)),
            Span::raw(" help   "),
            Span::styled("q", Style::default().fg(GREEN)),
            Span::raw(" quit"),
        ]
    } else if app.nav == LOCAL_NAV {
        vec![
            Span::styled("Enter", Style::default().fg(GREEN)),
            Span::raw(" open/play  "),
            Span::styled("Ctrl+O", Style::default().fg(GREEN)),
            Span::raw(" folder  "),
            Span::styled("Space", Style::default().fg(GREEN)),
            Span::raw(" play/pause  "),
            Span::styled("?", Style::default().fg(GREEN)),
            Span::raw(" help"),
        ]
    } else {
        vec![
            Span::styled(" / ", Style::default().fg(GREEN)),
            Span::raw("search  "),
            Span::styled("Space", Style::default().fg(GREEN)),
            Span::raw(" play/pause  "),
            Span::styled("Enter", Style::default().fg(GREEN)),
            Span::raw(" open/play  "),
            Span::styled("Tab", Style::default().fg(GREEN)),
            Span::raw(" navigate  "),
            Span::styled("?", Style::default().fg(GREEN)),
            Span::raw(" help  "),
            Span::styled("q", Style::default().fg(GREEN)),
            Span::raw(" quit"),
        ]
    };
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(message).fg(if app.error { RED } else { MUTED }),
            Line::from(shortcuts),
        ]),
        rows[3],
    );
    if let Some(modal) = &app.modal {
        draw_modal(frame, modal, app.error.then_some(app.message.as_str()));
    }
}

fn draw_sidebar(frame: &mut Frame, app: &mut App, area: Rect) {
    frame.render_widget(panel(" YOUR SPACE "), area);
    let inner = area.inner(ratatui::layout::Margin::new(1, 1));
    let footer = if inner.height >= 12 { 5 } else { 0 };
    let rows = Layout::vertical([Constraint::Min(0), Constraint::Length(footer)]).split(inner);
    let items = NAV
        .iter()
        .enumerate()
        .map(|(i, name)| {
            ListItem::new(Line::from(vec![
                Span::styled(format!(" {}  ", i + 1), Style::default().fg(MUTED)),
                Span::raw(*name),
            ]))
            .style(if i == app.nav {
                Style::default().fg(GREEN)
            } else {
                Style::default().fg(TEXT)
            })
        })
        .collect::<Vec<_>>();
    let stride = if usize::from(rows[0].height) >= NAV.len() * 2 - 1 {
        2
    } else {
        1
    };
    let items = if stride == 2 {
        items
            .into_iter()
            .flat_map(|item| [item, ListItem::new("")])
            .collect()
    } else {
        items
    };
    let mut state = ListState::default().with_selected(Some(if app.sidebar_focus {
        app.nav_cursor * stride
    } else {
        app.nav * stride
    }));
    frame.render_stateful_widget(
        List::new(items).highlight_style(
            Style::default()
                .bg(ACTIVE)
                .fg(GREEN)
                .add_modifier(Modifier::BOLD),
        ),
        rows[0],
        &mut state,
    );
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(" ───────────────────").fg(BORDER),
            Line::from(if app.signed_in {
                " ● Catalog connected"
            } else {
                " ◌ Connect Spotify"
            })
            .fg(if app.signed_in { GREEN } else { MUTED }),
            Line::from(" Ctrl+L  Account").fg(MUTED),
            Line::from(" Rust · native audio").fg(MUTED),
        ]),
        rows[1],
    );
    app.sidebar_rect = rows[0];
    app.sidebar_stride = stride;
    app.sidebar_offset = state.offset();
}

fn draw_content(frame: &mut Frame, app: &mut App, area: Rect) {
    if app.needs_catalog_setup() {
        draw_catalog_setup(frame, app, area);
        return;
    }
    if app.nav == 5 {
        draw_settings(frame, app, area);
        return;
    }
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
            .style(Style::default().fg(if app.search_edit { TEXT } else { MUTED }))
            .block(
                panel(if app.nav == LOCAL_NAV {
                    " FOLDER "
                } else {
                    " DISCOVER "
                })
                .border_style(Style::default().fg(if app.search_edit {
                    GREEN
                } else {
                    BORDER
                })),
            ),
        parts[0],
    );
    if app.nav == LOCAL_NAV {
        frame.render_widget(
            Paragraph::new(" Backspace  Parent directory").fg(MUTED),
            parts[1],
        );
    } else if app.nav == 0 {
        let tabs = TYPES
            .iter()
            .enumerate()
            .flat_map(|(i, (label, _))| {
                [
                    Span::styled(
                        format!(" {label} "),
                        if i == app.search_type {
                            Style::default().bg(ACTIVE).fg(GREEN).bold()
                        } else {
                            Style::default().fg(MUTED)
                        },
                    ),
                    Span::raw("  "),
                ]
            })
            .collect::<Vec<_>>();
        frame.render_widget(Paragraph::new(Line::from(tabs)), parts[1]);
    } else {
        frame.render_widget(
            Paragraph::new(format!(" {}", app.content.title))
                .fg(PURPLE)
                .bold(),
            parts[1],
        );
    }
    let list = parts[2];
    app.list_rect = list;
    if app.content.items.is_empty() {
        let (title, lines) = if app.loading {
            (
                "Loading",
                vec![if app.nav == LOCAL_NAV {
                    "Reading this folder…"
                } else {
                    "Fetching your music…"
                }],
            )
        } else if app.nav == LOCAL_NAV {
            ("No FLAC files here", vec!["Ctrl+O opens another folder."])
        } else if app.nav == 0 && app.search.text.is_empty() {
            (
                "Find your next repeat",
                vec![
                    "Press / and search for a song, artist, or album.",
                    "Use [ and ] to switch search categories.",
                    "Enter opens a collection or plays a track.",
                ],
            )
        } else if app.nav == 3 {
            (
                "A little room for more music",
                vec![
                    "Your upcoming tracks will appear here.",
                    "Select a song and press a to add it to the queue.",
                ],
            )
        } else {
            (
                "Nothing here yet",
                vec![
                    "Try another search or view.",
                    "Spotify may restrict access to some playlists.",
                ],
            )
        };
        let mut text = vec![
            Line::from(""),
            Line::from("♪").fg(GREEN).bold(),
            Line::from(""),
            Line::from(title).fg(TEXT).bold(),
            Line::from(""),
        ];
        text.extend(lines.into_iter().map(|line| Line::from(line).fg(MUTED)));
        frame.render_widget(
            Paragraph::new(text)
                .alignment(Alignment::Center)
                .wrap(Wrap { trim: false })
                .block(panel(" MUSIC ")),
            list,
        );
        return;
    }
    let show_album = area.width >= 90;
    let rows = app.content.items.iter().enumerate().map(|(i, item)| {
        let current = !item.uri.is_empty() && item.uri == app.playback.item.uri;
        let kind = match item.kind.as_str() {
            "album" => "ALB",
            "artist" => "ART",
            "playlist" => "LIST",
            "directory" => "DIR",
            "local" => "FLAC",
            _ => "",
        };
        let mut cells = vec![
            Cell::from(if current {
                "▶".into()
            } else {
                format!("{}", i + 1)
            })
            .fg(if current { GREEN } else { MUTED }),
            Cell::from(item.title.clone()).style(if current {
                Style::default().fg(GREEN).bold()
            } else {
                Style::default().fg(TEXT)
            }),
            Cell::from(item.artist.clone()).fg(MUTED),
        ];
        if show_album {
            cells.push(Cell::from(item.album.clone()).fg(MUTED));
        }
        cells.push(
            Cell::from(if item.duration_ms > 0 {
                time(item.duration_ms)
            } else {
                kind.into()
            })
            .fg(MUTED),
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
    app.content.selected = app.content.selected.min(app.content.items.len() - 1);
    app.table.select(Some(app.content.selected));
    frame.render_stateful_widget(
        Table::new(rows, widths)
            .header(Row::new(header).fg(MUTED).bottom_margin(1))
            .column_spacing(1)
            .row_highlight_style(Style::default().bg(ACTIVE))
            .highlight_symbol("▎")
            .block(panel(&format!(" {} ", app.content.title))),
        list,
        &mut app.table,
    );
}

fn draw_catalog_setup(frame: &mut Frame, app: &mut App, area: Rect) {
    let block = panel(" ACCOUNT SETUP ").border_style(Style::default().fg(GREEN));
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
        Paragraph::new("Set up Spotify").centered().fg(TEXT).bold(),
        rows[0],
    );
    frame.render_widget(
        Paragraph::new("Sign in to browse and play your music.")
            .centered()
            .fg(MUTED),
        rows[1],
    );
    let action = Line::from(vec![
        Span::styled(" Enter / Ctrl+L ", Style::default().bg(GREEN).fg(BG).bold()),
        Span::styled(
            " Connect Spotify ",
            Style::default().bg(ACTIVE).fg(GREEN).bold(),
        ),
    ]);
    let [button] = Layout::horizontal([Constraint::Length(action.width() as u16)])
        .flex(Flex::Center)
        .areas(rows[3]);
    frame.render_widget(action, button);
    app.setup_button = button;
}

fn draw_settings(frame: &mut Frame, app: &App, area: Rect) {
    let soloist = app.spotify_engine == SpotifyEngine::Soloist;
    let lines = vec![
        Line::from("  ACCOUNT").fg(GREEN).bold(),
        Line::from(if app.signed_in {
            "  Spotify catalog connected"
        } else {
            "  Spotify account disconnected"
        })
        .fg(MUTED),
        Line::from("  Ctrl+L  Connect or reconnect the catalog").fg(TEXT),
        Line::from(""),
        Line::from(if soloist {
            "  SPOTIFY SOLOIST"
        } else {
            "  LIBRESPOT"
        })
        .fg(GREEN)
        .bold(),
        Line::from(if soloist {
            "  e       Restart Soloist"
        } else {
            "  e       Connect or retry audio"
        })
        .fg(TEXT),
        Line::from(if soloist {
            "  Shift+K Save the Soloist API key"
        } else {
            "  Shift+A Authorize audio again"
        })
        .fg(TEXT),
        Line::from(if soloist {
            "  First use · select Pulso in the Spotify mobile app"
        } else {
            "  Configured maximum bitrate · 320 kbps"
        })
        .fg(MUTED),
    ];
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(panel(" SETTINGS ")),
        area,
    );
}

fn audio_hint(app: &App) -> Option<(&'static str, &'static str)> {
    if app.local_active || app.playback.logged_in {
        None
    } else if app.nav == LOCAL_NAV {
        Some(("Local playback", "Choose a FLAC file and press Enter."))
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
                "Waiting for Soloist",
                "Open Settings (6) and press e to retry or Shift+K to set up the key.",
            ))
        }
    } else if !app.streaming_authorized {
        Some((
            "Authorize Spotify audio",
            "Press Enter on a track, or open Settings (6) and press e.",
        ))
    } else {
        Some((
            "Waiting for native audio",
            "To retry the connection, open Settings (6) and press e.",
        ))
    }
}

fn draw_player(frame: &mut Frame, app: &mut App, area: Rect, audio_hint: Option<(&str, &str)>) {
    frame.render_widget(panel(" NOW PLAYING "), area);
    let inner = area.inner(ratatui::layout::Margin::new(1, 1));
    let [details, transport] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(inner);
    draw_transport(frame, app, transport);
    let problem = app.audio_problem();
    if let Some((heading, hint)) = problem
        .map(|message| ("Audio needs attention", message))
        .or(audio_hint)
        .or_else(|| {
            app.playback.item.uri.is_empty().then_some(
                if app.local_active && app.playback.buffering {
                    ("Opening FLAC", "Starting the local audio output.")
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
                    .fg(if problem.is_some() { RED } else { GREEN })
                    .bold(),
                Line::from(hint).fg(TEXT),
            ])
            .wrap(Wrap { trim: true }),
            details.inner(ratatui::layout::Margin::new(1, 0)),
        );
        return;
    }
    let cols = Layout::horizontal([
        Constraint::Length(9),
        Constraint::Min(10),
        Constraint::Length(20),
    ])
    .spacing(1)
    .split(details);
    frame.render_widget(
        Paragraph::new(vec![
            Line::from("╭─────╮"),
            Line::from("│  ♪  │"),
            Line::from("╰─────╯"),
        ])
        .fg(PURPLE)
        .alignment(Alignment::Center),
        cols[0],
    );
    let item = &app.playback.item;
    let title = if item.title.is_empty() {
        "Nothing playing yet"
    } else {
        &item.title
    };
    let subtitle = if item.artist.is_empty() {
        "Choose something you love.".to_owned()
    } else if item.album.is_empty() {
        item.artist.clone()
    } else {
        format!("{} · {}", item.artist, item.album)
    };
    let pos = app.playback.position();
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(0),
    ])
    .split(cols[1]);
    frame.render_widget(Paragraph::new(title).fg(TEXT).bold(), rows[0]);
    frame.render_widget(Paragraph::new(subtitle).fg(MUTED), rows[1]);
    let progress = Layout::horizontal([
        Constraint::Length(6),
        Constraint::Min(1),
        Constraint::Length(6),
    ])
    .spacing(1)
    .split(rows[3]);
    frame.render_widget(Paragraph::new(time(pos)).fg(MUTED), progress[0]);
    let ratio = if item.duration_ms > 0 {
        app.seek_bar = progress[1];
        pos as f64 / item.duration_ms as f64
    } else {
        0.0
    };
    frame.render_widget(
        LineGauge::default()
            .label("")
            .ratio(ratio.clamp(0.0, 1.0))
            .filled_style(Style::default().fg(GREEN))
            .unfilled_style(Style::default().fg(BORDER)),
        progress[1],
    );
    frame.render_widget(
        Paragraph::new(time(item.duration_ms))
            .fg(MUTED)
            .alignment(Alignment::Right),
        progress[2],
    );
    let state = if app.playback.buffering {
        "◌  BUFFERING"
    } else if app.playback.playing {
        "Ⅱ  PLAYING"
    } else if app.playback.ended {
        "■  FINISHED"
    } else {
        "▶  PAUSED"
    };
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(state).fg(GREEN),
            Line::from(format!("Volume {}%  − / +", app.playback.volume)).fg(MUTED),
            if app.local_active {
                Line::from("p  Restart track").fg(MUTED)
            } else {
                Line::from(match app.playback.repeat.as_str() {
                    "context" => "Loop collection",
                    "track" => "Loop track",
                    _ => "",
                })
                .fg(MUTED)
            },
        ])
        .alignment(Alignment::Right),
        cols[2],
    );
}

fn draw_transport(frame: &mut Frame, app: &mut App, area: Rect) {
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
            (false, _, _) => Style::default().fg(MUTED),
            (true, _, Transport::TogglePlay) => Style::default().bg(GREEN).fg(BG).bold(),
            (true, true, _) => Style::default().bg(ACTIVE).fg(GREEN).bold(),
            _ => Style::default().bg(BORDER).fg(TEXT),
        };
        if enabled {
            app.transport_buttons[index] = rect;
        }
        frame.render_widget(Line::from(label).style(style), rect);
    }
}

fn draw_modal(frame: &mut Frame, modal: &Modal, error: Option<&str>) {
    let area = frame.area();
    let help = matches!(modal, Modal::Help);
    let width = area.width.saturating_sub(6).min(88);
    let height = area
        .height
        .saturating_sub(4)
        .min(if help { 24 } else { 18 });
    let rect = Rect::new(
        (area.width - width) / 2,
        (area.height - height) / 2,
        width,
        height,
    );
    frame.render_widget(Clear, rect);
    let (title, lines, input, hidden) = match modal {
        Modal::Help => (
            " KEYBOARD ",
            vec![
                "NAVIGATION",
                "  /  Search      1–7  Views      Tab  Sidebar / results",
                "  ↑↓ or j/k  Select      Enter  Open / play",
                "  Backspace  Back      PageDown  More results",
                "  [ / ]  Search category      a  Add track to queue",
                "",
                "PLAYBACK",
                "  Space  Play / pause      n / p  Next / previous",
                "  ← / →  Seek 10 seconds      − / +  Volume",
                "  s  Mix      r  Loop      Ctrl+Enter  Play collection",
                "",
                "ACCOUNT & APP",
                "  Ctrl+L  Connect Spotify      Ctrl+O  Open Spotify link",
                "  Ctrl+R  Reload view      q / Ctrl+C  Quit",
                "  Esc  Close / cancel",
            ],
            None,
            false,
        ),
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
    frame.render_widget(panel(title).border_style(Style::default().fg(PURPLE)), rect);
    let mut inner = rect.inner(ratatui::layout::Margin::new(2, 1));
    if help {
        let [body, footer] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(inner);
        frame.render_widget(
            Line::from(concat!("Pulso v", env!("CARGO_PKG_VERSION")))
                .right_aligned()
                .fg(PURPLE),
            footer,
        );
        inner = body;
    }
    let mut text = lines
        .into_iter()
        .map(|line| Line::from(line).fg(MUTED))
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
        text.push(Line::from(format!("> {tail}▏")).fg(GREEN));
    }
    if let Some(error) = error {
        text.push(Line::from(""));
        text.push(Line::from(error).fg(RED));
    }
    frame.render_widget(
        Paragraph::new(Text::from(text)).wrap(Wrap { trim: false }),
        inner,
    );
}

fn time(ms: u64) -> String {
    format!("{}:{:02}", ms / 60000, (ms / 1000) % 60)
}
