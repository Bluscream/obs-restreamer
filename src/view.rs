//! What the dock's table shows, computed without Qt so it can be tested.

use std::collections::BTreeSet;

use restreamer::{Channel, ChannelId, ExecState, Order, ProcessId, ProcessStatus};

/// What a table row stands for, so buttons know what to act on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Channel(ChannelId),
    Egress(ProcessId),
}

/// One table row: the target and the text of each column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub target: Target,
    pub cells: [String; COLUMNS.len()],
}

pub const COLUMNS: [&str; 4] = ["Name", "State", "Details", "With OBS"];

/// Longest process log line shown in the table.
const MAX_LOGLINE: usize = 120;

/// One row per channel, followed by its egresses (indented).
pub fn rows(
    channels: &[Channel],
    auto: &BTreeSet<String>,
    alerts: &BTreeSet<ProcessId>,
) -> Vec<Row> {
    let mut rows = Vec::new();
    for channel in channels {
        rows.push(Row {
            target: Target::Channel(channel.id),
            cells: [
                channel.name.clone(),
                state(&channel.ingest, false),
                details(&channel.ingest),
                String::new(),
            ],
        });
        for egress in &channel.egresses {
            let id = &egress.status.id;
            rows.push(Row {
                target: Target::Egress(id.clone()),
                cells: [
                    format!("    ↳ {} ({})", egress.name, egress.service),
                    state(&egress.status, alerts.contains(id)),
                    details(&egress.status),
                    if auto.contains(id.as_str()) {
                        "start/stop".to_owned()
                    } else {
                        String::new()
                    },
                ],
            });
        }
    }
    rows
}

fn state(status: &ProcessStatus, alert: bool) -> String {
    match (status.order, status.exec) {
        _ if alert => "⚠ FAILED".to_owned(),
        (Order::Stop, ExecState::Finished | ExecState::Killed) => "stopped".to_owned(),
        // The ingest waits for OBS: Core retries the failed input every few seconds.
        (Order::Start, ExecState::Failed) => "failed (retrying)".to_owned(),
        (_, exec) => exec.to_string(),
    }
}

fn details(status: &ProcessStatus) -> String {
    if status.exec == ExecState::Running {
        return format!(
            "{:.0} kbit/s · {:.1} fps · {} dropped",
            status.bitrate_kbit, status.fps, status.dropped_frames
        );
    }
    if status.exec == ExecState::Failed {
        let line = status.last_logline.trim();
        return match line.char_indices().nth(MAX_LOGLINE) {
            Some((cut, _)) => format!("{}…", &line[..cut]),
            None => line.to_owned(),
        };
    }
    String::new()
}

/// Egress processes the automation starts and stops with OBS's stream.
pub fn automated(auto: &BTreeSet<String>) -> Vec<ProcessId> {
    auto.iter().map(ProcessId::new).collect()
}

/// Seconds an alerted egress must run before its alert clears: Core
/// reports a failing egress as "running" for a moment on every retry.
const RECOVERED_AFTER_S: i64 = 15;

/// Whether an alerted egress is fine again: stopped on purpose, or running
/// for longer than one retry.
pub fn recovered(status: &ProcessStatus) -> bool {
    status.order != Order::Start
        || (status.exec == ExecState::Running && status.runtime_seconds >= RECOVERED_AFTER_S)
}

/// Splits egresses waiting to be started with OBS's stream into those
/// whose channel is now receiving OBS (its ingest runs) and those that no
/// longer exist. An egress started before its input is up fails at once.
pub fn ready_to_start(
    channels: &[Channel],
    pending: &BTreeSet<ProcessId>,
) -> (Vec<ProcessId>, Vec<ProcessId>) {
    let mut ready = Vec::new();
    let mut gone = Vec::new();
    for id in pending {
        let owner = channels
            .iter()
            .find(|channel| channel.egresses.iter().any(|e| e.status.id == *id));
        match owner {
            Some(channel) if channel.ingest.exec == ExecState::Running => ready.push(id.clone()),
            Some(_) => {}
            None => gone.push(id.clone()),
        }
    }
    (ready, gone)
}

/// The processes a start/stop/restart button acts on for `target`: a
/// channel's ingest and snapshot (as the Restreamer UI switches them
/// together), or one egress.
pub fn processes(channels: &[Channel], target: &Target) -> Vec<ProcessId> {
    match target {
        Target::Channel(id) => channels
            .iter()
            .find(|channel| channel.id == *id)
            .map(Channel::ingest_processes)
            .unwrap_or_default(),
        Target::Egress(id) => vec![id.clone()],
    }
}

