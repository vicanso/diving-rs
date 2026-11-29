#[cfg(feature = "tui")]
mod terminal_tui {
    use std::env;
    use std::error::Error;
    use std::io;
    #[cfg(not(windows))]
    use std::process::{self, Command};
    use std::sync::atomic::{AtomicBool, Ordering};
    #[cfg(not(windows))]
    use std::sync::mpsc::{sync_channel, Receiver};

    use crossterm::cursor::Show;
    use crossterm::event::{
        self, DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
        EnableFocusChange, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
        KeyModifiers, MediaKeyCode, ModifierKeyCode, MouseButton as CtMouseButton, MouseEvent,
        MouseEventKind,
    };
    use crossterm::execute;
    use crossterm::terminal::{
        disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
    };
    #[cfg(not(windows))]
    use crossterm::terminal::{Clear, ClearType};
    use diving_ui::{tui_root, TuiLaunch};
    use nsh_platform_tui::{
        run_app as run_nsh_tui, App, AppOptions, AppView, ColorDepth, Graphics, Input, Limits,
        Modifiers, MouseButton, MouseInput, MouseKind, RunEvent, TerminalCapabilities,
    };
    use ratatui_core::terminal::Terminal;
    use ratatui_crossterm::CrosstermBackend;
    #[cfg(not(windows))]
    use signal_hook::consts::SIGCONT;
    #[cfg(not(windows))]
    use signal_hook_registry::{register, unregister};

    static TUI_ACTIVE: AtomicBool = AtomicBool::new(false);

    struct TerminalGuard;

    impl Drop for TerminalGuard {
        fn drop(&mut self) {
            restore_terminal();
        }
    }

