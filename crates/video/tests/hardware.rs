mod support {
    pub mod test_window;
}

use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use meta_deck_capture::{display_names, request_display_awake_once};
use meta_deck_video::{
    ClientConfig, EncoderCapabilities, EncoderKind, VideoContext, VideoPacket, VideoPipeline,
    VideoSettings, probe_encoders, scm,
};
use support::test_window::TestWindow;

const DISPLAY_POWER_ON_DELAY: Duration = Duration::from_millis(500);

fn init_logging() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                tracing_subscriber::EnvFilter::new("warn,meta_deck_video=info")
            }),
        )
        .with_test_writer()
        .try_init();
}

fn settings() -> VideoSettings {
    let mut settings = VideoSettings::default();
    settings.nvidia_host.realtime_hags = false;
    if let Ok(quality) = std::env::var("META_DECK_TEST_AMD_QUALITY") {
        settings.amd.apply_quality(&quality);
    }
    if let Ok(vbaq) = std::env::var("META_DECK_TEST_AMD_VBAQ") {
        settings.amd.vbaq = Some(i64::from(vbaq == "1"));
    }
    if let Ok(enforce_hrd) = std::env::var("META_DECK_TEST_AMD_ENFORCE_HRD") {
        settings.amd.enforce_hrd = Some(i64::from(enforce_hrd == "1"));
    }
    if let Ok(rc) = std::env::var("META_DECK_TEST_AMD_RC") {
        settings.amd.apply_rc(&rc);
    }
    if let Ok(size) = std::env::var("META_DECK_TEST_AMD_MAX_AU_SIZE") {
        settings.amd.max_au_size = size.parse().ok();
    }
    if let Ok(mode) = std::env::var("META_DECK_TEST_NVENC_SPLIT_ENCODE") {
        settings.nvenc.split_frame_encoding =
            meta_deck_nvenc::SplitFrameEncoding::from_config_value(&mode);
    }
    settings
}

struct Received {
    packet: VideoPacket,
    arrival: Instant,
}

struct StreamReport {
    received: Vec<Received>,
    idr_request_after: usize,
    invalidation_after: usize,
}

struct Scenario {
    label: &'static str,
    config: ClientConfig,
    duration: Duration,
    motion: bool,
    measurement_only: bool,
}

fn client(
    width: i32,
    height: i32,
    framerate: i32,
    video_format: i32,
    bitrate: i32,
    dynamic_range: i32,
) -> ClientConfig {
    ClientConfig {
        width,
        height,
        framerate,
        framerate_x100: 0,
        bitrate,
        slices_per_frame: 1,
        num_ref_frames: 0,
        encoder_csc_mode: 3,
        video_format,
        dynamic_range,
        chroma_sampling_type: 0,
        enable_intra_refresh: 0,
    }
}

fn run_scenario(capabilities: &EncoderCapabilities, scenario: &Scenario) -> StreamReport {
    let pipeline = VideoPipeline::new(settings(), *capabilities);
    let context = VideoContext::new();
    let window = if scenario.motion {
        Some(TestWindow::show([255, 0, 255], 96))
    } else {
        None
    };

    let (done_sender, done_receiver) = mpsc::channel();
    let pipeline_context = context.clone();
    let config = scenario.config;
    let handle = thread::spawn(move || {
        let result = pipeline.run(config, &pipeline_context);
        let _ = done_sender.send(());
        result
    });

    let start = Instant::now();
    let mut received: Vec<Received> = Vec::new();
    let mut idr_request_after = 0;
    let mut invalidation_after = 0;
    let mut idr_requested = false;
    let mut invalidation_requested = false;

    while start.elapsed() < scenario.duration {
        if let Some(packet) = context.packets.pop_timeout(Duration::from_millis(20)) {
            received.push(Received {
                packet,
                arrival: Instant::now(),
            });
        }
        if !idr_requested && start.elapsed() > scenario.duration / 3 && received.len() > 5 {
            idr_requested = true;
            idr_request_after = received.len();
            context.idr.raise(true);
        }
        if !invalidation_requested
            && start.elapsed() > scenario.duration * 2 / 3
            && received.len() > idr_request_after + 5
        {
            invalidation_requested = true;
            invalidation_after = received.len();
            let last = received
                .last()
                .map(|entry| entry.packet.frame_index())
                .expect("packets were received");
            context.invalidate_ref_frames.raise((last - 1, last));
        }
    }

    context.shutdown.raise(true);
    done_receiver
        .recv_timeout(Duration::from_secs(20))
        .expect("the pipeline stopped after the shutdown event");
    let result = handle.join().expect("pipeline thread did not panic");
    result.expect("pipeline ran without an error");
    drop(window);

    StreamReport {
        received,
        idr_request_after,
        invalidation_after,
    }
}

