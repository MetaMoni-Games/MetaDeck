use std::ptr;

use tracing::error;
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{Owned, PCWSTR};

use crate::api::{Api, EncoderHandle};
use crate::bindings::{NV_ENC_OUTPUT_PTR, NV_ENC_REGISTERED_PTR};
use crate::error::{NvencError, Result};

pub(crate) struct Session {
    async_event: Option<Owned<HANDLE>>,
    pub(crate) async_registered: bool,
    pub(crate) output_bitstream: NV_ENC_OUTPUT_PTR,
    pub(crate) registered_input: NV_ENC_REGISTERED_PTR,
    pub(crate) handle: EncoderHandle,
    pub(crate) api: Api,
}

pub(crate) fn create_async_event() -> Result<Owned<HANDLE>> {
    let handle = unsafe { CreateEventW(None, false, false, PCWSTR::null()) }.map_err(|source| {
        NvencError::Direct3D {
            call: "CreateEvent",
            source,
        }
    })?;
    Ok(unsafe { Owned::new(handle) })
}

impl Session {
    pub(crate) fn new(api: Api, handle: EncoderHandle, async_event: Option<Owned<HANDLE>>) -> Self {
        Self {
            async_event,
            async_registered: false,
            output_bitstream: ptr::null_mut(),
            registered_input: ptr::null_mut(),
            handle,
            api,
        }
    }

    pub(crate) fn has_async_event(&self) -> bool {
        self.async_event.is_some()
    }

    pub(crate) fn disable_async_event(&mut self) {
        self.async_event = None;
    }

    pub(crate) fn async_event_handle(&self) -> Option<HANDLE> {
        self.async_event.as_ref().map(|event| **event)
    }

    pub(crate) fn wait_for_async_event(&self, timeout_ms: u32) -> bool {
        let Some(event) = self.async_event_handle() else {
            return false;
        };
        let wait_result = unsafe { WaitForSingleObject(event, timeout_ms) };
        wait_result == WAIT_OBJECT_0
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if !self.output_bitstream.is_null() {
            if let Err(error) = self
                .api
                .destroy_bitstream_buffer(self.handle, self.output_bitstream)
            {
                error!("NvEnc: {error}");
            }
            self.output_bitstream = ptr::null_mut();
        }
        if self.async_registered {
            if let Some(event) = self.async_event_handle()
                && let Err(error) = self.api.unregister_async_event(self.handle, event)
            {
                error!("NvEnc: {error}");
            }
            self.async_registered = false;
        }
        if !self.registered_input.is_null() {
            if let Err(error) = self
                .api
                .unregister_resource(self.handle, self.registered_input)
            {
                error!("NvEnc: {error}");
            }
            self.registered_input = ptr::null_mut();
        }
        if let Err(error) = self.api.destroy_encoder(self.handle) {
            error!("NvEnc: {error}");
        }
    }
}
