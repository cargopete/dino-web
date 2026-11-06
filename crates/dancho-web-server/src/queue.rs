//! Questions sent while a reply is still being written, waiting their turn.
//!
//! The running reply takes plain ones into its answer at its next step; the
//! rest are answered in order once it ends.

use std::collections::HashMap;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use tokio::sync::oneshot;

use crate::db::Message;

#[derive(Default)]
pub struct Queue {
    chats: Mutex<HashMap<String, VecDeque<Waiting>>>,
    next: AtomicU64,
}

struct Waiting {
    ticket: u64,
    /// Text only, for the same model: what a running reply may take in.
    foldable: bool,
    content: String,
    folded: oneshot::Sender<Message>,
}

/// A question the running reply took in, and where to say so once it is saved.
pub struct Taken {
    pub content: String,
    pub folded: oneshot::Sender<Message>,
}

impl Queue {
    /// Puts a question at the back of the chat's line. The receiver hears the
    /// saved question if a running reply takes it in.
    pub fn push(
        &self,
        chat: &str,
        content: String,
        foldable: bool,
    ) -> (u64, oneshot::Receiver<Message>) {
        let ticket = self.next.fetch_add(1, Ordering::Relaxed);
        let (folded, rx) = oneshot::channel();
        self.chats
            .lock()
            .expect("queue")
            .entry(chat.to_owned())
            .or_default()
            .push_back(Waiting {
                ticket,
                foldable,
                content,
                folded,
            });
        (ticket, rx)
    }

    pub fn is_first(&self, chat: &str, ticket: u64) -> bool {
        self.chats
            .lock()
            .expect("queue")
            .get(chat)
            .and_then(VecDeque::front)
            .is_some_and(|w| w.ticket == ticket)
    }

    /// Takes the question out of the line; false if a reply took it in first.
    pub fn leave(&self, chat: &str, ticket: u64) -> bool {
        let mut chats = self.chats.lock().expect("queue");
        let Some(line) = chats.get_mut(chat) else {
            return false;
        };
        let before = line.len();
        line.retain(|w| w.ticket != ticket);
        let left = line.len() < before;
        if line.is_empty() {
            chats.remove(chat);
        }
        left
    }

    /// The plain questions at the front of the line, for the running reply to
    /// take in. It stops at the first that is not, so none is answered out of order.
    pub fn take(&self, chat: &str) -> Vec<Taken> {
        let mut chats = self.chats.lock().expect("queue");
        let Some(line) = chats.get_mut(chat) else {
            return Vec::new();
        };
        let mut taken = Vec::new();
        while line.front().is_some_and(|w| w.foldable) {
            let w = line.pop_front().expect("a front");
            taken.push(Taken {
                content: w.content,
                folded: w.folded,
            });
        }
        if line.is_empty() {
            chats.remove(chat);
        }
        taken
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_questions_are_taken_in_order_up_to_one_with_a_file() {
        let queue = Queue::default();
        let (a, _) = queue.push("c", "a".into(), true);
        let (b, _) = queue.push("c", "b".into(), false);
        let (_, _) = queue.push("c", "c".into(), true);
        assert!(queue.is_first("c", a));
        let taken: Vec<String> = queue.take("c").into_iter().map(|t| t.content).collect();
        assert_eq!(taken, ["a"]);
        assert!(queue.is_first("c", b));
        assert!(queue.take("c").is_empty(), "b waits for its own reply");
        assert!(queue.leave("c", b));
        assert!(!queue.leave("c", a), "a was taken in");
        assert_eq!(queue.take("c").len(), 1);
        assert!(queue.chats.lock().unwrap().is_empty());
    }
}
