use serde::{Deserialize, Serialize};

use crate::nvprefs::log::error_message;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenglSwapchain {
    pub our_value: u32,
    pub undo_value: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UndoData {
    opengl_swapchain: Option<OpenglSwapchain>,
}

impl UndoData {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_opengl_swapchain(&mut self, our_value: u32, undo_value: Option<u32>) {
        self.opengl_swapchain = Some(OpenglSwapchain {
            our_value,
            undo_value,
        });
    }

    pub fn opengl_swapchain(&self) -> Option<OpenglSwapchain> {
        self.opengl_swapchain
    }

    pub fn write(&self) -> String {
        match serde_json::to_string(self) {
            Ok(text) => text,
            Err(_) => {
                error_message("failed to serialize json data");
                String::new()
            }
        }
    }

    pub fn read(buffer: &[u8]) -> Self {
        match serde_json::from_slice::<Self>(buffer) {
            Ok(data) => data,
            Err(err) => {
                error_message(&format!("failed to parse json data: {err}"));
                Self::default()
            }
        }
    }

    pub fn merge(&mut self, newer_data: &UndoData) {
        if let Some(swapchain) = newer_data.opengl_swapchain() {
            self.set_opengl_swapchain(swapchain.our_value, swapchain.undo_value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_format_matches_sunshine() {
        let mut data = UndoData::new();
        data.set_opengl_swapchain(1, Some(2));
        assert_eq!(
            data.write(),
            r#"{"opengl_swapchain":{"our_value":1,"undo_value":2}}"#
        );
        data.set_opengl_swapchain(1, None);
        assert_eq!(
            data.write(),
            r#"{"opengl_swapchain":{"our_value":1,"undo_value":null}}"#
        );
        assert_eq!(UndoData::new().write(), r#"{"opengl_swapchain":null}"#);
    }

    #[test]
    fn round_trip() {
        let mut data = UndoData::new();
        data.set_opengl_swapchain(1, Some(0));
        let parsed = UndoData::read(data.write().as_bytes());
        assert_eq!(parsed, data);
        assert_eq!(
            parsed.opengl_swapchain().expect("swapchain").undo_value,
            Some(0)
        );

        let mut absent = UndoData::new();
        absent.set_opengl_swapchain(1, None);
        assert_eq!(UndoData::read(absent.write().as_bytes()), absent);
    }

    #[test]
    fn reads_nlohmann_dump() {
        let parsed = UndoData::read(br#"{"opengl_swapchain":{"our_value":1,"undo_value":null}}"#);
        assert_eq!(
            parsed.opengl_swapchain(),
            Some(OpenglSwapchain {
                our_value: 1,
                undo_value: None
            })
        );
        assert_eq!(
            UndoData::read(br#"{"opengl_swapchain":null}"#).opengl_swapchain(),
            None
        );
    }

    #[test]
    fn garbage_gives_empty_data() {
        assert_eq!(UndoData::read(b"{oops"), UndoData::default());
        assert_eq!(UndoData::read(b""), UndoData::default());
    }

    #[test]
    fn merge_takes_newer_swapchain() {
        let mut older = UndoData::new();
        older.set_opengl_swapchain(1, Some(2));
        let mut newer = UndoData::new();
        newer.set_opengl_swapchain(1, Some(0));
        older.merge(&newer);
        assert_eq!(
            older.opengl_swapchain().expect("swapchain").undo_value,
            Some(0)
        );

        older.merge(&UndoData::new());
        assert_eq!(
            older.opengl_swapchain().expect("swapchain").undo_value,
            Some(0)
        );
    }
}
