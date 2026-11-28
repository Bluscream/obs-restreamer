//! UI-thread state: settings, the last snapshot of the server, alerts, and
//! the handlers behind every dock button and OBS event.
//!
//! Everything here runs on OBS's UI thread. Network work goes to the
//! [`Worker`]; its replies come back through [`obs_rs::task::queue_ui_task`]
//! into [`on_reply`]. No `STATE` borrow is held across a modal dialog,
//! because queued replies run inside the dialog's event loop.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use std::ffi::CString;

use obs_rs::data::DataObj;
use obs_rs::frontend::{self, StreamTarget};
use obs_rs::source::SourceRef;
use restreamer::{Channel, ChannelId, Command, ProcessId, PublishTarget, newly_failed};

use crate::settings::Settings;
use crate::view::{self, Row, Target};
use crate::worker::{Reply, Request, Worker};
use crate::{LOG_PREFIX, dock, playback, source};

struct State {
    config_path: PathBuf,
    settings: Settings,
    channels: Vec<Channel>,
    rows: Vec<Row>,
    /// Egresses that failed while OBS was live, until they recover.
    alerts: BTreeSet<ProcessId>,
    /// A refresh is in flight; the timer does not queue another.
    refreshing: bool,
    /// The last summary a refresh showed. A refresh only rewrites the
    /// status line when its summary changes, so the result of a button
    /// press stays readable instead of being replaced within seconds.
    summary: Option<(String, bool)>,
    /// "With OBS" egresses to start once OBS's stream reaches their channel.
    pending_start: BTreeSet<ProcessId>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    /// Hidden "Restreamer" sources the Preview button opens projectors on,
    /// one per channel; released on `Exit`.
    static PREVIEWS: RefCell<Vec<(ChannelId, String, SourceRef)>> =
        const { RefCell::new(Vec::new()) };
}

/// The network thread; a `static` because `obs_module_unload` joins it.
static WORKER: Mutex<Option<Worker>> = Mutex::new(None);
/// Cleared on `Exit`: replies arriving later are dropped, not queued to a
/// UI that is going away.
static UI_ALIVE: AtomicBool = AtomicBool::new(false);

fn send(request: Request) {
    if let Some(worker) = WORKER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
    {
        worker.send(request);
    }
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with_borrow_mut(|state| state.as_mut().map(f))
}

/// Loads the settings, starts the network thread and connects.
pub fn init(config_path: PathBuf) {
    let settings = Settings::load_with_secret(&config_path).unwrap_or_else(|err| {
        log::warn!(
            "{LOG_PREFIX} could not read {}: {err}; starting unconfigured",
            config_path.display()
        );
        Settings::default()
    });
    dock::set_form(&settings.server_url, &settings.username, &settings.password);
    UI_ALIVE.store(true, Ordering::Release);
    let worker = Worker::spawn(|reply| {
        if UI_ALIVE.load(Ordering::Acquire) {
            obs_rs::task::queue_ui_task(move || on_reply(reply));
        }
    });
    match worker {
        Ok(worker) => *WORKER.lock().unwrap_or_else(PoisonError::into_inner) = Some(worker),
        Err(err) => log::error!("{LOG_PREFIX} could not start the network thread: {err}"),
    }
    let connection = settings.connection();
    if connection.is_some() {
        dock::set_status("Connecting…", false);
    }
    STATE.set(Some(State {
        config_path,
        settings,
        channels: Vec::new(),
        rows: Vec::new(),
        alerts: BTreeSet::new(),
        refreshing: connection.is_some(),
        summary: None,
        pending_start: BTreeSet::new(),
    }));
    send(Request::Connect(connection));
}

/// `Event::Exit`: stop delivering replies and drop the UI state.
pub fn shutdown() {
    UI_ALIVE.store(false, Ordering::Release);
    STATE.take();
    PREVIEWS.take();
}

