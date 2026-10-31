//! Replies in progress, held apart from the connection that asked for them.
//!
//! A phone drops its connection when the browser goes to the background or
//! the screen locks. The reply carries on regardless, and any connection may
//! follow it again from the start; only an explicit stop ends it early.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;

use tokio::sync::Notify;
use tokio::sync::mpsc;

use crate::chat::Event;

#[derive(Default)]
pub struct Live {
    replies: Mutex<HashMap<String, Arc<Reply>>>,
}

#[derive(Default)]
struct Reply {
    state: Mutex<State>,
    stop: Notify,
}

#[derive(Default)]
struct State {
    events: Vec<Event>,
    followers: Vec<mpsc::UnboundedSender<Event>>,
}

impl Live {
    /// The sender a reply writes to. It never fails until the reply is stopped,
    /// whoever is or is not listening.
    pub fn start(self: &Arc<Self>, chat: &str) -> mpsc::Sender<Event> {
        let reply = Arc::new(Reply::default());
        self.replies
            .lock()
            .expect("live replies")
            .insert(chat.to_owned(), reply.clone());
        let (tx, mut rx) = mpsc::channel::<Event>(64);
        let live = self.clone();
        let chat = chat.to_owned();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    event = rx.recv() => {
                        let Some(event) = event else { break };
                        let mut state = reply.state.lock().expect("live reply");
                        state.followers.retain(|f| f.send(event.clone()).is_ok());
                        state.events.push(event);
                    }
                    () = reply.stop.notified() => break,
                }
            }
            // Dropping `rx` here is what a stopped reply sees as the browser leaving.
            drop(rx);
            let mut replies = live.replies.lock().expect("live replies");
            if replies.get(&chat).is_some_and(|r| Arc::ptr_eq(r, &reply)) {
                replies.remove(&chat);
            }
        });
        tx
    }

    /// Everything the reply has sent so far, then each event as it comes.
    /// `None` when no reply is running for the chat.
    pub fn follow(&self, chat: &str) -> Option<mpsc::UnboundedReceiver<Event>> {
        let reply = self
            .replies
            .lock()
            .expect("live replies")
            .get(chat)?
            .clone();
        let (tx, rx) = mpsc::unbounded_channel();
        let mut state = reply.state.lock().expect("live reply");
        for event in &state.events {
            let _ = tx.send(event.clone());
        }
        state.followers.push(tx);
        Some(rx)
    }

    /// Ends the reply early; what it had written is kept, as with Stop before.
    pub fn stop(&self, chat: &str) -> bool {
        let reply = self
            .replies
            .lock()
            .expect("live replies")
            .get(chat)
            .cloned();
        reply.is_some_and(|reply| {
            reply.stop.notify_one();
            true
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(t: &str) -> Event {
        Event::Text { text: t.into() }
    }

    fn said(event: &Event) -> String {
        match event {
            Event::Text { text } => text.clone(),
            _ => String::new(),
        }
    }

    #[tokio::test]
    async fn a_late_follower_gets_the_reply_from_its_start() {
        let live = Arc::new(Live::default());
        let tx = live.start("c");
        tx.send(text("a")).await.unwrap();
        tokio::task::yield_now().await;
        let mut late = live.follow("c").unwrap();
        tx.send(text("b")).await.unwrap();
        drop(tx);
        let mut got = String::new();
        while let Some(event) = late.recv().await {
            got.push_str(&said(&event));
        }
        assert_eq!(got, "ab");
        assert!(
            live.follow("c").is_none(),
            "a finished reply is not followed"
        );
    }

    #[tokio::test]
    async fn a_reply_with_nobody_listening_still_sends() {
        let live = Arc::new(Live::default());
        let tx = live.start("c");
        drop(live.follow("c"));
        for _ in 0..200 {
            tx.send(text("x")).await.unwrap();
        }
    }

    #[tokio::test]
    async fn stop_makes_the_reply_see_the_browser_leave() {
        let live = Arc::new(Live::default());
        let tx = live.start("c");
        assert!(live.stop("c"));
        tx.closed().await;
        assert!(tx.send(text("x")).await.is_err());
        assert!(!live.stop("other"));
    }
}
