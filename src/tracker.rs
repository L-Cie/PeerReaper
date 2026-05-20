use std::collections::{HashMap, HashSet};

pub struct SlowPeerTracker {
    previously_seen: HashSet<String>,
}

impl SlowPeerTracker {
    pub fn new() -> Self {
        Self {
            previously_seen: HashSet::new(),
        }
    }

    pub fn reset(&mut self) {
        self.previously_seen.clear();
    }

    pub fn evaluate(
        &mut self,
        max_dl_per_ip: HashMap<String, u64>,
        threshold_bps: u64,
    ) -> Vec<(String, u64)> {
        let mut to_ban = Vec::new();
        for (ip, max_speed) in &max_dl_per_ip {
            if *max_speed >= threshold_bps {
                continue;
            }
            if self.previously_seen.contains(ip) {
                to_ban.push((ip.clone(), *max_speed));
            }
        }
        self.previously_seen = max_dl_per_ip.into_keys().collect();
        to_ban
    }
}