/// Opens a windowed projector on the selected channel, through a hidden
/// "Restreamer Output" source (not listed, not saved) kept for the session.
pub fn preview() {
    let Some(Target::Channel(channel)) = selected() else {
        dock::set_status("Select a channel to preview.", false);
        return;
    };
    let channel_name = with_state(|state| {
        state
            .channels
            .iter()
            .find(|c| c.id == channel)
            .map(|c| c.name.clone())
    })
    .flatten()
    .unwrap_or_else(|| channel.to_string());
    let existing = PREVIEWS.with_borrow(|previews| {
        previews
            .iter()
            .find(|(id, ..)| *id == channel)
            .map(|(_, name, _)| name.clone())
    });
    let name = match existing {
        Some(name) => name,
        None => match create_preview(channel, &channel_name) {
            Ok(name) => name,
            Err(err) => {
                dock::set_status(&format!("Could not create the preview: {err}."), true);
                return;
            }
        },
    };
    match frontend::open_projector("Source", -1, "", &name) {
        Ok(()) => dock::set_status(&format!("Opened a preview of \"{channel_name}\"."), false),
        Err(err) => dock::set_status(&format!("Could not open the preview: {err}."), true),
    }
}

fn create_preview(channel: ChannelId, channel_name: &str) -> Result<String, String> {
    let name = format!("Restreamer preview: {channel_name}");
    let c_name = CString::new(name.as_str()).map_err(|e| e.to_string())?;
    let mut settings = DataObj::new();
    settings.set_string(
        c"channel",
        CString::new(channel.to_string()).map_err(|e| e.to_string())?,
    );
    settings.set_string(c"protocol", c"hls");
    let mut source =
        SourceRef::create(source::ID, &c_name, Some(&settings)).map_err(|e| e.to_string())?;
    source.set_hidden(true);
    PREVIEWS.with_borrow_mut(|previews| previews.push((channel, name.clone(), source)));
    Ok(name)
}

/// `obs_module_unload`: stop and join the network thread.
pub fn join_worker() {
    let worker = WORKER.lock().unwrap_or_else(PoisonError::into_inner).take();
    drop(worker);
}

pub fn on_reply(reply: Reply) {
    match reply {
        Reply::Channels(Ok(channels)) => show_channels(channels),
        Reply::Channels(Err(err)) => {
            with_state(|state| {
                state.refreshing = false;
                state.summary = None;
                state.channels.clear();
                state.rows.clear();
            });
            dock::show_rows(&[]);
            dock::set_status(&format!("Offline: {err}."), true);
        }
        Reply::NotConnected => {
            with_state(|state| {
                state.refreshing = false;
                state.summary = None;
            });
            dock::set_status("Not connected. Enter the server under ⚙.", false);
        }
        Reply::Commanded(command, results) => {
            let failures: Vec<String> = results
                .iter()
                .filter_map(|(id, result)| result.as_ref().err().map(|err| format!("{id}: {err}")))
                .collect();
            if failures.is_empty() {
                dock::set_status(&format!("Sent {command}."), false);
            } else {
                let text = format!("Could not {command} {}.", failures.join("; "));
                log::warn!("{LOG_PREFIX} {text}");
                dock::set_status(&text, true);
            }
        }
        Reply::Target(channel, result) => apply_target(channel, result),
        Reply::Server(url, rtmp) => {
            let rtmp = rtmp
                .inspect_err(|err| {
                    log::warn!("{LOG_PREFIX} no RTMP settings, sources play HLS only: {err}");
                })
                .ok();
            playback::set_server(url, rtmp);
        }
        Reply::Tested(Ok(text)) => dock::set_status(&text, false),
        Reply::Tested(Err(err)) => dock::set_status(&format!("Test failed: {err}."), true),
    }
}

