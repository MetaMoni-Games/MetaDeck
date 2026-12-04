use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;

pub const CLIPBOARD_WAIT: Duration = Duration::from_millis(5000);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClipboardText {
    pub seq: u64,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct ClipboardFeed {
    sender: Arc<watch::Sender<ClipboardText>>,
}

impl Default for ClipboardFeed {
    fn default() -> Self {
        Self::new()
    }
}

impl ClipboardFeed {
    pub fn new() -> Self {
        let (sender, _) = watch::channel(ClipboardText::default());
        Self {
            sender: Arc::new(sender),
        }
    }

    pub fn publish(&self, text: String) {
        self.sender.send_modify(|current| {
            current.seq += 1;
            current.text = text;
        });
    }

    pub fn subscribe(&self) -> watch::Receiver<ClipboardText> {
        self.sender.subscribe()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardReply {
    Baseline { seq: u64 },
    Changed { seq: u64, text: String },
    Unchanged { seq: u64 },
}

pub fn answer(current: &ClipboardText, client_seq: u64) -> Option<ClipboardReply> {
    if client_seq == 0 || current.seq < client_seq {
        return Some(ClipboardReply::Baseline { seq: current.seq });
    }
    if current.seq > client_seq {
        return Some(ClipboardReply::Changed {
            seq: current.seq,
            text: current.text.clone(),
        });
    }
    None
}

pub async fn wait_for_reply(
    mut receiver: watch::Receiver<ClipboardText>,
    client_seq: u64,
    wait: Duration,
) -> ClipboardReply {
    if let Some(reply) = answer(&receiver.borrow_and_update(), client_seq) {
        return reply;
    }
    let changed = tokio::time::timeout(wait, receiver.changed()).await;
    let current: ClipboardText = receiver.borrow().clone();
    match changed {
        Ok(Ok(())) => {
            answer(&current, client_seq).unwrap_or(ClipboardReply::Unchanged { seq: current.seq })
        }
        _ => ClipboardReply::Unchanged { seq: current.seq },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_client_gets_the_current_number_without_the_text() {
        let feed = ClipboardFeed::new();
        feed.publish("old".to_owned());
        let current = feed.subscribe().borrow().clone();
        assert_eq!(
            answer(&current, 0),
            Some(ClipboardReply::Baseline { seq: 1 })
        );
    }

    #[test]
    fn a_restarted_host_resets_the_client_to_its_number() {
        let current = ClipboardText {
            seq: 2,
            text: "x".to_owned(),
        };
        assert_eq!(
            answer(&current, 9),
            Some(ClipboardReply::Baseline { seq: 2 })
        );
    }

    #[test]
    fn a_newer_copy_is_sent_with_its_text() {
        let current = ClipboardText {
            seq: 4,
            text: "hello".to_owned(),
        };
        assert_eq!(
            answer(&current, 3),
            Some(ClipboardReply::Changed {
                seq: 4,
                text: "hello".to_owned()
            })
        );
        assert_eq!(answer(&current, 4), None);
    }

    #[tokio::test]
    async fn the_wait_ends_with_the_next_copy() {
        let feed = ClipboardFeed::new();
        feed.publish("first".to_owned());
        let receiver = feed.subscribe();
        let publisher = feed.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            publisher.publish("second".to_owned());
        });
        let reply = wait_for_reply(receiver, 1, Duration::from_secs(5)).await;
        assert_eq!(
            reply,
            ClipboardReply::Changed {
                seq: 2,
                text: "second".to_owned()
            }
        );
    }

    #[tokio::test]
    async fn the_wait_times_out_unchanged() {
        let feed = ClipboardFeed::new();
        feed.publish("only".to_owned());
        let reply = wait_for_reply(feed.subscribe(), 1, Duration::from_millis(20)).await;
        assert_eq!(reply, ClipboardReply::Unchanged { seq: 1 });
    }
}
