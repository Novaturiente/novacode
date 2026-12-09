//! Fullscreen terminal UI (L9). Speaks protocol types only: agent and UI
//! events in, commands out.

pub mod app;
pub mod ask;
pub mod btw;
pub mod clock;
pub mod dialog;
pub mod editor;
#[cfg(feature = "highlight")]
pub mod highlight;
pub mod hints;
pub mod images;
pub mod keys;
pub mod login;
pub mod markdown;
pub mod panel;
pub mod procs;
pub mod prompt;
pub mod shortcuts;
pub mod statusline;
pub mod term;
pub mod theme;
pub mod transcript;
pub mod wrap;

pub use app::{App, Cmd, Exit, Init, UiEvent};

use crossterm::event::EventStream;
use futures_util::StreamExt;
use novacode_types::AgentEvent;
use std::panic::AssertUnwindSafe;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

/// At most 60 frames a second (L9.3).
const FRAME: Duration = Duration::from_millis(16);

/// Run the UI until the user quits or switches session. Input is handled
/// first; the screen redraws only when something changed, never while idle.
pub async fn run(
    init: Init,
    events: UnboundedReceiver<AgentEvent>,
    ui: UnboundedReceiver<UiEvent>,
    cmds: UnboundedSender<Cmd>,
) -> std::io::Result<Exit> {
    term::install_panic_hook();
    let mut t = term::enter()?;
    let res = run_in(&mut t, init, events, ui, cmds).await;
    term::restore();
    res
}

/// [`run`] on a terminal the caller keeps between sessions. Its last frame stays
/// up while the session is swapped (reload, rewind, /new), and the next run
/// redraws only the cells that changed, so the screen never goes blank.
pub async fn run_in(
    t: &mut term::Term,
    init: Init,
    mut events: UnboundedReceiver<AgentEvent>,
    mut ui: UnboundedReceiver<UiEvent>,
    cmds: UnboundedSender<Cmd>,
) -> std::io::Result<Exit> {
    // This loop runs on the thread that called it (the runtime's `block_on`), never a worker task.
    term::mark_ui_thread();
    let mut app = App::new(init, cmds);
    // L9.17: over SSH or on a loaded machine, fewer frames and a slower spinner.
    let frame = if app.slow() { FRAME * 3 } else { FRAME };
    #[cfg(feature = "images")]
    if let Some(i) = images::Images::detect(app.image_setting()) {
        app.set_images(i);
    }
    let mut input = EventStream::new();
    let mut spin = tokio::time::interval(Duration::from_millis(if app.slow() { 500 } else { 100 }));
    let mut second = tokio::time::interval(Duration::from_secs(1));
    second.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    spin.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_draw = Instant::now() - FRAME;
    let mut deadline: Option<tokio::time::Instant> = None;
    let res = loop {
        // Between frames: an OSC 7577 report from the host (L8.4).
        term::flush_raw(t.backend_mut());
        if app.suspend {
            app.suspend = false;
            if let Err(e) = term::suspend(t) {
                break Err(e);
            }
            app.dirty = true;
        }
        if let Some((path, base)) = app.open_file.take() {
            if let Err(e) = term::open_in_editor(t, &path, base.as_deref()) {
                app.tr.notice(format!("editor failed: {e}"), true);
            }
            if let Some(b) = base {
                let _ = std::fs::remove_file(b);
            }
            app.dirty = true;
        }
        if app.external_editor {
            app.external_editor = false;
            match term::external_editor(t, &app.editor_text()) {
                Ok(Some(s)) => app.set_editor_text(s),
                Ok(None) => {}
                Err(e) => app.tr.notice(format!("$EDITOR failed: {e}"), true),
            }
            app.dirty = true;
        }
        if app.dirty {
            if last_draw.elapsed() >= frame {
                // One pacer step per drawn frame (L9.7).
                let behind = app.pace();
                // L9.3: a panic while drawing is reported, not fatal.
                match std::panic::catch_unwind(AssertUnwindSafe(|| {
                    t.draw(|f| {
                        app.draw(f);
                        app.finish_frame(f);
                    })
                    .map(|_| ())
                })) {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => break Err(e),
                    Err(_) => {
                        *t = term::enter()?;
                        app.tr.notice("drawing failed; details are in the log", true);
                    }
                }
                last_draw = Instant::now();
                // Text still held back, or a motion running (TS4): draw again next frame.
                let again = behind || app.moving();
                app.dirty = again;
                deadline = again.then(|| tokio::time::Instant::from_std(last_draw + frame));
            } else {
                deadline = Some(tokio::time::Instant::from_std(last_draw + frame));
            }
        }
        if let Some(e) = app.exit.take() {
            break Ok(e);
        }
        let age_due = app.reply_age_due().map(tokio::time::Instant::from_std);
        tokio::select! {
            biased;
            ev = input.next() => match ev {
                Some(Ok(ev)) => app.on_event(ev),
                Some(Err(e)) => break Err(e),
                None => break Ok(Exit::Quit),
            },
            Some(ev) = ui.recv() => app.on_ui(ev),
            ev = events.recv() => match ev {
                Some(ev) => app.on_agent(ev),
                None => break Ok(Exit::Quit),
            },
            _ = spin.tick(), if app.busy || app.compacting => {
                app.spinner += 1;
                app.tr.tick();
                app.dirty = true;
            }
            _ = second.tick(), if app.busy || app.panel.visible || app.procs_open() => {
                if app.tick() {
                    app.dirty = true;
                }
            }
            _ = tokio::time::sleep_until(deadline.unwrap_or_else(tokio::time::Instant::now)), if deadline.is_some() => {}
            // Idle: one wake per minute while the last reply's age shows (L9.12).
            _ = tokio::time::sleep_until(age_due.unwrap_or_else(tokio::time::Instant::now)), if age_due.is_some() => {
                app.dirty = true;
            }
        }
    };
    if let Ok(e) = &res {
        app.leaving(e);
        let _ = t.draw(|f| app.draw(f));
    }
    res
}
