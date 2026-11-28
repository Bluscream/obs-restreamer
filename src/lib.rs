//! OBS Studio plugin that controls a [datarhei Restreamer] server from a
//! dock: channels and their egresses with live state, start/stop/restart,
//! "Use for OBS" to point OBS's stream at a channel, egresses that follow
//! OBS's stream, and an alert when an egress fails while OBS is live.
//!
//! It also registers a "Restreamer Output" source (`source`) that plays a
//! channel, fed by the server details in `playback`.
//!
//! The API client is the UI-free [`restreamer`] crate. `worker` runs it on
//! its own thread; `state` and `dock` live on OBS's UI thread; `view`
//! turns server state into table rows.
//!
//! [datarhei Restreamer]: https://github.com/datarhei/restreamer

mod dock;
mod playback;
mod secret;
mod settings;
mod source;
mod state;
mod view;
mod worker;

use std::ffi::CStr;

use obs_rs::frontend::{self, Event, EventCallbackHandle};
use obs_rs::obs_register_module;
use obs_rs::prelude::*;

const LOG_PREFIX: &str = "[restreamer]";
const SETTINGS_FILE: &str = "settings.json";

struct RestreamerModule {
    context: ModuleRef,
    events: Option<EventCallbackHandle>,
}

fn on_event(event: Event) {
    match event {
        Event::StreamingStarted => state::on_streaming(true),
        Event::StreamingStopped => state::on_streaming(false),
        Event::Exit => {
            state::shutdown();
            dock::release();
        }
        _ => {}
    }
}

impl Module for RestreamerModule {
    fn new(context: ModuleRef) -> Self {
        Self {
            context,
            events: None,
        }
    }

    fn get_ctx(&self) -> &ModuleRef {
        &self.context
    }

    fn load(&mut self, load_context: &mut LoadContext) -> bool {
        let logger = obs_rs::log::Logger::new()
            .with_max_level(log::LevelFilter::Info)
            .with_promote_debug(false);
        if logger.init().is_err() {
            // Another plugin in this process already installed a `log` backend.
            eprintln!("{LOG_PREFIX} logger already initialised");
        }
        secret::init();
        let source = source::info(load_context);
        load_context.register_source(source);
        true
    }

    fn post_load(&mut self) {
        let config_path = match self.context.config_path(SETTINGS_FILE) {
            Ok(path) => path,
            Err(err) => {
                log::error!("{LOG_PREFIX} no config directory ({err}); the dock is not added");
                return;
            }
        };
        self.events = Some(frontend::add_event_callback(on_event));
        if let Err(err) = frontend::add_tools_menu_item("Restreamer settings", dock::show_settings)
        {
            log::warn!("{LOG_PREFIX} tools menu item rejected: {err}");
        }
        dock::register();
        state::init(config_path);
        log::info!("{LOG_PREFIX} loaded");
    }

    fn unload(&mut self) {
        self.events = None;
        state::join_worker();
        dock::leak();
    }

    fn description() -> &'static CStr {
        c"Control a datarhei Restreamer server from an OBS dock."
    }

    fn name() -> &'static CStr {
        c"Restreamer"
    }

    fn author() -> &'static CStr {
        c"obs-rs contributors"
    }
}

obs_register_module!(RestreamerModule);
