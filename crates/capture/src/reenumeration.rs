use std::sync::Mutex;

use tracing::{error, info};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1,
};
use windows::core::Interface;

use crate::d3d_helpers::hresult_code;
use crate::device::wide_to_string;
use crate::display_target::{enumerate_adapters, enumerate_outputs, primary_monitor};
use crate::hdr::output_desc1;

#[derive(Clone, Debug, PartialEq, Eq)]
struct OutputIdentity {
    device_name: String,
    primary: bool,
    color_space: i32,
    bits_per_color: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct AdapterIdentity {
    luid: (u32, i32),
    vendor_id: u32,
    device_id: u32,
    sub_sys_id: u32,
    revision: u32,
    driver_version: i64,
    outputs: Vec<OutputIdentity>,
}

struct Enumeration {
    factory: Option<IDXGIFactory1>,
    identity: Option<Vec<AdapterIdentity>>,
}

static ENUMERATION: Mutex<Enumeration> = Mutex::new(Enumeration {
    factory: None,
    identity: None,
});

fn output_identities(adapter: &IDXGIAdapter1) -> Option<Vec<OutputIdentity>> {
    let primary = primary_monitor();
    let mut outputs = Vec::new();
    for output in enumerate_outputs(adapter) {
        let desc = unsafe { output.GetDesc() }.ok()?;
        if !desc.AttachedToDesktop.as_bool() {
            continue;
        }
        let desc1 = output_desc1(&output)?;
        outputs.push(OutputIdentity {
            device_name: wide_to_string(&desc.DeviceName),
            primary: desc.Monitor == primary,
            color_space: desc1.ColorSpace.0,
            bits_per_color: desc1.BitsPerColor,
        });
    }
    Some(outputs)
}

fn gpu_identity(factory: &IDXGIFactory1) -> Option<Vec<AdapterIdentity>> {
    let mut adapters = Vec::new();
    for adapter in enumerate_adapters(factory) {
        let outputs = output_identities(&adapter)?;
        if outputs.is_empty() {
            continue;
        }
        let desc = unsafe { adapter.GetDesc1() }.ok()?;
        let driver_version = unsafe { adapter.CheckInterfaceSupport(&IDXGIDevice::IID) }.ok()?;
        adapters.push(AdapterIdentity {
            luid: (desc.AdapterLuid.LowPart, desc.AdapterLuid.HighPart),
            vendor_id: desc.VendorId,
            device_id: desc.DeviceId,
            sub_sys_id: desc.SubSysId,
            revision: desc.Revision,
            driver_version,
            outputs,
        });
    }
    if adapters.is_empty() {
        return None;
    }
    Some(adapters)
}

fn probe_result_still_valid(
    previous: Option<&[AdapterIdentity]>,
    current: Option<&[AdapterIdentity]>,
) -> bool {
    matches!((previous, current), (Some(previous), Some(current)) if previous == current)
}

fn factory_is_current(enumeration: &Enumeration) -> bool {
    enumeration
        .factory
        .as_ref()
        .is_some_and(|factory| unsafe { factory.IsCurrent() }.as_bool())
}

fn refresh(enumeration: &mut Enumeration) -> Option<Vec<AdapterIdentity>> {
    enumeration.factory = None;
    let identity = match unsafe { CreateDXGIFactory1::<IDXGIFactory1>() } {
        Ok(created) => {
            let identity = gpu_identity(&created);
            enumeration.factory = Some(created);
            identity
        }
        Err(source) => {
            error!(
                "Failed to create DXGIFactory1 [0x{:08X}]",
                hresult_code(&source)
            );
            None
        }
    };
    std::mem::replace(&mut enumeration.identity, identity)
}

pub fn needs_encoder_reenumeration() -> bool {
    let mut enumeration = ENUMERATION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    if factory_is_current(&enumeration) {
        return false;
    }

    let previous = refresh(&mut enumeration);
    if probe_result_still_valid(previous.as_deref(), enumeration.identity.as_deref()) {
        info!(
            "Display adapters were reenumerated without a GPU, driver or output change, the encoder probe result stays valid"
        );
        return false;
    }

    info!("Encoder reenumeration is required");
    if previous.is_some() {
        info!(
            "GPU identity changed from {previous:?} to {:?}",
            enumeration.identity
        );
    }
    true
}

pub fn mark_encoders_enumerated() {
    let mut enumeration = ENUMERATION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    if !factory_is_current(&enumeration) {
        refresh(&mut enumeration);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn radeon_890m(driver_version: i64, color_space: i32) -> AdapterIdentity {
        AdapterIdentity {
            luid: (0x1_2345, 0),
            vendor_id: 0x1002,
            device_id: 0x150E,
            sub_sys_id: 0,
            revision: 0,
            driver_version,
            outputs: vec![OutputIdentity {
                device_name: "\\\\.\\DISPLAY1".to_owned(),
                primary: true,
                color_space,
                bits_per_color: 8,
            }],
        }
    }

    #[test]
    fn first_call_requests_reenumeration_and_the_next_does_not() {
        assert!(needs_encoder_reenumeration());
        assert!(!needs_encoder_reenumeration());
        mark_encoders_enumerated();
        assert!(!needs_encoder_reenumeration());
    }

    #[test]
    fn the_same_gpu_driver_and_outputs_keep_the_probe_result() {
        let before = [radeon_890m(7, 0)];
        let after = [radeon_890m(7, 0)];
        assert!(probe_result_still_valid(Some(&before), Some(&after)));
    }

    #[test]
    fn a_driver_output_or_adapter_change_requires_a_new_probe() {
        let before = [radeon_890m(7, 0)];
        assert!(!probe_result_still_valid(
            Some(&before),
            Some(&[radeon_890m(8, 0)])
        ));
        assert!(!probe_result_still_valid(
            Some(&before),
            Some(&[radeon_890m(7, 12)])
        ));
        let mut restarted = radeon_890m(7, 0);
        restarted.luid = (0x9_9999, 0);
        assert!(!probe_result_still_valid(Some(&before), Some(&[restarted])));
        let mut moved = radeon_890m(7, 0);
        moved.outputs[0].primary = false;
        assert!(!probe_result_still_valid(Some(&before), Some(&[moved])));
        assert!(!probe_result_still_valid(
            Some(&before),
            Some(&[radeon_890m(7, 0), radeon_890m(7, 0)])
        ));
    }

    #[test]
    fn an_unknown_state_requires_a_new_probe() {
        let known = [radeon_890m(7, 0)];
        assert!(!probe_result_still_valid(None, Some(&known)));
        assert!(!probe_result_still_valid(Some(&known), None));
        assert!(!probe_result_still_valid(None, None));
    }

    #[test]
    fn this_pc_reports_an_adapter_that_owns_an_output() {
        let factory = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }.expect("DXGI factory");
        let Some(identity) = gpu_identity(&factory) else {
            eprintln!("no output is attached to the desktop, skipping");
            return;
        };
        assert!(identity.iter().all(|adapter| !adapter.outputs.is_empty()));
        assert_eq!(gpu_identity(&factory), Some(identity));
    }
}