fn percentile(sorted: &[f64], fraction: f64) -> f64 {
    let index = ((sorted.len() as f64 - 1.0) * fraction).round() as usize;
    sorted[index]
}

fn check_and_report(scenario: &Scenario, report: &StreamReport) {
    let received = &report.received;
    assert!(
        received.len() > 10,
        "{}: only {} packets arrived",
        scenario.label,
        received.len()
    );

    let first = &received[0].packet;
    assert!(
        first.is_idr(),
        "{}: first packet is not an IDR",
        scenario.label
    );
    assert_eq!(
        first.frame_index(),
        1,
        "{}: first frame index",
        scenario.label
    );

    for pair in received.windows(2) {
        assert!(
            pair[1].packet.frame_index() > pair[0].packet.frame_index(),
            "{}: frame indices must increase",
            scenario.label
        );
    }

    let idr_after_request = received[report.idr_request_after..]
        .iter()
        .skip(1)
        .any(|entry| entry.packet.is_idr());
    assert!(
        idr_after_request,
        "{}: the requested IDR did not arrive",
        scenario.label
    );

    let invalidated = &received[report.invalidation_after..];
    let rfi_or_idr = invalidated
        .iter()
        .any(|entry| entry.packet.after_ref_frame_invalidation() || entry.packet.is_idr());
    assert!(
        rfi_or_idr,
        "{}: invalidation produced neither an after-RFI frame nor an IDR",
        scenario.label
    );
    let rfi_frames = invalidated
        .iter()
        .filter(|entry| entry.packet.after_ref_frame_invalidation())
        .count();

    let repeats = received
        .iter()
        .skip(1)
        .filter(|entry| entry.packet.frame_timestamp.is_none())
        .count();
    let captured = received.len() - 1 - repeats;

    let mut latencies: Vec<f64> = received
        .iter()
        .filter_map(|entry| {
            entry.packet.frame_timestamp.map(|timestamp| {
                entry
                    .arrival
                    .saturating_duration_since(timestamp)
                    .as_secs_f64()
                    * 1000.0
            })
        })
        .collect();
    latencies.sort_by(|left, right| left.partial_cmp(right).expect("latencies are finite"));

    let span = received
        .last()
        .map(|entry| entry.arrival)
        .expect("packets exist")
        .duration_since(received[0].arrival)
        .as_secs_f64();
    let bytes: usize = received.iter().map(|entry| entry.packet.data().len()).sum();
    let idr_count = received
        .iter()
        .filter(|entry| entry.packet.is_idr())
        .count();

    eprintln!(
        "[{}] packets={} captured={} repeats={} idr={} afterRFI={} fps={:.1} kbps={:.0}",
        scenario.label,
        received.len(),
        captured,
        repeats,
        idr_count,
        rfi_frames,
        received.len() as f64 / span,
        bytes as f64 * 8.0 / span / 1000.0
    );
    let idr_sizes: Vec<usize> = received
        .iter()
        .filter(|entry| entry.packet.is_idr())
        .map(|entry| entry.packet.data().len())
        .collect();
    let mut other_sizes: Vec<f64> = received
        .iter()
        .filter(|entry| !entry.packet.is_idr())
        .map(|entry| entry.packet.data().len() as f64)
        .collect();
    other_sizes.sort_by(|left, right| left.partial_cmp(right).expect("sizes are finite"));
    let frame_budget =
        f64::from(scenario.config.bitrate) * 1000.0 / 8.0 / f64::from(scenario.config.framerate);
    if !other_sizes.is_empty() {
        eprintln!(
            "[{}] frame bytes: budget={:.0} idr={:?} other p50={:.0} p99={:.0} max={:.0}",
            scenario.label,
            frame_budget,
            idr_sizes,
            percentile(&other_sizes, 0.5),
            percentile(&other_sizes, 0.99),
            other_sizes[other_sizes.len() - 1]
        );
    }
    if latencies.is_empty() {
        eprintln!(
            "[{}] no captured frames carried a timestamp",
            scenario.label
        );
    } else {
        eprintln!(
            "[{}] capture-to-encoded latency ms: n={} min={:.2} p50={:.2} p95={:.2} max={:.2}",
            scenario.label,
            latencies.len(),
            latencies[0],
            percentile(&latencies, 0.5),
            percentile(&latencies, 0.95),
            latencies[latencies.len() - 1]
        );
    }
}

