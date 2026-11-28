//! The network thread: owns the [`restreamer::Client`] so no HTTP call ever
//! runs on OBS's UI thread. Requests go in over a channel; every reply goes
//! to the sink, which forwards it to the UI thread.

use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use restreamer::{Channel, ChannelId, Client, Command, ProcessId, PublishTarget, channels};

use crate::settings::Connection;

/// Per-request timeout. Bounds how long shutdown can wait for the thread.
const TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Debug)]
pub enum Request {
    /// Use this server from now on; `None` disconnects.
    Connect(Option<Connection>),
    /// Fetch all channels.
    Refresh,
    /// Send `command` to each process in order, then refresh.
    Command(Command, Vec<ProcessId>),
    /// Work out the RTMP target for a channel.
    Target(ChannelId),
    /// Log in to a server without switching to it.
    Test(Connection),
}

#[derive(Debug)]
pub enum Reply {
    Channels(restreamer::Result<Vec<Channel>>),
    Commanded(Command, Vec<(ProcessId, restreamer::Result<()>)>),
    Target(ChannelId, restreamer::Result<PublishTarget>),
    Tested(restreamer::Result<String>),
    /// The server URL and its RTMP settings, fetched after connecting.
    Server(url::Url, restreamer::Result<restreamer::RtmpConfig>),
    /// A request needed a server, but none is configured.
    NotConnected,
}

/// Handle to the network thread. Dropping it stops the thread and waits
/// for an in-flight request to finish (at most a few times [`TIMEOUT`]).
pub struct Worker {
    requests: Option<Sender<Request>>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub fn spawn(sink: impl Fn(Reply) + Send + 'static) -> std::io::Result<Self> {
        let (requests, inbox) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("obs-restreamer".into())
            .spawn(move || run(&inbox, &sink))?;
        Ok(Self {
            requests: Some(requests),
            thread: Some(thread),
        })
    }

    pub fn send(&self, request: Request) {
        if let Some(requests) = &self.requests
            && requests.send(request).is_err()
        {
            log::error!("[restreamer] network thread is gone");
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // Closing the channel ends the loop after the current request.
        self.requests = None;
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            log::error!("[restreamer] network thread panicked");
        }
    }
}

fn run(inbox: &Receiver<Request>, sink: &dyn Fn(Reply)) {
    let mut client: Option<Client> = None;
    while let Ok(request) = inbox.recv() {
        match (request, client.as_mut()) {
            (Request::Connect(connection), _) => {
                client = None;
                match connection.map(|c| connect(&c)) {
                    Some(Ok(mut connected)) => {
                        sink(Reply::Channels(fetch(&mut connected)));
                        let rtmp = connected.rtmp_config();
                        sink(Reply::Server(connected.base_url().clone(), rtmp));
                        client = Some(connected);
                    }
                    Some(Err(err)) => sink(Reply::Channels(Err(err))),
                    None => sink(Reply::NotConnected),
                }
            }
            (Request::Test(connection), _) => sink(Reply::Tested(test(&connection))),
            (_, None) => sink(Reply::NotConnected),
            (Request::Refresh, Some(client)) => sink(Reply::Channels(fetch(client))),
            (Request::Command(command, ids), Some(client)) => {
                let results = ids
                    .into_iter()
                    .map(|id| {
                        let result = client.command(&id, command);
                        (id, result)
                    })
                    .collect();
                sink(Reply::Commanded(command, results));
                sink(Reply::Channels(fetch(client)));
            }
            (Request::Target(channel), Some(client)) => {
                let target = client
                    .rtmp_config()
                    .and_then(|rtmp| PublishTarget::rtmp(client.base_url(), &rtmp, channel));
                sink(Reply::Target(channel, target));
            }
        }
    }
}

fn connect(connection: &Connection) -> restreamer::Result<Client> {
    Client::new(&connection.url, connection.credentials.clone(), TIMEOUT)
}

fn fetch(client: &mut Client) -> restreamer::Result<Vec<Channel>> {
    client.processes().map(|processes| channels(&processes))
}

/// Logs in and counts channels; the reply text is shown in the dock.
fn test(connection: &Connection) -> restreamer::Result<String> {
    let mut client = connect(connection)?;
    let about = client.about()?;
    let channels = fetch(&mut client)?;
    Ok(format!(
        "Connected to {} {} as {}: {} channel(s).",
        about.app,
        about.version.number,
        connection.credentials.username,
        channels.len()
    ))
}