    fn enter_terminal() -> io::Result<()> {
        enable_raw_mode()?;
        execute!(
            io::stdout(),
            EnterAlternateScreen,
            EnableMouseCapture,
            EnableBracketedPaste,
            EnableFocusChange
        )?;
        TUI_ACTIVE.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// Restores terminal raw mode, alternate screen, mouse capture, and cursor if active.
    pub fn restore_terminal() {
        if TUI_ACTIVE.swap(false, Ordering::SeqCst) {
            let _ = disable_raw_mode();
            let _ = execute!(
                io::stdout(),
                DisableFocusChange,
                DisableBracketedPaste,
                DisableMouseCapture,
                LeaveAlternateScreen,
                Show
            );
        }
    }

    fn detect_color_depth() -> ColorDepth {
        if env::var_os("NO_COLOR").is_some_and(|val| !val.is_empty()) {
            return ColorDepth::Monochrome;
        }
        if let Ok(colorterm) = env::var("COLORTERM") {
            let lower = colorterm.to_ascii_lowercase();
            if lower.contains("truecolor") || lower.contains("24bit") {
                return ColorDepth::TrueColor;
            }
        }
        if let Ok(term) = env::var("TERM") {
            if term.to_ascii_lowercase().contains("256color") {
                return ColorDepth::Ansi256;
            }
        }
        ColorDepth::TrueColor
    }

    fn build_app_options() -> AppOptions {
        let mut capabilities = TerminalCapabilities::default();
        capabilities.colors = detect_color_depth();
        capabilities.graphics = Graphics::Blocks;

        let mut options = AppOptions::default();
        options.limits = Limits::standalone();
        options.capabilities = capabilities;
        options
    }

    fn convert_modifiers(mods: KeyModifiers) -> Modifiers {
        Modifiers {
            ctrl: mods.contains(KeyModifiers::CONTROL),
            alt: mods.contains(KeyModifiers::ALT),
            shift: mods.contains(KeyModifiers::SHIFT),
            cmd: mods.contains(KeyModifiers::SUPER),
            alt_graph: false,
        }
    }

    fn convert_mouse_button(button: CtMouseButton) -> MouseButton {
        match button {
            CtMouseButton::Left => MouseButton::Left,
            CtMouseButton::Right => MouseButton::Right,
            CtMouseButton::Middle => MouseButton::Middle,
        }
    }

    fn convert_mouse_event(mouse: MouseEvent) -> MouseInput {
        let mut input = MouseInput::default();
        input.column = mouse.column;
        input.row = mouse.row;
        input.modifiers = convert_modifiers(mouse.modifiers);
        input.kind = match mouse.kind {
            MouseEventKind::Down(button) => MouseKind::Down(convert_mouse_button(button)),
            MouseEventKind::Up(button) => MouseKind::Up(convert_mouse_button(button)),
            MouseEventKind::Moved | MouseEventKind::Drag(_) => MouseKind::Move,
            MouseEventKind::ScrollUp => MouseKind::Wheel { x: 0, y: -1 },
            MouseEventKind::ScrollDown => MouseKind::Wheel { x: 0, y: 1 },
            MouseEventKind::ScrollLeft => MouseKind::Wheel { x: -1, y: 0 },
            MouseEventKind::ScrollRight => MouseKind::Wheel { x: 1, y: 0 },
        };
        input
    }

    fn key_name(code: KeyCode) -> String {
        match code {
            KeyCode::Char(c) => c.to_string(),
            KeyCode::Enter => "Enter".into(),
            KeyCode::Esc => "Escape".into(),
            KeyCode::Tab | KeyCode::BackTab => "Tab".into(),
            KeyCode::Backspace => "Backspace".into(),
            KeyCode::Delete => "Delete".into(),
            KeyCode::Insert => "Insert".into(),
            KeyCode::Home => "Home".into(),
            KeyCode::End => "End".into(),
            KeyCode::PageUp => "PageUp".into(),
            KeyCode::PageDown => "PageDown".into(),
            KeyCode::Left => "ArrowLeft".into(),
            KeyCode::Right => "ArrowRight".into(),
            KeyCode::Up => "ArrowUp".into(),
            KeyCode::Down => "ArrowDown".into(),
            KeyCode::F(number) => format!("F{number}"),
            KeyCode::CapsLock => "CapsLock".into(),
            KeyCode::ScrollLock => "ScrollLock".into(),
            KeyCode::NumLock => "NumLock".into(),
            KeyCode::PrintScreen => "PrintScreen".into(),
            KeyCode::Pause => "Pause".into(),
            KeyCode::Menu => "ContextMenu".into(),
            KeyCode::Media(media) => match media {
                MediaKeyCode::Play => "MediaPlay",
                MediaKeyCode::Pause => "MediaPause",
                MediaKeyCode::PlayPause => "MediaPlayPause",
                MediaKeyCode::Reverse => "MediaReverse",
                MediaKeyCode::Stop => "MediaStop",
                MediaKeyCode::FastForward => "MediaFastForward",
                MediaKeyCode::Rewind => "MediaRewind",
                MediaKeyCode::TrackNext => "MediaTrackNext",
                MediaKeyCode::TrackPrevious => "MediaTrackPrevious",
                MediaKeyCode::Record => "MediaRecord",
                MediaKeyCode::LowerVolume => "AudioVolumeDown",
                MediaKeyCode::RaiseVolume => "AudioVolumeUp",
                MediaKeyCode::MuteVolume => "AudioVolumeMute",
            }
            .into(),
            KeyCode::Modifier(modifier) => match modifier {
                ModifierKeyCode::LeftShift | ModifierKeyCode::RightShift => "Shift",
                ModifierKeyCode::LeftControl | ModifierKeyCode::RightControl => "Control",
                ModifierKeyCode::LeftAlt | ModifierKeyCode::RightAlt => "Alt",
                ModifierKeyCode::LeftSuper
                | ModifierKeyCode::RightSuper
                | ModifierKeyCode::LeftMeta
                | ModifierKeyCode::RightMeta => "Meta",
                ModifierKeyCode::LeftHyper | ModifierKeyCode::RightHyper => "Hyper",
                ModifierKeyCode::IsoLevel3Shift | ModifierKeyCode::IsoLevel5Shift => "AltGraph",
            }
            .into(),
            KeyCode::Null | KeyCode::KeypadBegin => "Unidentified".into(),
        }
    }

    fn convert_key_event(key: KeyEvent) -> RunEvent {
        let name = key_name(key.code);
        let mut modifiers = convert_modifiers(key.modifiers);
        if key.code == KeyCode::BackTab {
            modifiers.shift = true;
        }
        if key.kind == KeyEventKind::Repeat {
            RunEvent::Input(Input::KeyRepeat {
                key: name,
                modifiers,
            })
        } else {
            RunEvent::Input(Input::Key {
                key: name,
                modifiers,
                release: key.kind == KeyEventKind::Release,
            })
        }
    }

    fn convert_event(event: Event) -> RunEvent {
        match event {
            Event::Resize(..) => RunEvent::Redraw,
            Event::FocusGained => RunEvent::Input(Input::Focus(true)),
            Event::FocusLost => RunEvent::Input(Input::Focus(false)),
            Event::Paste(text) => RunEvent::Input(Input::Paste(text)),
            Event::Mouse(mouse) => RunEvent::Input(Input::Mouse(convert_mouse_event(mouse))),
            Event::Key(key) => convert_key_event(key),
        }
    }

    #[cfg(not(windows))]
    fn is_suspend_key(event: &Event) -> bool {
        matches!(
            event,
            Event::Key(KeyEvent {
                code: KeyCode::Char('z'),
                modifiers,
                kind: KeyEventKind::Press,
                ..
            }) if modifiers.contains(KeyModifiers::CONTROL)
        )
    }

    #[cfg(not(windows))]
    fn suspend_and_resume(sigcont_rx: &Receiver<bool>) -> io::Result<bool> {
        restore_terminal();
        let mut child = Command::new("kill")
            .args(["-s", "STOP", &process::id().to_string()])
            .spawn()?;
        child.wait()?;
        if sigcont_rx.recv().is_err() {
            return Ok(false);
        }
        enter_terminal()?;
        execute!(io::stdout(), Clear(ClearType::All))?;
        Ok(true)
    }

    /// Launches the interactive Native Shell TUI for a pre-analyzed container image.
    pub fn run_app(launch: TuiLaunch) -> Result<(), Box<dyn Error>> {
        #[cfg(not(windows))]
        let (tx, rx) = sync_channel::<bool>(1);
        #[cfg(not(windows))]
        let signal = {
            // SAFETY: Closure only pushes a marker over a lock-free bounded channel.
            let id = unsafe {
                register(SIGCONT, move || {
                    let _ = tx.try_send(true);
                })
            }?;
            Some(id)
        };

        enter_terminal()?;
        let _guard = TerminalGuard;

        let backend = CrosstermBackend::new(io::stdout());
        let mut terminal = Terminal::new(backend)?;
        let mut view = AppView::new(build_app_options());

        // Prime initial viewport bounds so Frame 1 lays out to the active terminal grid.
        terminal.draw(|frame| view.render(frame, frame.area()))?;
        view.load(App::Rust(tui_root(launch)))?;

        let result = run_nsh_tui(&mut terminal, &mut view, |timeout| {
            if !event::poll(timeout)? {
                return Ok(RunEvent::Idle);
            }
            let ev = event::read()?;
            #[cfg(not(windows))]
            if is_suspend_key(&ev) {
                return if suspend_and_resume(&rx)? {
                    Ok(RunEvent::Redraw)
                } else {
                    Ok(RunEvent::Exit)
                };
            }
            Ok(convert_event(ev))
        });

        restore_terminal();
        #[cfg(not(windows))]
        if let Some(id) = signal {
            unregister(id);
        }
        result?;
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use std::path::PathBuf;
        use std::sync::Arc;
        use std::thread;
        use std::time::{Duration, Instant};

        use diving_core::{
            Analyzer, DockerAnalyzeResult, FileTreeItem, ImageLayer, Lang, Op, Recommendation,
            RuntimeCompat,
        };
        use ratatui_core::backend::TestBackend;
        use tempfile::TempDir;

        use super::*;

        fn buffer_text(terminal: &Terminal<TestBackend>) -> String {
            let buf = terminal.backend().buffer();
            (0..buf.area.height)
                .map(|y| {
                    (0..buf.area.width)
                        .map(|x| buf[(x, y)].symbol())
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n")
        }

        fn start_test_view(
            launch: TuiLaunch,
            cols: u16,
            rows: u16,
            data_dir: PathBuf,
        ) -> (Terminal<TestBackend>, AppView) {
            let mut terminal = Terminal::new(TestBackend::new(cols, rows)).unwrap();
            let mut options = build_app_options();
            options.data_dir = Some(data_dir);
            let mut view = AppView::new(options);
            terminal
                .draw(|frame| view.render(frame, frame.area()))
                .unwrap();
            view.load(App::Rust(tui_root(launch))).unwrap();
            (terminal, view)
        }

        fn pump_until(
            terminal: &mut Terminal<TestBackend>,
            view: &mut AppView,
            predicate: impl Fn(&AppView, &str) -> bool,
        ) -> String {
            let deadline = Instant::now() + Duration::from_secs(3);
            let mut last = String::new();
            while Instant::now() < deadline {
                view.draw_terminal(terminal).unwrap();
                last = buffer_text(terminal);
                if predicate(view, &last) {
                    return last;
                }
                thread::sleep(Duration::from_millis(15));
            }
            last
        }

        fn send_key(view: &mut AppView, key: &str) {
            view.handle(Input::Key {
                key: key.to_owned(),
                modifiers: Modifiers::default(),
                release: false,
            });
        }

        fn sample_analyzer() -> Analyzer {
            Analyzer::builder()
                .build()
                .expect("build ephemeral test analyzer")
        }

        #[test]
        fn zero_layer_image_renders_and_quits_on_q() {
            let tmp = TempDir::new().unwrap();
            let result = DockerAnalyzeResult {
                name: "empty:latest".to_owned(),
                ..Default::default()
            };
            let launch = TuiLaunch {
                image_ref: "empty:latest".to_owned(),
                result: Arc::new(result),
                lang: Lang::En,
                analyzer: sample_analyzer(),
                config_dir: Some(tmp.path().to_path_buf()),
            };

            let (mut terminal, mut view) = start_test_view(launch, 80, 24, tmp.path().join("data"));
            let screen = pump_until(&mut terminal, &mut view, |_, txt| {
                txt.contains("empty:latest")
            });
            assert!(screen.contains("empty:latest"), "{screen}");
            assert!(screen.contains("[q]Quit"), "{screen}");

            send_key(&mut view, "q");
            let after_quit = pump_until(&mut terminal, &mut view, |v, _| v.exit_requested());
            assert!(view.exit_requested(), "expected q to quit:\n{after_quit}");
            view.stop();
        }

        #[test]
        fn many_layers_on_80x24_render_two_pane_layout() {
            let tmp = TempDir::new().unwrap();
            let layers: Vec<ImageLayer> = (0..18)
                .map(|i| ImageLayer {
                    digest: format!("sha256:{i:064x}"),
                    cmd: format!("RUN step {i}"),
                    size: 1024 * (i as u64 + 1),
                    ..Default::default()
                })
                .collect();
            let mut file_tree_list = vec![vec![]; layers.len()];
            file_tree_list[17] = vec![FileTreeItem {
                name: "etc".into(),
                size: 512,
                children: vec![FileTreeItem {
                    name: "app.conf".into(),
                    mode: "-rw-r--r--".into(),
                    size: 512,
                    op: Op::None,
                    ..Default::default()
                }],
                ..Default::default()
            }];
            let result = DockerAnalyzeResult {
                name: "many:latest".to_owned(),
                arch: "amd64".to_owned(),
                layers,
                file_tree_list,
                total_size: 175_104,
                size: 175_104,
                base_os: "Alpine 3.20".to_owned(),
                runtime_compat: RuntimeCompat::default(),
                ..Default::default()
            };
            let launch = TuiLaunch {
                image_ref: "many:latest".to_owned(),
                result: Arc::new(result),
                lang: Lang::En,
                analyzer: sample_analyzer(),
                config_dir: Some(tmp.path().to_path_buf()),
            };

            let (mut terminal, mut view) = start_test_view(launch, 80, 24, tmp.path().join("data"));
            let screen = pump_until(&mut terminal, &mut view, |_, txt| {
                txt.contains("many:latest") && txt.contains("etc")
            });
            assert!(screen.contains("many:latest"), "{screen}");
            assert!(screen.contains("amd64"), "{screen}");
            assert!(screen.contains("18/18"), "{screen}");
            assert!(screen.contains("171.0 KiB"), "{screen}");
            assert!(screen.contains("etc"), "{screen}");
            assert!(screen.contains("100%"), "{screen}");
            view.stop();
        }

        #[test]
        fn tab_and_order_shortcuts_switch_workspaces() {
            let tmp = TempDir::new().unwrap();
            let layers = vec![
                ImageLayer {
                    digest: format!("sha256:{:064x}", 1),
                    cmd: "FROM alpine:3.20".to_owned(),
                    size: 4096,
                    ..Default::default()
                },
                ImageLayer {
                    digest: format!("sha256:{:064x}", 2),
                    cmd: "RUN apk add curl".to_owned(),
                    size: 8192,
                    ..Default::default()
                },
            ];
            let file_tree_list = vec![
                vec![FileTreeItem {
                    name: "bin".into(),
                    size: 4096,
                    ..Default::default()
                }],
                vec![FileTreeItem {
                    name: "usr".into(),
                    size: 8192,
                    children: vec![FileTreeItem {
                        name: "curl".into(),
                        mode: "-rwxr-xr-x".into(),
                        size: 8192,
                        op: Op::None,
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
            ];
            let result = DockerAnalyzeResult {
                name: "demo:latest".to_owned(),
                layers,
                file_tree_list,
                total_size: 12_288,
                size: 12_288,
                dockerfile: "FROM alpine:3.20\nRUN apk add curl\n".to_owned(),
                recommendations: vec![Recommendation {
                    id: "pkg-cache".to_owned(),
                    severity: "medium".to_owned(),
                    category: "size".to_owned(),
                    title: "Clean package cache".to_owned(),
                    est_saved_bytes: 2048,
                    ..Default::default()
                }],
                ..Default::default()
            };
            let launch = TuiLaunch {
                image_ref: "demo:latest".to_owned(),
                result: Arc::new(result),
                lang: Lang::En,
                analyzer: sample_analyzer(),
                config_dir: Some(tmp.path().to_path_buf()),
            };

            let (mut terminal, mut view) =
                start_test_view(launch, 100, 30, tmp.path().join("data"));
            let initial = pump_until(&mut terminal, &mut view, |_, txt| {
                txt.contains("demo:latest") && txt.contains("usr")
            });
            assert!(initial.contains("usr"), "{initial}");

            // Toggle layer sort order with `r`
            send_key(&mut view, "r");
            let reversed = pump_until(&mut terminal, &mut view, |_, txt| txt.contains("#1"));
            assert!(reversed.contains("#1"), "{reversed}");

            // Switch to Treemap (table mode default in terminal)
            send_key(&mut view, "2");
            let treemap = pump_until(&mut terminal, &mut view, |_, txt| {
                txt.contains("Share") || txt.contains("Name")
            });
            assert!(treemap.contains("Name"), "{treemap}");

            // Switch to Findings
            send_key(&mut view, "3");
            let findings = pump_until(&mut terminal, &mut view, |_, txt| {
                txt.contains("Clean package cache")
            });
            assert!(findings.contains("Clean package cache"), "{findings}");

            // Switch to Dockerfile
            send_key(&mut view, "4");
            let dockerfile = pump_until(&mut terminal, &mut view, |_, txt| {
                txt.contains("RUN apk add curl")
            });
            assert!(dockerfile.contains("RUN apk add curl"), "{dockerfile}");

            // Switch back to File Tree
            send_key(&mut view, "1");
            let files_again = pump_until(&mut terminal, &mut view, |_, txt| txt.contains("usr"));
            assert!(files_again.contains("usr"), "{files_again}");

            view.stop();
        }
    }
}

#[cfg(feature = "tui")]
pub use terminal_tui::{restore_terminal, run_app};

/// Restores terminal state when the `tui` feature is disabled (no-op).
#[cfg(not(feature = "tui"))]
pub fn restore_terminal() {}
