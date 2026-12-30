use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PresenceKind {
    #[default]
    Offline,
    Connecting,
    Cloud,
    Away,
    Reroute,
    Busy,
    Dnd,
    Online,
    Call,
}

impl PresenceKind {
    pub fn as_i32(self) -> i32 {
        match self {
            PresenceKind::Offline => STATUS_OFFLINE,
            PresenceKind::Connecting => STATUS_CONNECTING,
            PresenceKind::Cloud => STATUS_CLOUD,
            PresenceKind::Away => STATUS_AWAY,
            PresenceKind::Reroute => STATUS_REROUTE,
            PresenceKind::Busy => STATUS_BUSY,
            PresenceKind::Dnd => STATUS_DND,
            PresenceKind::Online => STATUS_ONLINE,
            PresenceKind::Call => STATUS_CALL,
        }
    }

    pub fn from_raw(status: i32, in_call: bool) -> Self {
        if in_call || status == STATUS_CALL {
            return PresenceKind::Call;
        }
        match status {
            STATUS_ONLINE => PresenceKind::Online,
            STATUS_DND => PresenceKind::Dnd,
            STATUS_BUSY => PresenceKind::Busy,
            STATUS_AWAY => PresenceKind::Away,
            STATUS_REROUTE => PresenceKind::Reroute,
            STATUS_CLOUD => PresenceKind::Cloud,
            STATUS_CONNECTING => PresenceKind::Connecting,
            _ => PresenceKind::Offline,
        }
    }

    pub fn label_ru(self) -> &'static str {
        match self {
            PresenceKind::Call => "в звонке",
            PresenceKind::Online => "в сети",
            PresenceKind::Dnd => "не беспокоить",
            PresenceKind::Busy => "занят",
            PresenceKind::Away => "отошёл",
            PresenceKind::Reroute => "переадресация",
            PresenceKind::Cloud => "облако",
            PresenceKind::Connecting => "подключение…",
            PresenceKind::Offline => "не в сети",
        }
    }

    pub fn is_online_dot(self) -> bool {
        !matches!(self, PresenceKind::Offline | PresenceKind::Connecting)
    }
}

pub const STATUS_CLOUD: i32 = -2;
pub const STATUS_CONNECTING: i32 = -1;
pub const STATUS_OFFLINE: i32 = 0;
pub const STATUS_ONLINE: i32 = 1;
pub const STATUS_CALL: i32 = 2;
pub const STATUS_DND: i32 = 3;
pub const STATUS_AWAY: i32 = 4;
pub const STATUS_REROUTE: i32 = 5;
pub const STATUS_BUSY: i32 = 6;

pub const SELECTABLE_OWN_STATUSES: &[(PresenceKind, &str)] = &[
    (PresenceKind::Online, "В сети"),
    (PresenceKind::Away, "Отошёл"),
    (PresenceKind::Dnd, "Не беспокоить"),
    (PresenceKind::Busy, "Занят"),
];

/// Tracks active XMPP presence resources per agent ID.
#[derive(Default, Clone)]
pub struct PresenceTracker {
    /// agent_id -> (resource -> (status, in_call))
    by_agent: HashMap<String, HashMap<String, (i32, bool)>>,
}

impl PresenceTracker {
    pub fn update(&mut self, agent_id: &str, resource: &str, status: i32, in_call: bool) {
        let id = agent_id.trim();
        if id.is_empty() {
            return;
        }
        let res_key = resource.trim().to_string();
        if status == STATUS_OFFLINE {
            if let Some(resources) = self.by_agent.get_mut(id) {
                resources.remove(&res_key);
                if resources.is_empty() {
                    self.by_agent.remove(id);
                }
            }
            return;
        }
        self.by_agent
            .entry(id.to_string())
            .or_default()
            .insert(res_key, (status, in_call));
    }

    pub fn effective_status(&self, agent_id: &str) -> PresenceKind {
        let Some(resources) = self.by_agent.get(agent_id) else {
            return PresenceKind::Offline;
        };
        let mut best: Option<(PresenceKind, u8)> = None;
        for &(status, in_call) in resources.values() {
            let kind = PresenceKind::from_raw(status, in_call);
            let prio = status_priority(kind);
            if best.map(|(_, bp)| prio > bp).unwrap_or(true) {
                best = Some((kind, prio));
            }
        }
        best.map(|(k, _)| k).unwrap_or(PresenceKind::Offline)
    }

    /// Returns true if any active (non-offline) resource belongs to a mobile client.
    pub fn has_mobile_resource(&self, agent_id: &str) -> bool {
        let Some(resources) = self.by_agent.get(agent_id) else {
            return false;
        };
        resources.keys().any(|r| is_mobile_resource_name(r))
    }

    pub fn clear(&mut self) {
        self.by_agent.clear();
    }
}

pub fn is_mobile_resource_name(resource: &str) -> bool {
    let lower = resource.to_ascii_lowercase();
    lower.contains("mobile")
        || lower.contains("android")
        || lower.contains("ios")
        || lower.contains("iphone")
        || lower.contains("ipad")
}

fn status_priority(kind: PresenceKind) -> u8 {
    match kind {
        PresenceKind::Call => 100,
        PresenceKind::Online => 90,
        PresenceKind::Dnd => 80,
        PresenceKind::Busy => 70,
        PresenceKind::Away => 60,
        PresenceKind::Reroute => 50,
        PresenceKind::Cloud => 40,
        PresenceKind::Connecting => 20,
        PresenceKind::Offline => 10,
    }
}

pub fn status_label_ru(status: i32, in_call: bool) -> &'static str {
    PresenceKind::from_raw(status, in_call).label_ru()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presence_priority_and_mobile_detection() {
        let mut t = PresenceTracker::default();
        assert_eq!(t.effective_status("u1"), PresenceKind::Offline);
        assert!(!t.has_mobile_resource("u1"));

        t.update("u1", "desktop-win", STATUS_AWAY, false);
        assert_eq!(t.effective_status("u1"), PresenceKind::Away);
        assert!(!t.has_mobile_resource("u1"));

        t.update("u1", "android-app-42", STATUS_ONLINE, false);
        assert_eq!(t.effective_status("u1"), PresenceKind::Online);
        assert!(t.has_mobile_resource("u1"));

        t.update("u1", "desktop-win", STATUS_ONLINE, true);
        assert_eq!(t.effective_status("u1"), PresenceKind::Call);

        t.update("u1", "android-app-42", STATUS_OFFLINE, false);
        assert!(!t.has_mobile_resource("u1"));

        t.update("u1", "desktop-win", STATUS_OFFLINE, false);
        assert_eq!(t.effective_status("u1"), PresenceKind::Offline);
    }
}
