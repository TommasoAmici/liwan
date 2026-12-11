use anyhow::Result;
use std::sync::{Arc, Mutex};

use crate::{
    app::SqlitePool,
    utils::hash::{onboarding_token, onboarding_token_matches},
};

/// The onboarding token is either available, being used by an in-flight setup,
/// or gone. Keeping this in one enum lets the claim, `clear()` and the
/// restore-on-failure all happen in one lock scope, with no lock held while the
/// caller's setup runs.
enum State {
    Ready(String),
    InFlight(String),
    Empty,
}

/// Put an in-flight token back on failure or panic, unless `clear()` or a
/// successful setup already moved the state on.
struct RestoreOnDrop<'a> {
    state: &'a Mutex<State>,
}

impl Drop for RestoreOnDrop<'_> {
    fn drop(&mut self) {
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let token = match &*state {
            State::InFlight(token) => Some(token.clone()),
            _ => None,
        };
        if let Some(token) = token {
            *state = State::Ready(token);
        }
    }
}

#[derive(Clone)]
pub struct LiwanOnboarding {
    token: Arc<Mutex<State>>,
}

impl LiwanOnboarding {
    pub fn try_new(pool: &SqlitePool) -> Result<Self> {
        let token = {
            tracing::debug!("Checking if an onboarding token needs to be generated");
            let conn = pool.get()?;
            let onboarded = conn.prepare("select 1 from users limit 1")?.exists([])?;
            (!onboarded).then(onboarding_token)
        };
        let state = token.map(State::Ready).unwrap_or(State::Empty);

        Ok(Self { token: Arc::new(Mutex::new(state)) })
    }

    /// Get the onboarding token, if it exists
    pub fn token(&self) -> Option<String> {
        match &*self.token.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) {
            State::Ready(token) | State::InFlight(token) => Some(token.clone()),
            State::Empty => None,
        }
    }

    /// Clear the onboarding token to prevent it from being used again
    pub fn clear(&self) {
        *self.token.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = State::Empty;
    }

    /// Complete setup once when the supplied token is valid.
    pub fn complete_setup(&self, supplied_token: &str, setup: impl FnOnce() -> Result<()>) -> Result<bool> {
        {
            let mut state = self.token.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let token = match &*state {
                State::Ready(token) if onboarding_token_matches(token, supplied_token) => token.clone(),
                _ => return Ok(false),
            };
            // Claim the setup under the lock: a concurrent caller (or one
            // re-entering from the callback) now sees InFlight, not Ready.
            *state = State::InFlight(token);
        }

        // The caller's closure runs without the lock, so it may call token() or
        // clear() on this instance. The guard restores the token if setup fails
        // or panics; a clear() in the meantime wins because the state is Empty.
        let _restore = RestoreOnDrop { state: &self.token };
        setup()?;

        let mut state = self.token.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if matches!(*state, State::InFlight(_)) {
            *state = State::Empty;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn with_token() -> LiwanOnboarding {
        LiwanOnboarding { token: Arc::new(Mutex::new(State::Ready("token".to_string()))) }
    }

    #[test]
    fn complete_allows_only_one_setup() {
        let onboarding = with_token();
        let setup_count = Arc::new(AtomicUsize::new(0));
        let attempts = (0..2)
            .map(|_| {
                let onboarding = onboarding.clone();
                let setup_count = setup_count.clone();
                std::thread::spawn(move || {
                    onboarding
                        .complete_setup("token", || {
                            setup_count.fetch_add(1, Ordering::Relaxed);
                            Ok(())
                        })
                        .unwrap()
                })
            })
            .map(|attempt| attempt.join().unwrap())
            .collect::<Vec<_>>();

        assert_eq!(attempts.iter().filter(|completed| **completed).count(), 1);
        assert_eq!(setup_count.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn complete_keeps_token_when_setup_fails() {
        let onboarding = with_token();

        assert!(onboarding.complete_setup("token", || anyhow::bail!("failed")).is_err());
        assert_eq!(onboarding.token().as_deref(), Some("token"));
    }

    #[test]
    fn setup_can_reenter_onboarding() {
        let onboarding = with_token();
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = {
            let onboarding = onboarding.clone();
            std::thread::spawn(move || {
                let result = onboarding.complete_setup("token", || {
                    // Re-entering onboarding from the setup callback must not deadlock.
                    let _ = onboarding.token();
                    Ok(())
                });
                let _ = tx.send(result);
            })
        };

        let result = rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("complete_setup deadlocked: setup() called token() while the lock was held");
        assert!(result.expect("setup failed"));
        worker.join().unwrap();
    }

    #[test]
    fn clear_during_setup_is_not_undone_by_failure() {
        let onboarding = with_token();

        let result = onboarding.complete_setup("token", || {
            onboarding.clear();
            anyhow::bail!("failed")
        });

        assert!(result.is_err());
        assert_eq!(onboarding.token(), None);
    }

    #[test]
    fn panic_in_setup_does_not_lose_token() {
        let onboarding = with_token();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = onboarding.complete_setup("token", || panic!("setup panicked"));
        }));

        assert!(result.is_err());
        assert_eq!(onboarding.token().as_deref(), Some("token"));
    }
}
