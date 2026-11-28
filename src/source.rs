//! The "Restreamer Output" source: plays a Restreamer channel inside OBS.
//!
//! A composite source around a private Media Source (`ffmpeg_source`)
//! pointed at the channel's HLS playlist or RTMP stream. The child is
//! reported to libobs as active, so its video and audio flow through this
//! source; it decodes only while this source is shown somewhere (program,
//! preview, a projector), via `show`/`hide`.

use std::ffi::{CStr, CString};

use obs_rs::data::DataObj;
use obs_rs::properties::{Properties, TextProp, TextType};
use obs_rs::source::context::{
    AudioRenderContext, CreatableSourceContext, GlobalContext, VideoRenderContext,
};
use obs_rs::source::traits::{
    AudioRenderSource, CreateError, EnumActiveSource, EnumAllSource, GetDefaultsSource,
    GetHeightSource, GetNameSource, GetPropertiesSource, GetWidthSource, HideSource, ShowSource,
    Sourceable, UpdateSource, VideoRenderSource,
};
use obs_rs::source::{EnumActiveContext, EnumAllContext, SourceRef, SourceType};
use restreamer::ChannelId;

use crate::LOG_PREFIX;
use crate::playback::{self, Protocol};

pub const ID: &CStr = c"restreamer_source";
const CHANNEL: &CStr = c"channel";
const PROTOCOL: &CStr = c"protocol";
const URL: &CStr = c"url";

pub struct RestreamerSource {
    child: SourceRef,
}

/// The URL to play: worked out from the channel when the dock knows the
/// server, otherwise the stored one (also a manual override when no channel
/// is selected).
fn resolve(settings: &mut DataObj) -> String {
    let channel = settings
        .get::<CString>(CHANNEL)
        .and_then(|c| ChannelId::parse(&c.to_string_lossy()));
    let protocol = settings
        .get::<CString>(PROTOCOL)
        .map_or(Protocol::Hls, |p| Protocol::parse(&p.to_string_lossy()));
    if let Some(url) = channel.and_then(|channel| playback::url(channel, protocol))
        && let Ok(text) = CString::new(url)
    {
        settings.set_string(URL, &text);
    }
    settings
        .get::<CString>(URL)
        .map(|url| url.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Settings for the child Media Source.
fn media_settings(url: &str) -> DataObj<'static> {
    let mut media = DataObj::new();
    media.set_bool(c"is_local_file", false);
    media.set_string(c"input", CString::new(url).unwrap_or_default());
    // Decode only while shown (see `show`/`hide`), and resume live on show.
    media.set_bool(c"close_when_inactive", true);
    media.set_bool(c"restart_on_activate", true);
    media.set_bool(c"clear_on_media_end", true);
    media.set_int(c"reconnect_delay_sec", 2);
    media
}

impl Sourceable for RestreamerSource {
    fn get_id() -> &'static CStr {
        ID
    }

    fn get_type() -> SourceType {
        SourceType::Input
    }

    fn create(
        context: &mut CreatableSourceContext<Self>,
        _source: SourceRef,
    ) -> Result<Self, CreateError> {
        let url = resolve(&mut context.settings);
        let child = SourceRef::create_private(
            c"ffmpeg_source",
            c"Restreamer playback",
            Some(&media_settings(&url)),
        )
        .map_err(|err| format!("could not create the media source: {err}"))?;
        log::info!("{LOG_PREFIX} source created for {}", redact(&url));
        Ok(Self { child })
    }
}

/// The URL without its query (RTMP URLs carry the server token there).
fn redact(url: &str) -> &str {
    url.split_once('?').map_or(url, |(base, _)| base)
}

impl GetNameSource for RestreamerSource {
    fn get_name() -> &'static CStr {
        c"Restreamer Output"
    }
}

impl GetDefaultsSource for RestreamerSource {
    fn get_defaults(settings: &mut DataObj) {
        settings.set_default::<CString>(PROTOCOL, c"hls".to_owned());
    }
}

impl GetPropertiesSource for RestreamerSource {
    fn get_properties(&self) -> Properties {
        let mut props = Properties::new();
        if let Some(mut list) = props.add_list::<CString>(CHANNEL, c"Output", false) {
            list.push(c"(custom URL below)", CString::default());
            for (id, name) in playback::channels() {
                let label = CString::new(name).unwrap_or_default();
                list.push(&label, CString::new(id.to_string()).unwrap_or_default());
            }
        }
        if let Some(mut list) = props.add_list::<CString>(PROTOCOL, c"Protocol", false) {
            list.push(c"HLS (like the Restreamer player)", c"hls".to_owned());
            list.push(c"RTMP (lower latency)", c"rtmp".to_owned());
        }
        props.add(
            URL,
            c"Playback URL (filled in from the output once the Restreamer dock is connected)",
            TextProp::new(TextType::Default),
        );
        props
    }
}

impl UpdateSource for RestreamerSource {
    fn update(&mut self, settings: &mut DataObj, _context: &mut GlobalContext) {
        let url = resolve(settings);
        self.child.update_source_settings(&mut media_settings(&url));
        log::info!("{LOG_PREFIX} source now plays {}", redact(&url));
    }
}

impl GetWidthSource for RestreamerSource {
    fn get_width(&self) -> u32 {
        self.child.width()
    }
}

impl GetHeightSource for RestreamerSource {
    fn get_height(&self) -> u32 {
        self.child.height()
    }
}

impl VideoRenderSource for RestreamerSource {
    fn video_render(&mut self, _context: &mut GlobalContext, render: &mut VideoRenderContext) {
        render.render_source(&self.child);
    }
}

impl AudioRenderSource for RestreamerSource {
    fn audio_render(&mut self, audio: &mut AudioRenderContext) {
        audio.forward_child(&self.child);
    }
}

impl EnumActiveSource for RestreamerSource {
    fn enum_active_sources(&mut self, context: &EnumActiveContext) {
        context.enumerate(&self.child);
    }
}

impl EnumAllSource for RestreamerSource {
    fn enum_all_sources(&mut self, context: &EnumAllContext) {
        context.enumerate(&self.child);
    }
}

impl ShowSource for RestreamerSource {
    fn show(&mut self) {
        self.child.inc_active();
    }
}

impl HideSource for RestreamerSource {
    fn hide(&mut self) {
        self.child.dec_active();
    }
}

pub fn info(load: &obs_rs::module::LoadContext) -> obs_rs::source::SourceInfo {
    load.create_source_builder::<RestreamerSource>()
        .with_icon(obs_rs::source::Icon::Media)
        .enable_get_name()
        .enable_get_defaults()
        .enable_get_properties()
        .enable_update()
        .enable_get_width()
        .enable_get_height()
        .enable_video_render()
        .enable_custom_draw()
        .enable_srgb()
        .enable_audio_render()
        .enable_enum_active_sources()
        .enable_enum_all_sources()
        .enable_show()
        .enable_hide()
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logs_never_show_the_token() {
        assert_eq!(
            redact("rtmp://host:1935/x.stream?token=secret"),
            "rtmp://host:1935/x.stream"
        );
        assert_eq!(
            redact("http://host/memfs/x.m3u8"),
            "http://host/memfs/x.m3u8"
        );
    }
}
