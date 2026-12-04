mod adapters;
mod apps;
mod audio_bridge;
mod cli;
mod client_control;
mod config_map;
mod deck_endpoint;
mod deck_input;
mod deck_live;
mod deck_session;
mod deck_wire;
mod gs_host;
mod machine;
mod mdns;
mod net;
mod pin_entry;
mod settings;
mod status;
mod stream_host;
mod stream_session;
#[cfg(test)]
mod test_support;
mod video_bridge;

fn main() -> anyhow::Result<()> {
    cli::run()
}