#[cfg(test)]
mod tests {
    use restreamer::{Process, channels};
    use serde_json::json;

    use super::*;

    const CHANNEL: &str = "c08c2fe3-a42b-4716-b564-eb2c35c7360f";
    const EGRESS: &str = "restreamer-ui:egress:rtmp:11111111-2222-4333-8444-555555555555";

    fn sample() -> Vec<Channel> {
        let processes: Vec<Process> = serde_json::from_value(json!([
            {
                "id": format!("restreamer-ui:ingest:{CHANNEL}"),
                "state": {"order": "start", "exec": "running",
                          "progress": {"bitrate_kbit": 6000.4, "fps": 59.94, "drop": 2}},
                "metadata": {"restreamer-ui": {"meta": {"name": "OBS"}}}
            },
            {"id": format!("restreamer-ui:ingest:{CHANNEL}_snapshot"), "state": {}},
            {
                "id": EGRESS, "reference": CHANNEL,
                "state": {"order": "start", "exec": "failed", "last_logline": "x".repeat(200)},
                "metadata": {"restreamer-ui": {"name": "Backup"}}
            }
        ]))
        .unwrap();
        channels(&processes)
    }

    #[test]
    fn rows_list_channels_then_their_egresses() {
        let auto = BTreeSet::from([EGRESS.to_owned()]);
        let alerts = BTreeSet::from([ProcessId::new(EGRESS)]);
        let rows = rows(&sample(), &auto, &alerts);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].cells[0], "OBS");
        assert_eq!(rows[0].cells[1], "running");
        assert_eq!(rows[0].cells[2], "6000 kbit/s · 59.9 fps · 2 dropped");
        assert_eq!(rows[1].target, Target::Egress(ProcessId::new(EGRESS)));
        assert_eq!(rows[1].cells[0], "    ↳ Backup (rtmp)");
        assert_eq!(rows[1].cells[1], "⚠ FAILED");
        assert_eq!(rows[1].cells[2].chars().count(), MAX_LOGLINE + 1);
        assert_eq!(rows[1].cells[3], "start/stop");
    }

    #[test]
    fn failing_without_alert_reads_as_retrying() {
        let rows = rows(&sample(), &BTreeSet::new(), &BTreeSet::new());
        assert_eq!(rows[1].cells[1], "failed (retrying)");
        assert_eq!(rows[1].cells[3], "");
    }

    #[test]
    fn automation_waits_for_the_ingest() {
        let mut channels = sample();
        let pending = BTreeSet::from([
            ProcessId::new(EGRESS),
            ProcessId::new("restreamer-ui:egress:rtmp:99999999-2222-4333-8444-555555555555"),
        ]);
        let (ready, gone) = ready_to_start(&channels, &pending);
        assert_eq!(ready, [ProcessId::new(EGRESS)]);
        assert_eq!(gone.len(), 1, "deleted egresses are dropped");
        channels[0].ingest.exec = ExecState::Failed;
        let (ready, gone) = ready_to_start(&channels, &pending);
        assert!(
            ready.is_empty(),
            "OBS is not publishing into the channel yet"
        );
        assert_eq!(gone.len(), 1);
    }

    #[test]
    fn alerts_survive_retries() {
        let mut status = sample()[0].egresses[0].status.clone();
        assert!(!recovered(&status), "failing");
        status.exec = ExecState::Running;
        status.runtime_seconds = 1;
        assert!(!recovered(&status), "a retry that has not proven itself");
        status.runtime_seconds = RECOVERED_AFTER_S;
        assert!(recovered(&status));
        status.exec = ExecState::Failed;
        status.order = Order::Stop;
        assert!(recovered(&status), "stopped on purpose");
    }

    #[test]
    fn channel_buttons_act_on_ingest_and_snapshot() {
        let channels = sample();
        let channel = ChannelId::parse(CHANNEL).unwrap();
        let ids = processes(&channels, &Target::Channel(channel));
        assert_eq!(
            ids,
            [ProcessId::ingest(channel), ProcessId::snapshot(channel)]
        );
        let egress = Target::Egress(ProcessId::new(EGRESS));
        assert_eq!(processes(&channels, &egress), [ProcessId::new(EGRESS)]);
    }
}
