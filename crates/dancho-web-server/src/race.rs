//! A reply's first model and its backup. The backup is asked only once the
//! first has failed or run out its answer wait, never merely for being slow to
//! start; if the first begins in the meantime it writes the reply and the
//! backup is dropped before it has done anything.

use std::time::Duration;

use tokio::sync::watch;
use tokio::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Runner {
    Primary,
    Backup,
}

#[derive(Debug, Clone, Copy, Default)]
struct Lap {
    /// When the primary sent its opening request.
    asked: Option<Instant>,
    /// The primary ended without beginning, so the backup need not wait.
    out: bool,
    /// The primary has work the backup would repeat at length, so it is not asked.
    forgone: bool,
    winner: Option<Runner>,
}

pub struct Race {
    lap: watch::Sender<Lap>,
}

impl Default for Race {
    fn default() -> Self {
        Self {
            lap: watch::Sender::new(Lap::default()),
        }
    }
}

impl Race {
    /// The primary has sent its opening request.
    pub fn asked(&self) {
        self.lap.send_if_modified(|lap| {
            let first = lap.asked.is_none();
            lap.asked.get_or_insert_with(Instant::now);
            first
        });
    }

    pub fn give_up(&self) {
        self.lap.send_modify(|lap| lap.out = true);
    }

    pub fn forgo(&self) {
        self.lap.send_modify(|lap| lap.forgone = true);
    }

    /// Whether `me` may go on with the reply: the first to ask wins.
    pub fn claim(&self, me: Runner) -> bool {
        self.lap.send_if_modified(|lap| {
            let free = lap.winner.is_none();
            lap.winner.get_or_insert(me);
            free
        });
        self.lap.borrow().winner == Some(me)
    }

    pub fn winner(&self) -> Option<Runner> {
        self.lap.borrow().winner
    }

    /// Resolves once the other runner has begun.
    pub async fn beaten(&self, me: Runner) {
        let mut lap = self.lap.subscribe();
        let _ = lap
            .wait_for(|lap| lap.winner.is_some_and(|w| w != me))
            .await;
    }

    /// Waits until the backup should be asked: the primary has ended without
    /// beginning, by an error or by its answer wait. Silence alone does not
    /// ask it, since the backup begins sooner than a slow primary would. Gives
    /// how long the primary had been silent, or `None` when it began first or
    /// the backup is not to be asked.
    pub async fn start_backup(&self) -> Option<Duration> {
        let mut lap = self.lap.subscribe();
        loop {
            let now = *lap.borrow_and_update();
            if now.winner.is_some() || now.forgone {
                return None;
            }
            if now.out {
                return Some(now.asked.map_or(Duration::ZERO, |asked| asked.elapsed()));
            }
            lap.changed().await.ok()?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AFTER: Duration = Duration::from_millis(60);

    #[tokio::test]
    async fn silence_alone_never_asks_the_backup() {
        let race = Race::default();
        race.asked();
        let backup = race.start_backup();
        tokio::pin!(backup);
        tokio::select! {
            _ = &mut backup => panic!("asked of a primary that had only been slow"),
            () = tokio::time::sleep(AFTER * 2) => {}
        }
        assert!(race.claim(Runner::Primary));
        assert!(backup.await.is_none());
    }

    #[tokio::test]
    async fn a_primary_that_fails_lets_the_backup_go_at_once() {
        let race = Race::default();
        race.asked();
        let backup = race.start_backup();
        tokio::pin!(backup);
        tokio::time::sleep(AFTER).await;
        let started = Instant::now();
        race.give_up();
        assert!(backup.await.is_some());
        assert!(started.elapsed() < AFTER);
    }

    #[tokio::test]
    async fn a_forgone_race_never_asks_the_backup() {
        let race = Race::default();
        race.forgo();
        race.give_up();
        assert!(race.start_backup().await.is_none());
    }

    #[tokio::test]
    async fn the_loser_hears_it_was_beaten() {
        let race = Race::default();
        let beaten = race.beaten(Runner::Primary);
        assert!(race.claim(Runner::Backup));
        tokio::time::timeout(AFTER, beaten).await.unwrap();
    }
}
