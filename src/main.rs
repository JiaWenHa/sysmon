#[macro_use]
mod i18n;
mod app;
mod collect;
mod snapshot;
mod ui;

use std::io;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use crossterm::{
    event::{self, Event, KeyEventKind},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Pick the UI language from the system locale before anything renders.
    i18n::init();

    // On panic, restore the terminal before printing the backtrace.
    std::panic::set_hook(Box::new(|info| {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen);
        eprintln!("sysmon panicked: {info}");
    }));

    // Shared snapshot + a background collector thread that refreshes it every second.
    let shared: Arc<RwLock<snapshot::Snapshot>> =
        Arc::new(RwLock::new(snapshot::Snapshot::default()));
    let force_logs = Arc::new(AtomicBool::new(false));
    let force_cmds = Arc::new(AtomicBool::new(false));
    {
        let shared = Arc::clone(&shared);
        let force_logs = Arc::clone(&force_logs);
        let force_cmds = Arc::clone(&force_cmds);
        let (usbmon, usbmon_avail) = collect::spawn_usbmon_reader();
        std::thread::spawn(move || {
            snapshot::run_collector(shared, usbmon, usbmon_avail, force_logs, force_cmds)
        });
    }

    // Enter alternate screen + raw mode.
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = ratatui::backend::CrosstermBackend::new(stdout);
    let mut terminal = ratatui::Terminal::new(backend)?;

    let mut app = app::App::new(force_logs, force_cmds);
    let res = run(&mut terminal, &mut app, &shared);

    // Restore terminal state.
    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;

    res
}

fn run(
    terminal: &mut ratatui::Terminal<ratatui::backend::CrosstermBackend<io::Stdout>>,
    app: &mut app::App,
    shared: &Arc<RwLock<snapshot::Snapshot>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let tick = Duration::from_millis(250);
    // Redraw only when data actually changes (snapshot timestamp), on input,
    // or on terminal resize — never on a fixed idle timer, so mouse text
    // selection is never interrupted by a needless repaint.
    let mut last_ts: u64 = u64::MAX;
    loop {
        // Pull the latest snapshot and detect whether new data arrived.
        let mut snapshot_changed = false;
        if let Ok(s) = shared.read() {
            if s.timestamp != last_ts {
                last_ts = s.timestamp;
                snapshot_changed = true;
            }
            app.snapshot = s.clone();
        }

        let mut redraw = snapshot_changed;
        if event::poll(tick)? {
            match event::read()? {
                Event::Key(key) => {
                    if key.kind == KeyEventKind::Press || key.kind == KeyEventKind::Repeat {
                        redraw = true;
                        if app.handle_key(&key) {
                            return Ok(());
                        }
                    }
                }
                Event::Resize(_, _) => redraw = true,
                _ => {}
            }
        }

        if redraw {
            terminal.draw(|f| ui::draw(f, app))?;
        }
    }
}
