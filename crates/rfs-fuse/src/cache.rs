use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

struct CacheEntry<V> {
    value: Arc<V>,
    expires_at: Instant,
}

struct Shared<V> {
    map: HashMap<String, CacheEntry<V>>,
    expirations: VecDeque<(Instant, String)>,
    shutdown: bool,
}

struct Inner<V> {
    shared: Mutex<Shared<V>>,
    cvar: Condvar,
}

pub struct TtlCache<V> {
    ttl: Duration,
    inner: Arc<Inner<V>>,
    cleaner: Option<JoinHandle<()>>,
}

impl<V: Send + Sync + 'static> TtlCache<V> {
    pub fn new(ttl: Duration) -> Self {
        let inner = Arc::new(Inner {
            shared: Mutex::new(Shared {
                map: HashMap::new(),
                expirations: VecDeque::new(),
                shutdown: false,
            }),
            cvar: Condvar::new(),
        });
        let worker = Arc::clone(&inner);
        let cleaner = thread::spawn(move || clean(&worker));

        Self {
            ttl,
            inner,
            cleaner: Some(cleaner),
        }
    }

    pub fn get(&self, key: &str) -> Option<Arc<V>> {
        let shared = self.inner.shared.lock().unwrap();
        shared
            .map
            .get(key)
            .filter(|entry| entry.expires_at > Instant::now())
            .map(|entry| Arc::clone(&entry.value))
    }

    pub fn set(&self, key: &str, value: V) {
        if self.ttl.is_zero() {
            return;
        }
        let mut shared = self.inner.shared.lock().unwrap();
        let was_empty = shared.expirations.is_empty();
        let expires_at = Instant::now() + self.ttl;
        let entry = CacheEntry {
            value: Arc::new(value),
            expires_at,
        };
        shared.map.insert(key.to_string(), entry);
        shared.expirations.push_back((expires_at, key.to_string()));
        if was_empty {
            self.inner.cvar.notify_one();
        }
    }

    pub fn invalidate_tree(&self, path: &str) {
        let under = format!("{path}/");
        let mut shared = self.inner.shared.lock().unwrap();
        shared
            .map
            .retain(|key, _| key != path && !key.starts_with(&under));
    }

    pub fn invalidate(&self, key: &str) {
        self.inner.shared.lock().unwrap().map.remove(key);
    }
}

fn clean<V>(inner: &Inner<V>) {
    let mut shared = inner.shared.lock().unwrap();
    while !shared.shutdown {
        let Some(expires_at) = shared.expirations.front().map(|(exp, _)| *exp) else {
            shared = inner.cvar.wait(shared).unwrap();
            continue;
        };
        let now = Instant::now();
        if expires_at > now {
            shared = inner.cvar.wait_timeout(shared, expires_at - now).unwrap().0;
            continue;
        }
        if let Some((_, key)) = shared.expirations.pop_front() {
            if shared.map.get(&key).is_some_and(|e| e.expires_at <= now) {
                shared.map.remove(&key);
            }
        }
    }
}

impl<V> Drop for TtlCache<V> {
    fn drop(&mut self) {
        {
            let mut shared = self.inner.shared.lock().unwrap();
            shared.shutdown = true;
            self.inner.cvar.notify_all();
        }
        if let Some(handle) = self.cleaner.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_expires_and_is_removed() {
        let cache = TtlCache::new(Duration::from_millis(50));
        cache.set("a", 1);
        assert_eq!(cache.get("a").as_deref(), Some(&1));
        thread::sleep(Duration::from_millis(200));
        assert!(cache.get("a").is_none());
        assert!(cache.inner.shared.lock().unwrap().map.is_empty());
    }

    #[test]
    fn invalidate_tree_keeps_siblings() {
        let cache = TtlCache::new(Duration::from_secs(60));
        for key in ["a", "a/b", "ab"] {
            cache.set(key, 1);
        }
        cache.invalidate_tree("a");
        assert!(cache.get("a").is_none());
        assert!(cache.get("a/b").is_none());
        assert!(cache.get("ab").is_some());
    }

    #[test]
    fn zero_ttl_disables_cache() {
        let cache = TtlCache::new(Duration::ZERO);
        cache.set("a", 1);
        assert!(cache.get("a").is_none());
    }
}