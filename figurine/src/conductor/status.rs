//! Read-only snapshot of the conductor's session and connected players.
use super::{Conductor, band::Membership, playback::Playback};
use std::fmt::Write;

impl Conductor {
    pub(super) fn status(&self) -> String {
        let playback = match self.playback {
            Playback::Stopped => "Stopped",
            Playback::Paused { .. } => "Paused",
            Playback::Running { .. } => "Playing",
        };
        // A scheduled change updates the conductor's target before audio confirms it.
        let target = if self.scheduled_handoff.is_some() {
            " (handoff pending, showing target)"
        } else {
            ""
        };
        let mut text = format!(
            "Song: {}\nPlayback: {playback}{target}\nTempo: {}%\nNetwork: {} ({})\n",
            self.song.name,
            self.song.tempo.percent(),
            self.network,
            self.listener
        );
        writeln!(
            text,
            "Master volume: {}% (limit {}%)",
            self.volume.master.percent(),
            self.volume.limit.percent()
        )
        .unwrap();
        if let Some(owner) = self.owner() {
            writeln!(text, "Song owner: {owner}").unwrap();
        } else {
            writeln!(text, "Songs: unrestricted").unwrap();
        }
        if let Some(next) = &self.next_song {
            writeln!(text, "Queued: {} ({})", next.song.name, next.schedule).unwrap();
        }
        writeln!(
            text,
            "\n{:<3} {:<18} {:<10} {:<16} Volume  State",
            "ID", "Player", "Role", "Address"
        )
        .unwrap();
        for player in &self.band.players {
            let local = player.id == protocol::LOCAL_PLAYER_ID;
            let role = if player.id == self.announcement.state.leader {
                "Conductor"
            } else {
                "Bandmate"
            };
            let address = if local {
                "local".to_owned()
            } else {
                player
                    .peer_ip()
                    .map_or_else(|| "-".into(), |ip| ip.to_string())
            };
            let state = match player.membership {
                _ if player.leave_requested => "Leaving",
                Membership::Leaving => "Leaving",
                Membership::Waiting => "Waiting",
                Membership::Playing if !self.playback.is_running() => "Ready",
                Membership::Playing if self.band.active_ids.contains(&player.id) => "Playing",
                Membership::Playing => "Joining",
            };
            writeln!(
                text,
                "{:<3} {:<18} {role:<10} {address:<16} {:>3}%    {state}",
                player.id,
                player.name.to_string(),
                player.level.percent()
            )
            .unwrap();
        }
        text.pop();
        text
    }
}

impl Conductor {
    pub(super) fn versions(&mut self, all: bool) -> String {
        let mut text = String::new();
        for player in &mut self.band.players {
            let report = if player.id == protocol::LOCAL_PLAYER_ID {
                crate::installation::report()
            } else if !all {
                continue;
            } else {
                match player.version() {
                    Ok(report) => report,
                    Err(error) => {
                        writeln!(text, "{} ({}): {error}", player.name, player.id).unwrap();
                        continue;
                    }
                }
            };
            let date = |value: Option<String>| value.unwrap_or_else(|| "unknown".into());
            writeln!(
                text,
                "{} (ID {}) · {}",
                player.name, player.id, report.hardware
            )
            .unwrap();
            writeln!(
                text,
                "  Software {} · activated {}",
                report.software,
                date(report.software_updated)
            )
            .unwrap();
            writeln!(
                text,
                "  Content  {} · activated {}",
                report.content,
                date(report.content_updated)
            )
            .unwrap();
            writeln!(
                text,
                "  Playback protocol {} · updater {}",
                report.protocol,
                report.updater.as_deref().unwrap_or("unmanaged")
            )
            .unwrap();
            if let Some(version) = report.pending_software {
                writeln!(text, "  Pending software {version}").unwrap();
            }
            if let Some(version) = report.pending_content {
                writeln!(text, "  Pending content {version}").unwrap();
            }
            if let Some(check) = report.last_check {
                writeln!(text, "  Last update check {check}").unwrap();
            }
            if report.attention {
                writeln!(text, "  Update needs attention").unwrap();
            }
        }
        text.trim_end().into()
    }
}
