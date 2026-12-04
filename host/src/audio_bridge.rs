use meta_deck_stream::{AudioSource, AudioSourceContext};
use meta_deck_winio::{AudioConfig, AudioFlags, AudioRunner, SinkSettings, StreamParams};

pub struct AudioBridge {
    stream_audio: bool,
    sinks: SinkSettings,
}

impl AudioBridge {
    pub fn new(stream_audio: bool, sinks: SinkSettings) -> Self {
        Self {
            stream_audio,
            sinks,
        }
    }
}

fn audio_config(config: &meta_deck_stream::AudioConfig) -> AudioConfig {
    let custom = &config.custom_stream_params;
    AudioConfig {
        packet_duration_ms: i32::try_from(config.packet_duration).unwrap_or(i32::MAX),
        channels: config.channels,
        mask: config.mask,
        custom_surround_params: config.flags.custom_surround_params.then_some(StreamParams {
            channel_count: custom.channel_count,
            streams: custom.streams,
            coupled_streams: custom.coupled_streams,
            mapping: custom.mapping,
        }),
        flags: AudioFlags {
            high_quality: config.flags.high_quality,
            host_audio: config.flags.host_audio,
            continuous_audio: config.flags.continuous_audio,
        },
    }
}

impl AudioSource for AudioBridge {
    fn run(self: Box<Self>, context: AudioSourceContext) {
        if !self.stream_audio {
            context.shutdown.wait();
            return;
        }
        let packets = context.packets.clone();
        let runner = AudioRunner::start(audio_config(&context.config), self.sinks, move |packet| {
            packets.send(packet);
        });
        match runner {
            Ok(runner) => {
                context.shutdown.wait();
                runner.stop();
            }
            Err(error) => {
                tracing::error!(
                    "Unable to initialize audio capture. The stream will not have audio: {error}"
                );
                context.shutdown.wait();
            }
        }
    }
}
