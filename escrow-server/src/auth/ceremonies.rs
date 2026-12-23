//! Passkey prompts, and visits to an identity provider, that are waiting for an answer.
//!
//! They live in memory: each is good for one try within a few minutes, and losing them in a
//! restart costs somebody a second click.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use human_errors::Error;

use crate::crypto;

const LIFETIME: Duration = Duration::from_secs(5 * 60);

/// Enough for any real crowd, while a flood of prompts can't use up the server's memory.
const CAPACITY: usize = 100_000;

/// One kind of prompt. Anybody can ask to sign in, so those are kept apart from the kinds that
/// need a setup token or an account, and a flood of them can't push the others out.
pub struct Ceremonies<T> {
    waiting: Mutex<Waiting<T>>,
    lifetime: Duration,
}

struct Waiting<T> {
    by_id: HashMap<String, (Instant, T)>,
    /// Oldest first, including any that have been claimed since.
    order: VecDeque<(Instant, String)>,
}

impl<T> Default for Ceremonies<T> {
    fn default() -> Self {
        Self::lasting(LIFETIME)
    }
}

impl<T> Ceremonies<T> {
    pub fn lasting(lifetime: Duration) -> Self {
        Self {
            waiting: Mutex::new(Waiting {
                by_id: HashMap::new(),
                order: VecDeque::new(),
            }),
            lifetime,
        }
    }

    /// Keeps a ceremony, and returns the id that claims it.
    pub fn begin(&self, ceremony: T) -> Result<String, Error> {
        let id = URL_SAFE_NO_PAD.encode(crypto::random::<24>()?);
        let now = Instant::now();
        let mut waiting = self.lock();
        waiting.make_room(CAPACITY - 1, self.lifetime);
        waiting.order.push_back((now, id.clone()));
        waiting.by_id.insert(id.clone(), (now, ceremony));
        Ok(id)
    }

    /// Takes a ceremony, so that it can't be answered twice.
    pub fn claim(&self, id: &str) -> Option<T> {
        let (started, ceremony) = self.lock().by_id.remove(id)?;
        (started.elapsed() < self.lifetime).then_some(ceremony)
    }

    pub fn prune(&self) {
        self.lock().make_room(CAPACITY, self.lifetime);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Waiting<T>> {
        self.waiting.lock().unwrap_or_else(|err| err.into_inner())
    }
}

impl<T> Waiting<T> {
    /// Drops what has expired, and then the oldest until no more than `most` are left.
    fn make_room(&mut self, most: usize, lifetime: Duration) {
        while let Some((started, id)) = self.order.front()
            && (self.order.len() > most || started.elapsed() >= lifetime)
        {
            self.by_id.remove(id);
            self.order.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_is_claimed_once_and_the_oldest_makes_way() {
        let ceremonies = Ceremonies::default();
        let first = ceremonies.begin(1).unwrap();
        let second = ceremonies.begin(2).unwrap();
        ceremonies.lock().make_room(1, LIFETIME);
        assert_eq!(ceremonies.claim(&first), None);
        assert_eq!(ceremonies.claim(&second), Some(2));
        assert_eq!(ceremonies.claim(&second), None);
    }
}
