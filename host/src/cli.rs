use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use meta_deck_gamestream::pairing::{
    MAX_PAIRING_CLIENT_NAME_SIZE, PAIRING_PIN_SIZE, is_valid_pairing_name, is_valid_pairing_pin,
};
use meta_deck_gamestream::{GameStream, GameStreamConfig, StreamSettings};
use meta_deck_stream::{Broadcast, BroadcastConfig, ShutdownSignal};
use meta_deck_winio::WinInputConfig;
use meta_deck_winio::synthetic_pointer::synthetic_pointer_available;
use meta_deck_winio::win_input::platform_caps;
use meta_deck_winsys::apps::ProcessRunner;
use meta_deck_winsys::nvprefs::NvprefsInterface;
use meta_deck_winsys::pin_prompt::PinPromptVisibility;
use tokio_util::sync::CancellationToken;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::writer::MakeWriterExt;

use crate::client_control::{self, ClientAction};
use crate::gs_host::{HostParts, MetaHost};
use crate::pin_entry::{self, PinEntry};
use crate::stream_host::{WinStreamHost, lock};
use crate::{apps, config_map, deck_endpoint, machine, mdns, settings, status};

const STATE_DIR_VARIABLE: &str = "LOCALAPPDATA";
const STATE_DIR_FOLDER: &str = "meta-deck-host";

#[derive(Parser)]
#[command(
    name = "meta-deck-host",
    version,
    about = "Sunshine-compatible game streaming host"
)]
struct Cli {
    #[arg(long = "state-dir", global = true)]
    state_dir_arg: Option<PathBuf>,
    #[arg(skip)]
    state_dir: PathBuf,
    #[arg(long, global = true)]
    bind_address: Option<String>,
    #[arg(long, global = true)]
    port: Option<u16>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    Serve,
    Settings,
    Pin {
        pin: String,
        #[arg(long)]
        name: Option<String>,
    },
    Clients {
        #[arg(value_enum, requires = "client")]
        action: Option<ClientAction>,
        client: Option<String>,
        name: Option<String>,
    },
    Apps,
    Status,
}

fn default_state_dir(local_app_data: Option<OsString>) -> Option<PathBuf> {
    let root = local_app_data.filter(|value| !value.is_empty())?;
    Some(PathBuf::from(root).join(STATE_DIR_FOLDER))
}

pub fn run() -> Result<()> {
    let mut cli = Cli::parse();
    cli.state_dir = match cli.state_dir_arg.take() {
        Some(dir) => dir,
        None => default_state_dir(std::env::var_os(STATE_DIR_VARIABLE))
            .with_context(|| format!("--state-dir is required: {STATE_DIR_VARIABLE} is not set"))?,
    };
    std::fs::create_dir_all(&cli.state_dir)
        .with_context(|| format!("create {}", cli.state_dir.display()))?;
    let _instance = match cli.command {
        Command::Serve => {
            let guard = machine::single_instance(&machine::serve_mutex_name(&cli.state_dir))?;
            init_logging(Some(&cli.state_dir))?;
            Some(guard)
        }
        _ => {
            init_logging(None)?;
            None
        }
    };
    machine::init_winsock()?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("tokio runtime")?;
    runtime.block_on(async_main(cli))
}

async fn async_main(cli: Cli) -> Result<()> {
    let host_name = machine::host_name();
    match cli.command {
        Command::Settings => {
            let doc = settings::load_local(&cli.state_dir);
            let config = doc.host_config(&host_name);
            println!(
                "{}",
                serde_json::to_string_pretty(&doc).expect("document serializes")
            );
            println!("{config:#?}");
            Ok(())
        }
        Command::Pin { ref pin, ref name } => {
            let pin = pin.trim();
            let name = name.as_deref().map(str::trim);
            anyhow::ensure!(
                is_valid_pairing_pin(pin),
                "the PIN is the {PAIRING_PIN_SIZE} digits the client shows"
            );
            anyhow::ensure!(
                name.is_none_or(is_valid_pairing_name),
                "the name is 1 to {MAX_PAIRING_CLIENT_NAME_SIZE} bytes"
            );
            pin_entry::write_local_pin(&cli.state_dir, pin, name)?;
            println!("PIN handed to the running host");
            Ok(())
        }
        Command::Clients {
            action: Some(action),
            client: Some(ref client),
            ref name,
        } => {
            let running = machine::instance_running(&machine::serve_mutex_name(&cli.state_dir));
            let line =
                client_control::request(&cli.state_dir, action, client, name.as_deref(), running)
                    .await?;
            println!("{line}");
            Ok(())
        }
        Command::Clients { .. } => {
            let store = status::identity(&cli.state_dir)?;
            for client in store.clients() {
                let state = if client.enabled {
                    "enabled"
                } else {
                    "disabled"
                };
                println!("{}  {state}  {}", client.uuid, client.name);
            }
            Ok(())
        }
        Command::Apps => {
            let doc = settings::load_local(&cli.state_dir);
            for app in apps::load(&doc, &cli.state_dir.join("assets")).apps {
                println!("{}  {}", app.id, app.name);
            }
            Ok(())
        }
        Command::Status => {
            let doc = settings::load_local(&cli.state_dir);
            let mut config = doc.host_config(&host_name);
            apply_overrides(&cli, &mut config)?;
            let app_count = apps::load(&doc, &cli.state_dir.join("assets")).apps.len();
            status::report(&cli.state_dir, &config, app_count).await;
            Ok(())
        }
        Command::Serve => serve(&cli, &host_name).await,
    }
}