#[test]
fn hardware_pipeline() {
    init_logging();
    request_display_awake_once();
    thread::sleep(DISPLAY_POWER_ON_DELAY);
    if display_names().is_empty() {
        eprintln!("no capturable output, skipping");
        return;
    }

    let probe_started = Instant::now();
    let capabilities =
        probe_encoders(&settings(), None).expect("probe_encoders finds an encoder on this PC");
    eprintln!(
        "probe_encoders took {:.2} s",
        probe_started.elapsed().as_secs_f64()
    );
    eprintln!("probe result: {capabilities:#?}");
    eprintln!(
        "ServerCodecModeSupport = {:#x}, MaxLumaPixelsHEVC = {}, IsHdrSupported = {}",
        capabilities.codec_mode_flags(),
        capabilities.max_luma_pixels_hevc(),
        capabilities.is_hdr_supported()
    );
    assert!(capabilities.codec_mode_flags() & scm::H264 != 0);
    assert!(capabilities.codec_mode_flags() & scm::HEVC != 0);
    assert!(capabilities.codec_mode_flags() & scm::AV1_MAIN8 != 0);
    assert_eq!(
        capabilities.advertises_ref_pic_invalidation(),
        capabilities.encoder == EncoderKind::Nvenc
    );

    let scenarios = [
        Scenario {
            label: "hevc 1080p60 static desktop",
            config: client(1920, 1080, 60, 1, 20000, 0),
            duration: Duration::from_secs(4),
            motion: false,
            measurement_only: false,
        },
        Scenario {
            label: "hevc 1080p60 moving window",
            config: client(1920, 1080, 60, 1, 20000, 0),
            duration: Duration::from_secs(4),
            motion: true,
            measurement_only: false,
        },
        Scenario {
            label: "av1 2160p60 moving window",
            config: client(3840, 2160, 60, 2, 50000, 0),
            duration: Duration::from_secs(4),
            motion: true,
            measurement_only: false,
        },
        Scenario {
            label: "hevc main10 1080p60 moving window",
            config: client(1920, 1080, 60, 1, 20000, 1),
            duration: Duration::from_secs(4),
            motion: true,
            measurement_only: false,
        },
        Scenario {
            label: "hevc rext10 4:4:4 1080p60 moving window",
            config: ClientConfig {
                chroma_sampling_type: 1,
                ..client(1920, 1080, 60, 1, 20000, 1)
            },
            duration: Duration::from_secs(4),
            motion: true,
            measurement_only: false,
        },
        Scenario {
            label: "hevc 1600p60 moving window",
            config: client(2560, 1600, 60, 1, 30000, 0),
            duration: Duration::from_secs(4),
            motion: true,
            measurement_only: true,
        },
        Scenario {
            label: "hevc 1600p120 moving window",
            config: client(2560, 1600, 120, 1, 30000, 0),
            duration: Duration::from_secs(4),
            motion: true,
            measurement_only: true,
        },
        Scenario {
            label: "av1 1600p120 moving window",
            config: client(2560, 1600, 120, 2, 30000, 0),
            duration: Duration::from_secs(4),
            motion: true,
            measurement_only: true,
        },
        Scenario {
            label: "hevc 2160p60 wan session moving window",
            config: client(3840, 2160, 60, 1, 62988, 0),
            duration: Duration::from_secs(4),
            motion: true,
            measurement_only: true,
        },
    ];

    let only = std::env::var("META_DECK_TEST_SCENARIO").ok();
    let yuv444_ten_bit = capabilities.codec_mode_flags() & scm::HEVC_REXT10_444 != 0;
    let selected = scenarios
        .iter()
        .filter(|scenario| match only.as_deref() {
            Some(needle) => scenario.label.contains(needle),
            None => !scenario.measurement_only,
        })
        .filter(|scenario| {
            let wants_yuv444_ten_bit =
                scenario.config.chroma_sampling_type == 1 && scenario.config.dynamic_range == 1;
            if wants_yuv444_ten_bit && !yuv444_ten_bit {
                eprintln!(
                    "[{}] skipped: HEVC Rext10_444 is not advertised",
                    scenario.label
                );
                return false;
            }
            true
        });
    for scenario in selected {
        let report = run_scenario(&capabilities, scenario);
        check_and_report(scenario, &report);
        if scenario.label.contains("static") {
            let repeats = report
                .received
                .iter()
                .skip(1)
                .filter(|entry| entry.packet.frame_timestamp.is_none())
                .count();
            if repeats == 0 {
                eprintln!("the desktop was busy during the static scenario, no repeat frame seen");
            }
        }
    }
}
