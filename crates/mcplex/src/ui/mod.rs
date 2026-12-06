//! Rune shell (P3). Headless-first; see `docs/UI-HEADLESS.md`.
//!
//! ## State mechanism
//!
//! `AppSpec::init`/`view`/`poll`/`on_key` are plain function pointers, so the shell cannot
//! capture a runtime handle. Instead the app state *is* [`UiState`], built by
//! [`UiState::default`] in `init`, and the only process-global is the [`UiEvent`] channel
//! installed by [`run`] (or lazily by [`event_sender`]). [`poll`] drains that channel and
//! returns whether it changed anything, so the ACP bridge can deliver resource patches and
//! session updates from another thread without touching the renderer directly.
//!
//! Headless is the primary mode: `rune::run` renders the same tree with `--snap`/`--tree` and
//! replays `--script` input through [`UiState::handle_key`]. The real window uses the identical
//! `view` function.

#[cfg(feature = "gui")]
mod chrome;
#[cfg(feature = "gui")]
pub mod omnibar;
#[cfg(feature = "gui")]
pub mod state;
#[cfg(feature = "gui")]
mod viewers;

#[cfg(feature = "gui")]
pub use chrome::view;
#[cfg(feature = "gui")]
pub use state::{
    Approval, DispatchedCall, Tab, TaskView, ToolSpec, UiEvent, UiState,
};

#[cfg(feature = "gui")]
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
#[cfg(feature = "gui")]
use std::sync::{Mutex, OnceLock};

#[cfg(feature = "gui")]
struct Channel {
    tx: Mutex<Sender<UiEvent>>,
    rx: Mutex<Receiver<UiEvent>>,
}

#[cfg(feature = "gui")]
static CHANNEL: OnceLock<Channel> = OnceLock::new();

#[cfg(feature = "gui")]
fn channel() -> &'static Channel {
    CHANNEL.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        Channel {
            tx: Mutex::new(tx),
            rx: Mutex::new(rx),
        }
    })
}

/// A sender for [`UiEvent`]s. Safe to call before [`run`]; the first call installs the channel
/// that `run`'s poll drains.
#[cfg(feature = "gui")]
pub fn event_sender() -> Sender<UiEvent> {
    channel().tx.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Build the app spec and hand it to Rune. Headless runs (`--snap`, `--tree`, `--script`)
/// return after rendering; a windowed run blocks until the window closes.
#[cfg(feature = "gui")]
pub fn run() -> anyhow::Result<()> {
    let _ = channel();
    let spec = rune::AppSpec::<UiState> {
        scenes: &[
            ("surface", |s| {
                s.open_tab("ui://surface/demo", "main", true);
            }),
            ("args", |s| {
                s.begin_tool_by_name("write_file");
            }),
            ("approval", |s| {
                s.apply_session_update(&serde_json::json!({
                    "type": "input_required",
                    "request_id": "req-demo",
                    "question": "Allow write_file to edit src/main.rs?"
                }));
            }),
        ],
        poll: Some(poll),
        on_key: Some(on_key),
        ..rune::AppSpec::new("mcplex", (1280.0, 800.0), UiState::default, chrome::view)
    };
    rune::run(spec);
    Ok(())
}

#[cfg(feature = "gui")]
fn poll(state: &mut UiState, _dt: f64, _tx: &mut rune::Tx) -> bool {
    let channel = channel();
    let mut changed = false;
    loop {
        let next = {
            let rx = channel.rx.lock().unwrap_or_else(|e| e.into_inner());
            rx.try_recv()
        };
        match next {
            Ok(event) => {
                state.apply_event(event);
                changed = true;
            }
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
        }
    }
    changed
}

#[cfg(feature = "gui")]
fn on_key(state: &mut UiState, event: &rune::KeyEvent, _tx: &mut rune::Tx) -> bool {
    state.handle_key(event)
}