async fn serve(cli: &Cli, host_name: &str) -> Result<()> {
    tracing::info!(state_dir = %cli.state_dir.display(), "state dir");
    let doc = settings::load_local(&cli.state_dir);
    let mut config: settings::HostConfig = doc.host_config(host_name);
    apply_overrides(cli, &mut config)?;
    tracing::info!(
        name = %config.sunshine_name,
        port = config.port,
        adapter = %config.adapter_name,
        "meta-deck-host starting"
    );
    let shutdown = CancellationToken::new();
    let (pairing_tx, pairing_rx) = tokio::sync::mpsc::unbounded_channel();
    let platform_capabilities = platform_capabilities(&config);

    let sinks = config_map::sink_settings(&config);
    tokio::task::spawn_blocking(move || meta_deck_winio::reset_default_audio_device(sinks))
        .await
        .context("audio device reset task")?;

    let nvprefs = Arc::new(Mutex::new(NvprefsInterface::new(
        cli.state_dir.clone(),
        config_map::nvprefs_options(&config),
    )));
    lock(&nvprefs).apply_profiles();

    let assets_dir = cli.state_dir.join("assets");
    let process = Arc::new(Mutex::new(ProcessRunner::new(apps::load(
        &doc,
        &assets_dir,
    ))));
    let stream_host = Arc::new(WinStreamHost::new(
        Arc::clone(&process),
        Arc::clone(&nvprefs),
    ));
    let broadcast = Broadcast::new(BroadcastConfig {
        host_config: config_map::host_stream_config(&config, config.bind_ip()),
        host: stream_host.clone(),
        shutdown: ShutdownSignal::new(),
    });
    let process_handle = Arc::clone(&process);
    let clipboard = meta_deck_gamestream::ClipboardFeed::new();
    let clipboard_publisher = clipboard.clone();
    let (clipboard, clipboard_injector) =
        match meta_deck_winsys::clipboard::spawn_watcher(move |text| {
            clipboard_publisher.publish(text)
        }) {
            Ok(injector) => (Some(clipboard), Some(injector)),
            Err(error) => {
                tracing::warn!("Clipboard watcher did not start: {error}");
                (None, None)
            }
        };
    let host = Arc::new(MetaHost::new(HostParts {
        host_name: config.sunshine_name.clone(),
        external_ip: Some(config.external_ip.clone()).filter(|ip| !ip.is_empty()),
        platform_capabilities,
        video_settings: config_map::video_settings(&config),
        input_config: config_map::input_config(&config),
        win_input_config: config_map::win_input_config(&config),
        stream_audio: config.stream_audio,
        audio_sinks: config_map::sink_settings(&config),
        process,
        broadcast,
        pairing_events: pairing_tx,
        clipboard,
        clipboard_injector,
    }));
    {
        let input_store = host.input_store();
        lock(&process_handle).set_terminate_hook(move || input_store.terminate_gamepads());
    }
    if !host.probe_encoders() {
        tracing::error!("Streaming is unavailable until an encoder probe succeeds at launch");
    }

    let mut gs_config = GameStreamConfig::new(cli.state_dir.clone());
    gs_config.base_port = config.port;
    gs_config.assets_dir = Some(assets_dir);
    if let Some(ip) = config.bind_ip() {
        gs_config.bind_address = ip;
    }
    gs_config.stream = StreamSettings {
        ping_timeout: config.ping_timeout,
        fec_percentage: i32::try_from(config.fec_percentage).expect("0..=100"),
        lan_encryption_mode: config.lan_encryption_mode,
        wan_encryption_mode: config.wan_encryption_mode,
        packet_size: i32::try_from(config.packetsize).expect("0..=65535"),
    };
    let gamestream = GameStream::new(gs_config, host.clone()).context("start GameStream")?;
    stream_host.attach_gamestream(gamestream.clone());
    tracing::info!(
        uniqueid = %gamestream.unique_id(),
        certificate = %gamestream.server_certificate_fingerprint(),
        "server identity"
    );
    let pin_entry = PinEntry::new(
        gamestream.clone(),
        cli.state_dir.clone(),
        PinPromptVisibility::Shown,
    );
    let pin_task = tokio::spawn(pin_entry.run(pairing_rx, shutdown.clone()));
    let client_task = tokio::spawn(client_control::run(
        gamestream.clone(),
        Arc::clone(&process_handle),
        cli.state_dir.clone(),
        shutdown.clone(),
    ));
    let serve_task = tokio::spawn({
        let gamestream = gamestream.clone();
        let shutdown = shutdown.clone();
        async move { gamestream.serve(shutdown).await }
    });
    let deck_task = match config.deck_port {
        Some(port) => match deck_endpoint::bind(port).await {
            Ok(listener) => {
                tracing::info!(port, "MetaDeck screen endpoint listening on loopback");
                let backend: Arc<dyn deck_endpoint::Backend> = host.clone();
                Some(tokio::spawn(deck_endpoint::serve(
                    listener,
                    backend,
                    shutdown.clone(),
                )))
            }
            Err(error) => {
                tracing::error!(port, "MetaDeck screen endpoint did not start: {error}");
                None
            }
        },
        None => None,
    };
    let loopback_only = config.bind_ip().is_some_and(|ip| ip.is_loopback());
    let registration = if loopback_only {
        tracing::info!("mDNS not registered: the host only listens on loopback");
        None
    } else {
        let registration = tokio::task::spawn_blocking({
            let host_name = host_name.to_owned();
            let port = config.port;
            move || mdns::register(&host_name, port)
        })
        .await
        .context("mdns task")?;
        match registration {
            Ok(r) => Some(r),
            Err(e) => {
                tracing::error!("{e:#}");
                None
            }
        }
    };
    tokio::signal::ctrl_c().await.context("wait for ctrl-c")?;
    tracing::info!("shutting down");
    shutdown.cancel();
    match serve_task.await.context("GameStream task")? {
        Ok(()) => {}
        Err(e) => tracing::error!("GameStream stopped: {e}"),
    }
    if let Some(task) = deck_task {
        task.await.context("MetaDeck endpoint task")?;
    }
    pin_task.await.context("PIN entry task")?;
    client_task.await.context("client request task")?;
    gamestream.terminate_sessions().await;
    tokio::task::block_in_place(|| {
        host.terminate_gamepads();
        host.terminate_app();
    });
    tokio::task::block_in_place(|| lock(&nvprefs).restore_on_exit());
    drop(registration);
    Ok(())
}

