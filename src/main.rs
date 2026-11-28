mod app;
mod collect;
mod snapshot;
mod ui;

use std::io;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use crossterm::{
    event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // On panic, restore the terminal before printing the backtrace.
    std::panic::set_hook(Box::new(|info| {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen, DisableMouseCapture);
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
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let backend = ratatui::backend::CrosstermBackend::new(stdout);
    let mut terminal = ratatui::Terminal::new(backend)?;

    let mut app = app::App::new(force_logs, force_cmds);
    let res = run(&mut terminal, &mut app, &shared);

    // Restore terminal state.
    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    )?;
    terminal.show_cursor()?;

    res
}

fn run(
    terminal: &mut ratatui::Terminal<ratatui::backend::CrosstermBackend<io::Stdout>>,
    app: &mut app::App,
    shared: &Arc<RwLock<snapshot::Snapshot>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let tick = Duration::from_millis(250);
    loop {
        // Pull the latest snapshot (cheap clone; the collector owns a fresh one every second).
        if let Ok(s) = shared.read() {
            app.snapshot = s.clone();
        }

        terminal.draw(|f| ui::draw(f, app))?;

        if event::poll(tick)? {
            if let Event::Key(key) = event::read()? {
                if key.kind == KeyEventKind::Press || key.kind == KeyEventKind::Repeat {
                    if app.handle_key(&key) {
                        return Ok(());
                    }
                }
            }
        }
    }
}
