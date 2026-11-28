//! What the "Restreamer" source needs to build playback URLs: the server,
//! its RTMP settings and the channel list. Written by `state` (UI thread)
//! after each refresh; read by source callbacks on whatever thread libobs
//! uses, hence the mutex.

use std::sync::{Mutex, PoisonError};

use restreamer::{Channel, ChannelId, PublishTarget, RtmpConfig, hls_url};
use url::Url;

#[derive(Default)]
struct Playback {
    server: Option<Url>,
    rtmp: Option<RtmpConfig>,
    channels: Vec<(ChannelId, String)>,
}

static PLAYBACK: Mutex<Playback> = Mutex::new(Playback {
    server: None,
    rtmp: None,
    channels: Vec::new(),
});

fn with<R>(f: impl FnOnce(&mut Playback) -> R) -> R {
    f(&mut PLAYBACK.lock().unwrap_or_else(PoisonError::into_inner))
}

/// How the source plays a channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    /// Restreamer's HLS playlist: what its web player uses; a few seconds behind.
    Hls,
    /// RTMP straight from Core: lower latency, needs the server's token.
    Rtmp,
}

impl Protocol {
    pub fn parse(text: &str) -> Self {
        if text == "rtmp" {
            Self::Rtmp
        } else {
            Self::Hls
        }
    }
}

pub fn set_server(server: Url, rtmp: Option<RtmpConfig>) {
    with(|p| {
        p.server = Some(server);
        p.rtmp = rtmp;
    });
}

pub fn set_channels(channels: &[Channel]) {
    let list = channels.iter().map(|c| (c.id, c.name.clone())).collect();
    with(|p| p.channels = list);
}

/// Channel ids and names from the last refresh.
pub fn channels() -> Vec<(ChannelId, String)> {
    with(|p| p.channels.clone())
}

/// The playback URL of `channel`, if the server (and for RTMP its
/// settings) are known yet.
pub fn url(channel: ChannelId, protocol: Protocol) -> Option<String> {
    with(|p| {
        let server = p.server.as_ref()?;
        match protocol {
            Protocol::Hls => Some(hls_url(server, channel).to_string()),
            Protocol::Rtmp => PublishTarget::rtmp(server, p.rtmp.as_ref()?, channel)
                .ok()
                .map(|target| target.url()),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_need_the_server_and_for_rtmp_its_settings() {
        let channel = ChannelId::parse("c08c2fe3-a42b-4716-b564-eb2c35c7360f").unwrap();
        with(|p| *p = Playback::default());
        assert_eq!(url(channel, Protocol::Hls), None);
        set_server(Url::parse("http://restreamer.example:8080").unwrap(), None);
        assert_eq!(
            url(channel, Protocol::Hls).as_deref(),
            Some("http://restreamer.example:8080/memfs/c08c2fe3-a42b-4716-b564-eb2c35c7360f.m3u8")
        );
        assert_eq!(url(channel, Protocol::Rtmp), None);
        assert_eq!(Protocol::parse("rtmp"), Protocol::Rtmp);
        assert_eq!(Protocol::parse("anything"), Protocol::Hls);
    }
}
