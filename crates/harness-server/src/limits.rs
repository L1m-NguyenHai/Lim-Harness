//! Sign-in rate limits, in memory: failures in a fixed window, per name and per address.
use std::{
    collections::HashMap,
    net::IpAddr,
    sync::Mutex,
    time::{Duration, Instant},
};

const WINDOW: Duration = Duration::from_secs(15 * 60);
pub const PER_NAME: u32 = 10;
pub const PER_ADDRESS: u32 = 30;
/// Old entries are dropped once there are this many.
const PRUNE_AT: usize = 10_000;

#[derive(Default)]
pub struct Limits(Mutex<HashMap<String, (u32, Instant)>>);

/// The keys one attempt counts against.
pub struct Attempt(Vec<(String, u32)>);

impl Attempt {
    pub fn at(address: IpAddr) -> Self {
        Self(vec![(address_key(address), PER_ADDRESS)])
    }
    pub fn name(mut self, name: &str) -> Self {
        // Names are stored hashed: what is typed as a name may be anything.
        self.0.push((format!("name:{}", crate::accounts::hash(name)), PER_NAME));
        self
    }
}

/// One IPv6 customer has a whole /64, so that is what counts as one address.
fn address_key(address: IpAddr) -> String {
    match address.to_canonical() {
        IpAddr::V4(ip) => format!("ip:{ip}"),
        IpAddr::V6(ip) => format!("ip:{:x?}", &ip.segments()[..4]),
    }
}

impl Limits {
    /// Counts the attempt before the password is checked, so parallel guesses cannot slip past.
    /// Err: seconds to wait.
    pub fn take(&self, attempt: &Attempt) -> Result<(), u64> {
        let mut seen = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        if seen.len() > PRUNE_AT {
            seen.retain(|_, (_, start)| now.duration_since(*start) < WINDOW);
        }
        let mut wait = 0;
        for (key, limit) in &attempt.0 {
            if let Some((count, start)) = seen.get(key) {
                let age = now.duration_since(*start);
                if age < WINDOW && count >= limit {
                    wait = wait.max((WINDOW - age).as_secs() + 1);
                }
            }
        }
        if wait > 0 {
            return Err(wait);
        }
        for (key, _) in &attempt.0 {
            let entry = seen.entry(key.clone()).or_insert((0, now));
            if now.duration_since(entry.1) >= WINDOW {
                *entry = (0, now);
            }
            entry.0 += 1;
        }
        Ok(())
    }

    /// The attempt was right: it does not count. Earlier failures stay, so a person who knows one
    /// password cannot use it to reset the count of an address.
    pub fn refund(&self, attempt: &Attempt) {
        let mut seen = self.0.lock().unwrap_or_else(|e| e.into_inner());
        for (key, _) in &attempt.0 {
            if let Some(entry) = seen.get_mut(key) {
                entry.0 = entry.0.saturating_sub(1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_addresses_are_limited_apart() {
        let limits = Limits::default();
        let from = |a: &str, name: &str| Attempt::at(a.parse().unwrap()).name(name);
        for _ in 0..PER_NAME {
            limits.take(&from("10.0.0.1", "lan")).unwrap();
        }
        assert!(limits.take(&from("10.0.0.2", "lan")).unwrap_err() > 800, "the name is full from anywhere");
        for n in 0..PER_ADDRESS - PER_NAME {
            limits.take(&from("10.0.0.1", &format!("p{n}"))).unwrap();
        }
        assert!(limits.take(&from("10.0.0.1", "other")).is_err(), "the address is full for any name");
        assert!(limits.take(&from("::ffff:10.0.0.1", "other")).is_err(), "same address, written as IPv6");
        let right = from("10.0.0.3", "minh");
        for _ in 0..100 {
            limits.take(&right).unwrap();
            limits.refund(&right);
        }
    }
}