fn show_channels(channels: Vec<Channel>) {
    let live = frontend::streaming_active();
    let mut to_start = Vec::new();
    let summary = with_state(|state| {
        state.refreshing = false;
        if live {
            for egress in newly_failed(&state.channels, &channels) {
                // Logged once per failure, not on every retry.
                if state.alerts.insert(egress.status.id.clone()) {
                    log::warn!(
                        "{LOG_PREFIX} egress \"{}\" ({}) failed while OBS is live: {}",
                        egress.name,
                        egress.status.id,
                        egress.status.last_logline
                    );
                }
            }
            let (ready, gone) = view::ready_to_start(&channels, &state.pending_start);
            for id in &gone {
                log::warn!("{LOG_PREFIX} \"With OBS\" egress {id} no longer exists");
            }
            for id in ready.iter().chain(&gone) {
                state.pending_start.remove(id);
            }
            to_start = ready;
        }
        state.alerts.retain(|id| {
            Channel::find_egress(&channels, id).is_some_and(|e| !view::recovered(&e.status))
        });
        state.rows = view::rows(&channels, &state.settings.auto_egresses, &state.alerts);
        playback::set_channels(&channels);
        state.channels = channels;
        dock::show_rows(&state.rows);
        let failed: Vec<&str> = state
            .alerts
            .iter()
            .filter_map(|id| Channel::find_egress(&state.channels, id))
            .map(|egress| egress.name.as_str())
            .collect();
        let summary = if failed.is_empty() {
            (
                format!("Connected: {} channel(s).", state.channels.len()),
                false,
            )
        } else {
            (
                format!("⚠ Egress failed while live: {}.", failed.join(", ")),
                true,
            )
        };
        let changed = state.summary.as_ref() != Some(&summary);
        state.summary = Some(summary.clone());
        changed.then_some(summary)
    });
    if let Some(Some((text, alert))) = summary {
        dock::set_status(&text, alert);
    }
    if !to_start.is_empty() {
        log::info!(
            "{LOG_PREFIX} OBS is publishing: starting {} egress(es)",
            to_start.len()
        );
        send(Request::Command(Command::Start, to_start));
    }
}

fn apply_target(channel: ChannelId, result: restreamer::Result<PublishTarget>) {
    let target = match result {
        Ok(target) => target,
        Err(err) => {
            dock::set_status(&format!("Could not get the RTMP address: {err}."), true);
            return;
        }
    };
    if frontend::streaming_active() {
        dock::set_status("Stop streaming before changing the stream target.", true);
        return;
    }
    let obs_target = StreamTarget {
        server: target.server.clone(),
        key: target.key,
    };
    match frontend::set_custom_stream_target(&obs_target) {
        Ok(_) => {
            log::info!(
                "{LOG_PREFIX} stream target set to channel {channel} at {}",
                target.server
            );
            dock::set_status(&format!("OBS now streams to {}.", target.server), false);
        }
        Err(err) => dock::set_status(&format!("Could not set the stream target: {err}."), true),
    }
}

/// Timer tick: refresh while someone can see the result or OBS is live.
pub fn tick() {
    let due = with_state(|state| {
        let due = !state.refreshing
            && state.settings.connection().is_some()
            && (dock::is_visible() || frontend::streaming_active());
        state.refreshing |= due;
        due
    });
    if due == Some(true) {
        send(Request::Refresh);
    }
}

pub fn refresh() {
    with_state(|state| state.refreshing = true);
    send(Request::Refresh);
}

/// The selected row's target, if any row is selected.
fn selected() -> Option<Target> {
    let row = dock::selected_row()?;
    with_state(|state| state.rows.get(row).map(|row| row.target.clone())).flatten()
}

pub fn command(command: Command) {
    let Some(target) = selected() else {
        dock::set_status("Select a channel or egress first.", false);
        return;
    };
    let ids = with_state(|state| view::processes(&state.channels, &target)).unwrap_or_default();
    if !ids.is_empty() {
        dock::set_status(&format!("Sending {command}…"), false);
        send(Request::Command(command, ids));
    }
}

