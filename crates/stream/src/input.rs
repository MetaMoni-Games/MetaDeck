use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use meta_deck_platform::FeedbackSender;
use meta_deck_proto::input::handler::PACKETS_PER_TURN;
use meta_deck_proto::{InputConfig, InputEvent, InputHandler, InputStore, StreamTouchPort};
use tracing::{debug, warn};

use crate::error::StreamError;
use crate::sync::Event;

pub type InputEventCallback = Box<dyn FnMut(InputEvent) + Send>;

pub(crate) enum InputCommand {
    Packet(Vec<u8>),
    Reset(Sender<()>),
    Stop,
}

pub(crate) struct InputStart {
    pub store: InputStore,
    pub session_id: String,
    pub config: InputConfig,
    pub feedback: FeedbackSender,
    pub touch_port: Event<StreamTouchPort>,
    pub on_event: Option<InputEventCallback>,
}

pub(crate) struct InputPipeline {
    sender: Sender<InputCommand>,
    thread: Option<JoinHandle<()>>,
}

impl InputPipeline {
    pub fn start(start: InputStart) -> Result<Self, StreamError> {
        let (sender, receiver) = mpsc::channel();
        let thread = thread::Builder::new()
            .name(String::from("stream::input"))
            .spawn(move || input_thread(start, &receiver))
            .map_err(StreamError::Thread)?;
        Ok(Self {
            sender,
            thread: Some(thread),
        })
    }

    pub fn command_sender(&self) -> Sender<InputCommand> {
        self.sender.clone()
    }

    pub fn reset(&self) {
        let (ack_sender, ack_receiver) = mpsc::channel();
        if self.sender.send(InputCommand::Reset(ack_sender)).is_ok() {
            let _ = ack_receiver.recv();
        }
    }

    pub fn stop(&mut self) {
        let _ = self.sender.send(InputCommand::Stop);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            warn!("Input thread panicked");
        }
    }
}

impl Drop for InputPipeline {
    fn drop(&mut self) {
        self.stop();
    }
}

fn input_thread(start: InputStart, receiver: &Receiver<InputCommand>) {
    let InputStart {
        store,
        session_id,
        config,
        feedback,
        touch_port,
        mut on_event,
    } = start;

    let mut handler = store.alloc(&session_id, config, feedback);
    handler.client_connected(Instant::now());

    loop {
        let command = match handler.next_deadline() {
            Some(deadline) => {
                let wait = deadline.saturating_duration_since(Instant::now());
                match receiver.recv_timeout(wait) {
                    Ok(command) => Some(command),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            None => match receiver.recv() {
                Ok(command) => Some(command),
                Err(_) => break,
            },
        };

        let mut stop = false;
        let mut pending = command;
        while let Some(command) = pending.take() {
            match command {
                InputCommand::Packet(payload) => {
                    let _ = handler.queue_packet(payload);
                }
                InputCommand::Reset(ack) => {
                    drain(&mut handler, &touch_port);
                    handler.reset();
                    let _ = ack.send(());
                }
                InputCommand::Stop => {
                    stop = true;
                    break;
                }
            }
            pending = receiver.try_recv().ok();
        }

        drain(&mut handler, &touch_port);
        handler.tick(Instant::now());
        if let Some(callback) = on_event.as_mut() {
            for event in handler.take_events() {
                callback(event);
            }
        } else {
            let _ = handler.take_events();
        }

        if stop {
            break;
        }
    }
    debug!("Input thread ended");
}

fn drain(handler: &mut InputHandler, touch_port: &Event<StreamTouchPort>) {
    if let Some(port) = touch_port.take() {
        handler.set_touch_port(port);
    }
    while handler.process_queued(Instant::now()) == PACKETS_PER_TURN {}
}
