use std::thread;
use std::time::Duration;

use meta_deck_capture::{AdapterInfo, CaptureConfig, DisplayInfo, Duplicator, Frame, HdrMetadata};
use tracing::{error, warn};

use crate::settings::{ClientConfig, VideoSettings};

const RESET_DISPLAY_ATTEMPTS: usize = 2;
const RESET_DISPLAY_RETRY_DELAY: Duration = Duration::from_millis(200);

pub struct DisplayShared {
    pub info: DisplayInfo,
    pub is_hdr: bool,
    pub hdr_metadata: Option<HdrMetadata>,
    pub adapter: AdapterInfo,
    pub dummy: Option<Frame>,
}

impl DisplayShared {
    pub fn from_duplicator(duplicator: &Duplicator) -> Self {
        let dummy = match duplicator.dummy_frame() {
            Ok(frame) => Some(frame),
            Err(source) => {
                error!("Couldn't allocate the dummy image: {source}");
                None
            }
        };
        Self {
            info: *duplicator.info(),
            is_hdr: duplicator.is_hdr(),
            hdr_metadata: duplicator.hdr_metadata(),
            adapter: duplicator.adapter_info().clone(),
            dummy,
        }
    }
}

pub fn capture_config(
    settings: &VideoSettings,
    client: &ClientConfig,
    display_name: &str,
) -> CaptureConfig {
    CaptureConfig {
        adapter_name: settings.adapter_name.clone(),
        output_name: display_name.to_owned(),
        framerate: u32::try_from(client.framerate).unwrap_or(0),
        framerate_x100: u32::try_from(client.framerate_x100).unwrap_or(0),
        hdr_requested: client.is_hdr_requested(),
        nv_realtime_hags: settings.nvidia_host.realtime_hags,
        fp16_sdr_gamma_encoded: settings.fp16_sdr_gamma_encoded,
    }
}

pub fn reset_display(
    slot: &mut Option<Duplicator>,
    settings: &VideoSettings,
    client: &ClientConfig,
    display_name: &str,
) {
    let config = capture_config(settings, client, display_name);
    for _ in 0..RESET_DISPLAY_ATTEMPTS {
        *slot = None;
        match Duplicator::new(&config) {
            Ok(duplicator) => {
                *slot = Some(duplicator);
                break;
            }
            Err(source) => {
                warn!("Display initialization failed: {source}");
            }
        }
        thread::sleep(RESET_DISPLAY_RETRY_DELAY);
    }
}

pub fn refresh_displays(
    display_names: &mut Vec<String>,
    current_display_index: &mut i32,
    output_name: &str,
    enumerate: impl FnOnce() -> Vec<String>,
) {
    let mut current_display_name = String::new();
    if *current_display_index >= 0
        && let Some(name) = display_names.get(*current_display_index as usize)
    {
        current_display_name = name.clone();
    }

    let old_display_names = std::mem::take(display_names);
    *display_names = enumerate();

    if display_names.is_empty() && !old_display_names.is_empty() {
        error!("No displays were found after reenumeration!");
        *display_names = old_display_names;
        return;
    } else if display_names.is_empty() {
        display_names.push(output_name.to_owned());
    }

    *current_display_index = 0;

    if !current_display_name.is_empty() {
        for (index, name) in display_names.iter().enumerate() {
            if *name == current_display_name {
                *current_display_index = index as i32;
                return;
            }
        }
        warn!("Previous active display [{current_display_name}] is no longer present");
    } else {
        for (index, name) in display_names.iter().enumerate() {
            if name == output_name {
                *current_display_index = index as i32;
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn first_enumeration_selects_the_configured_output() {
        let mut display_names = Vec::new();
        let mut index = -1;
        refresh_displays(&mut display_names, &mut index, "\\\\.\\DISPLAY2", || {
            names(&["\\\\.\\DISPLAY1", "\\\\.\\DISPLAY2"])
        });
        assert_eq!(index, 1);
    }

    #[test]
    fn unknown_output_selects_the_first_display() {
        let mut display_names = Vec::new();
        let mut index = -1;
        refresh_displays(&mut display_names, &mut index, "missing", || {
            names(&["a", "b"])
        });
        assert_eq!(index, 0);
    }

    #[test]
    fn current_display_is_followed_to_its_new_position() {
        let mut display_names = names(&["a", "b"]);
        let mut index = 1;
        refresh_displays(&mut display_names, &mut index, "", || {
            names(&["c", "a", "b"])
        });
        assert_eq!(index, 2);
        assert_eq!(display_names, names(&["c", "a", "b"]));
    }

    #[test]
    fn removed_display_falls_back_to_the_first() {
        let mut display_names = names(&["a", "b"]);
        let mut index = 1;
        refresh_displays(&mut display_names, &mut index, "b", || names(&["a", "c"]));
        assert_eq!(index, 0);
    }

    #[test]
    fn empty_enumeration_restores_the_old_list() {
        let mut display_names = names(&["a", "b"]);
        let mut index = 1;
        refresh_displays(&mut display_names, &mut index, "", Vec::new);
        assert_eq!(display_names, names(&["a", "b"]));
        assert_eq!(index, 1);
    }

    #[test]
    fn empty_enumeration_without_history_uses_the_output_name() {
        let mut display_names = Vec::new();
        let mut index = -1;
        refresh_displays(&mut display_names, &mut index, "\\\\.\\DISPLAY1", Vec::new);
        assert_eq!(display_names, names(&["\\\\.\\DISPLAY1"]));
        assert_eq!(index, 0);
    }

    #[test]
    fn capture_config_carries_the_client_and_host_settings() {
        let settings = VideoSettings {
            adapter_name: "adapter".to_owned(),
            ..VideoSettings::default()
        };
        let client = ClientConfig {
            width: 1920,
            height: 1080,
            framerate: 60,
            framerate_x100: 5994,
            bitrate: 10000,
            slices_per_frame: 1,
            num_ref_frames: 0,
            encoder_csc_mode: 0,
            video_format: 1,
            dynamic_range: 1,
            chroma_sampling_type: 0,
            enable_intra_refresh: 0,
        };
        let config = capture_config(&settings, &client, "\\\\.\\DISPLAY1");
        assert_eq!(config.adapter_name, "adapter");
        assert_eq!(config.output_name, "\\\\.\\DISPLAY1");
        assert_eq!(config.framerate, 60);
        assert_eq!(config.framerate_x100, 5994);
        assert!(config.hdr_requested);
        assert!(config.nv_realtime_hags);
        assert!(!config.fp16_sdr_gamma_encoded);
    }
}