pub fn use_for_obs() {
    let Some(Target::Channel(channel)) = selected() else {
        dock::set_status("Select a channel (not an egress) first.", false);
        return;
    };
    if frontend::streaming_active() {
        dock::set_status("Stop streaming before changing the stream target.", true);
        return;
    }
    let name = with_state(|state| {
        state
            .channels
            .iter()
            .find(|c| c.id == channel)
            .map(|c| c.name.clone())
    })
    .flatten()
    .unwrap_or_else(|| channel.to_string());
    let question = format!(
        "Replace OBS's stream settings (Settings → Stream) with the Restreamer channel \"{name}\"?"
    );
    if qtrs::messagebox::question(None, "Use Restreamer channel", &question) {
        send(Request::Target(channel));
    }
}

pub fn toggle_automation() {
    let Some(Target::Egress(id)) = selected() else {
        dock::set_status("Select an egress first.", false);
        return;
    };
    let saved = with_state(|state| {
        let name = Channel::find_egress(&state.channels, &id)
            .map_or_else(|| id.to_string(), |egress| egress.name.clone());
        let auto = &mut state.settings.auto_egresses;
        let enabled = !auto.remove(id.as_str());
        if enabled {
            auto.insert(id.as_str().to_owned());
        }
        state.rows = view::rows(&state.channels, auto, &state.alerts);
        dock::show_rows(&state.rows);
        (name, enabled, state.settings.save(&state.config_path))
    });
    match saved {
        Some((name, enabled, Ok(()))) => dock::set_status(
            &if enabled {
                format!("\"{name}\" now starts and stops with OBS's stream.")
            } else {
                format!("\"{name}\" no longer follows OBS's stream.")
            },
            false,
        ),
        Some((_, _, Err(err))) => {
            dock::set_status(&format!("Could not save settings: {err}."), true);
        }
        None => {}
    }
}

fn form_settings() -> Option<Settings> {
    let (url, username, password) = dock::form()?;
    with_state(|state| Settings {
        server_url: url.trim().to_owned(),
        username: username.trim().to_owned(),
        password,
        auto_egresses: state.settings.auto_egresses.clone(),
    })
}

pub fn save_settings() {
    let Some(settings) = form_settings() else {
        return;
    };
    let result = with_state(|state| {
        // A different login gets its own store entry; drop the old one.
        if (
            state.settings.server_url.as_str(),
            state.settings.username.as_str(),
        ) != (settings.server_url.as_str(), settings.username.as_str())
        {
            state.settings.forget_secret();
        }
        state.settings = settings.clone();
        state.alerts.clear();
        state.summary = None;
        state.refreshing = settings.connection().is_some();
        settings.save_with_secret(&state.config_path)
    });
    if let Some(Err(err)) = result {
        dock::set_status(&format!("Could not save settings: {err}."), true);
        return;
    }
    dock::set_status("Saved. Connecting…", false);
    send(Request::Connect(settings.connection()));
}

pub fn test_connection() {
    match form_settings().and_then(|settings| settings.connection()) {
        Some(connection) => {
            dock::set_status("Testing…", false);
            send(Request::Test(connection));
        }
        None => dock::set_status("Enter the server URL first.", false),
    }
}

/// `StreamingStarted`: queue the "With OBS" egresses; each starts once a
/// refresh shows OBS's stream arriving in its channel (an egress started
/// earlier fails on its missing input).
/// `StreamingStopped`: stop them.
pub fn on_streaming(started: bool) {
    let ids = with_state(|state| {
        state.alerts.clear();
        state.pending_start.clear();
        let ids = view::automated(&state.settings.auto_egresses);
        if started {
            state.pending_start.extend(ids.iter().cloned());
        }
        ids
    })
    .unwrap_or_default();
    if ids.is_empty() {
        return;
    }
    if started {
        log::info!(
            "{LOG_PREFIX} OBS stream started: {} egress(es) start when it reaches Restreamer",
            ids.len()
        );
        refresh();
    } else {
        log::info!(
            "{LOG_PREFIX} OBS stream stopped: stopping {} egress(es)",
            ids.len()
        );
        send(Request::Command(Command::Stop, ids));
    }
}
