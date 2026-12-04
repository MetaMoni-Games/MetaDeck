use std::sync::mpsc::channel;

use meta_deck_winsys::pin_prompt::{PinPrompt, PinPromptRequest, PinPromptVisibility};

fn main() {
    let visibility = if std::env::args().any(|argument| argument == "--hidden") {
        PinPromptVisibility::Hidden
    } else {
        PinPromptVisibility::Shown
    };
    let (sender, receiver) = channel();
    let request = PinPromptRequest {
        device_name: "roth".to_owned(),
        address: "192.0.2.17".to_owned(),
        pin_length: 4,
        name_limit: 42,
    };
    let _prompt = PinPrompt::open(request, visibility, move |outcome| {
        let _ = sender.send(outcome);
    })
    .expect("prompt thread");
    println!("{:?}", receiver.recv().expect("outcome"));
}
