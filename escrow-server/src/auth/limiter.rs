//! Slows down anyone making too many requests.
//!
//! Addresses share a fixed table, so a flood of them can't use up memory. Two that land in the
//! same slot share an allowance, which only makes the limit stricter.

use std::hash::{BuildHasher, RandomState};
use std::net::{IpAddr, Ipv6Addr};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const SLOTS: usize = 1 << 14;

pub struct Limiter {
    /// When each slot will have used up nothing.
    slots: Mutex<Box<[Option<Instant>]>>,
    hasher: RandomState,
    /// How long one request takes to be forgotten.
    interval: Duration,
    burst: u32,
}

impl Limiter {
    /// Allows `burst` requests at once, and one more every `interval`.
    pub fn new(burst: u32, interval: Duration) -> Self {
        Self {
            slots: Mutex::new(vec![None; SLOTS].into()),
            hasher: RandomState::new(),
            interval,
            burst,
        }
    }

    /// Counts a request. If it is one too many, says how long to wait.
    pub fn check(&self, address: IpAddr) -> Result<(), Duration> {
        self.check_at(address, Instant::now())
    }

    fn check_at(&self, address: IpAddr, now: Instant) -> Result<(), Duration> {
        let mut slots = self.slots.lock().unwrap_or_else(|err| err.into_inner());
        let mut counted = [None; 2];
        for (count, (network, share)) in counted.iter_mut().zip(networks(address)) {
            let slot = self.hasher.hash_one((network, share)) as usize % SLOTS;
            let interval = self.interval / share;
            let idle_at = slots[slot].map_or(now, |at| at.max(now)) + interval;
            let over = (idle_at - now).saturating_sub(interval * (self.burst * share));
            if !over.is_zero() {
                return Err(over);
            }
            *count = Some((slot, idle_at));
        }
        for (slot, idle_at) in counted.into_iter().flatten() {
            slots[slot] = Some(idle_at);
        }
        Ok(())
    }
}

/// How many times the usual allowance a whole IPv6 site gets.
const SITE_SHARE: u32 = 16;

/// The networks an address counts against, and how many times the usual allowance each gets.
///
/// One household or office is usually given a whole IPv6 /64, so that counts as one address. But
/// a /48 is easy to come by and has 65,536 of them, so that is limited too.
fn networks(address: IpAddr) -> impl Iterator<Item = (IpAddr, u32)> {
    let (first, second) = match address.to_canonical() {
        IpAddr::V6(v6) => {
            let [a, b, c, d, ..] = v6.segments();
            let network = |d| Ipv6Addr::new(a, b, c, d, 0, 0, 0, 0).into();
            ((network(d), 1), Some((network(0), SITE_SHARE)))
        }
        v4 => ((v4, 1), None),
    };
    std::iter::once(first).chain(second)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_burst_is_allowed_and_then_a_steady_trickle() {
        let limiter = Limiter::new(3, Duration::from_secs(10));
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        let slot = |address: IpAddr| limiter.hasher.hash_one((address, 1u32)) as usize % SLOTS;
        let a: IpAddr = [192, 0, 2, 1].into();
        let b = (2..=255)
            .map(|n| IpAddr::from([192, 0, 2, n]))
            .find(|b| slot(*b) != slot(a))
            .unwrap();

        for _ in 0..3 {
            assert!(limiter.check_at(a, start).is_ok());
        }
        assert_eq!(limiter.check_at(a, start), Err(Duration::from_secs(10)));
        assert!(limiter.check_at(b, start).is_ok());
        assert!(limiter.check_at(a, at(9)).is_err());
        assert!(limiter.check_at(a, at(10)).is_ok());
        assert!(limiter.check_at(a, at(10)).is_err());
    }

    #[test]
    fn an_ipv6_network_counts_as_one_address() {
        let net = |s: &str| networks(s.parse().unwrap()).next();
        assert_eq!(net("2001:db8::1"), net("2001:db8::ffff:1"));
        assert_ne!(net("2001:db8::1"), net("2001:db8:0:1::1"));
        assert_eq!(net("::ffff:192.0.2.1"), net("192.0.2.1"));
    }

    #[test]
    fn a_whole_ipv6_site_has_a_limit_too() {
        let limiter = Limiter::new(2, Duration::from_secs(16));
        let now = Instant::now();
        let allowed = (0..1000)
            .filter(|n| {
                let address = Ipv6Addr::new(0x2001, 0xdb8, 0, *n, 0, 0, 0, 1);
                limiter.check_at(address.into(), now).is_ok()
            })
            .count();
        assert!((30..=32).contains(&allowed), "{allowed}");
    }
}