fn apply_overrides(cli: &Cli, config: &mut settings::HostConfig) -> Result<()> {
    if let Some(bind) = &cli.bind_address {
        config.bind_address = bind.clone();
    }
    if let Some(port) = cli.port {
        if !(settings::PORT_MIN..=settings::PORT_MAX).contains(&i64::from(port)) {
            anyhow::bail!(
                "--port {port} is outside {}..={} (the HTTPS and RTSP ports are derived from it)",
                settings::PORT_MIN,
                settings::PORT_MAX
            );
        }
        config.port = port;
    }
    Ok(())
}

fn platform_capabilities(config: &settings::HostConfig) -> u32 {
    let input_config = WinInputConfig {
        ds4_back_as_touchpad_click: config.ds4_back_as_touchpad_click,
        motion_as_ds4: config.motion_as_ds4,
        touchpad_as_ds4: config.touchpad_as_ds4,
        always_send_scancodes: config.always_send_scancodes,
        native_pen_touch: config.native_pen_touch,
        controller: config.controller,
        ..WinInputConfig::default()
    };
    platform_caps(&input_config, synthetic_pointer_available()).0
}

fn init_logging(state_dir: Option<&Path>) -> Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let Some(state_dir) = state_dir else {
        tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_ansi(false)
            .with_writer(std::io::stderr)
            .init();
        return Ok(());
    };
    let log_dir = state_dir.join("logs");
    std::fs::create_dir_all(&log_dir).with_context(|| format!("create {}", log_dir.display()))?;
    let log_path = log_dir.join("meta-deck-host.log");
    if let Err(e) = meta_deck_winsys::log_rotation::rotate_log_file(&log_path) {
        eprintln!("Failed to rotate log file '{}': {e}", log_path.display());
    }
    let file = std::fs::File::create(&log_path).context("create log file")?;
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .with_writer(std::io::stderr.and(std::sync::Mutex::new(file)))
        .init();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_state_dir_is_a_folder_under_local_app_data() {
        let root = OsString::from(r"C:\Users\someone\AppData\Local");
        let dir = default_state_dir(Some(root)).expect("a set variable gives a folder");
        assert_eq!(
            dir,
            PathBuf::from(r"C:\Users\someone\AppData\Local").join(STATE_DIR_FOLDER)
        );
        assert!(dir.is_absolute());
    }

    #[test]
    fn a_missing_or_empty_variable_gives_no_default() {
        assert_eq!(default_state_dir(None), None);
        assert_eq!(default_state_dir(Some(OsString::new())), None);
    }

    #[test]
    fn the_state_dir_argument_is_optional() {
        let given = Cli::try_parse_from(["meta-deck-host", "--state-dir", "x", "status"])
            .unwrap_or_else(|error| panic!("the arguments parse: {error}"));
        assert_eq!(given.state_dir_arg, Some(PathBuf::from("x")));
        let absent = Cli::try_parse_from(["meta-deck-host", "status"])
            .unwrap_or_else(|error| panic!("the arguments parse: {error}"));
        assert_eq!(absent.state_dir_arg, None);
    }
}
