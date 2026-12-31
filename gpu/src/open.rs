/* BLOCK_HEADER_BEGIN =======================================================================
File    : open.rs
Updated : 2026-12-30

# Description
Which adapter is taken, how its device is opened and how the one device of the process is held.

# Notes and constraints
A software adapter is taken only for drawing, and only where there is no graphics card. Reads no
environment or settings: the caller says what it wants.
========================================================================= BLOCK_HEADER_END */

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use wgpu::{Backend, Backends, DeviceType};

use crate::error::Error;
use crate::gpu::Gpu;

// ============================================================
/// A graphics API that can be forced.
// ============================================================
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Api {
    Vulkan,
    Dx12,
    Metal,
}

impl Api {
    // ------------------------------------------------------------
    /// The API a user named: `vulkan`, `dx12` or `metal`.
    // ------------------------------------------------------------
    pub fn from_name(name: &str) -> Option<Api> {
        match name.to_ascii_lowercase().as_str() {
            "vulkan" => Some(Api::Vulkan),
            "dx12" => Some(Api::Dx12),
            "metal" => Some(Api::Metal),
            _ => None,
        }
    }

    fn backends(self) -> Backends {
        match self {
            Api::Vulkan => Backends::VULKAN,
            Api::Dx12 => Backends::DX12,
            Api::Metal => Backends::METAL,
        }
    }
}

impl fmt::Display for Api {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Api::Vulkan => "Vulkan",
            Api::Dx12 => "DirectX 12",
            Api::Metal => "Metal",
        })
    }
}

// ============================================================
/// What the device is wanted for.
// ============================================================
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// Results that are kept. Only a graphics card will do.
    Computing,
    /// Pictures. A software adapter will do where there is no graphics card.
    Drawing,
}

// ============================================================
/// How the device shall be opened.
// ============================================================
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wanted {
    // ----------------------------------------------------------------------
    /// The API to force, or none to take what the computer has.
    // ----------------------------------------------------------------------
    pub api: Option<Api>,

    // ------------------------------------------------------------
    /// Whether to turn on ray tracing where the card has it.
    // ------------------------------------------------------------
    pub ray_tracing: bool,

    // ----------------------------------------------------------------------
    /// Takes a processor in place of the card, as on a computer without
    /// one. Only drawing gets it.
    // ----------------------------------------------------------------------
    pub software: bool,
}

impl Default for Wanted {
    fn default() -> Self {
        Wanted {
            api: None,
            ray_tracing: true,
            software: false,
        }
    }
}

// ============================================================
/// What was opened.
// ============================================================
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    // ------------------------------------------------------------
    /// The name the adapter gives itself.
    // ------------------------------------------------------------
    pub name: String,

    // ------------------------------------------------------------
    /// The API in use.
    // ------------------------------------------------------------
    pub api: Api,

    // --------------------------------------------------------------------------------
    /// Whether a processor plays the card. It is slow; say so to the user.
    // --------------------------------------------------------------------------------
    pub software: bool,

    // ------------------------------------------------------------
    /// Whether ray queries can be used in shaders.
    // ------------------------------------------------------------
    pub ray_tracing: bool,
}

// ------------------------------------------------------------
/// The device of the process.
// ------------------------------------------------------------
static HELD: Mutex<Option<Arc<Gpu>>> = Mutex::new(None);

// ------------------------------------------------------------
/// The device of the process, opened on the first call.
///
/// A new one is opened when the held one is gone, or when `wanted` differs from what it was opened
/// with; who still holds the old one keeps it until they let go.
// ------------------------------------------------------------
pub fn open(purpose: Purpose, wanted: Wanted) -> Result<Arc<Gpu>, Error> {
    let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);

    if let Some(gpu) = held.as_ref() {
        let fits =
            gpu.wanted() == wanted && !(purpose == Purpose::Computing && gpu.info().software);
        if fits && !gpu.is_lost() {
            gpu.forget_refused();
            return Ok(gpu.clone());
        }
    }

    let gpu = Arc::new(create(purpose, wanted)?);
    *held = Some(gpu.clone());
    Ok(gpu)
}

// --------------------------------------------------------------------------------
/// The device of the process if one is open and usable; opens none. Waits
/// while another thread is opening one.
// --------------------------------------------------------------------------------
pub fn held() -> Option<Arc<Gpu>> {
    let held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    held.as_ref().filter(|gpu| !gpu.is_lost()).cloned()
}

fn create(purpose: Purpose, wanted: Wanted) -> Result<Gpu, Error> {
    let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    descriptor.backends = wanted.api.map_or(
        Backends::VULKAN | Backends::DX12 | Backends::METAL,
        Api::backends,
    );
    let backends = descriptor.backends;
    let instance = wgpu::Instance::new(descriptor);
    let mut adapters = pollster::block_on(instance.enumerate_adapters(backends));

    if wanted.software {
        adapters.retain(|adapter| adapter.get_info().device_type == DeviceType::Cpu);
    }

    if adapters.is_empty() {
        return Err(wanted.api.map_or_else(|| none_for(purpose), Error::NoApi));
    }

    let cards: Vec<(DeviceType, Backend)> = adapters
        .iter()
        .map(wgpu::Adapter::get_info)
        .map(|info| (info.device_type, info.backend))
        .collect();
    let chosen = choose(&cards, purpose).ok_or_else(|| none_for(purpose))?;
    Gpu::new(instance, adapters.swap_remove(chosen), wanted)
}

fn none_for(purpose: Purpose) -> Error {
    match purpose {
        Purpose::Computing => Error::NoGraphicsCard,
        Purpose::Drawing => Error::NoAdapter,
    }
}

// ----------------------------------------------------------------------
/// The best of the adapters: by kind of card first, then by API.
// ----------------------------------------------------------------------
fn choose(cards: &[(DeviceType, Backend)], purpose: Purpose) -> Option<usize> {
    let kind = |device: DeviceType| match device {
        DeviceType::DiscreteGpu => 0,
        DeviceType::IntegratedGpu => 1,
        DeviceType::VirtualGpu => 2,
        DeviceType::Other => 3,
        DeviceType::Cpu => 4,
    };
    let api = |backend: Backend| match backend {
        Backend::Vulkan => 0,
        Backend::Metal => 1,
        Backend::Dx12 => 2,
        _ => 3,
    };
    (0..cards.len())
        .filter(|&at| purpose == Purpose::Drawing || cards[at].0 != DeviceType::Cpu)
        .min_by_key(|&at| (kind(cards[at].0), api(cards[at].1)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skip;

    #[test]
    fn software_is_for_drawing_without_a_card_only() {
        let software = [(DeviceType::Cpu, Backend::Dx12)];
        assert_eq!(choose(&software, Purpose::Computing), None);
        assert_eq!(choose(&software, Purpose::Drawing), Some(0));

        let both = [
            (DeviceType::Cpu, Backend::Vulkan),
            (DeviceType::IntegratedGpu, Backend::Dx12),
        ];
        assert_eq!(choose(&both, Purpose::Drawing), Some(1));
    }

    #[test]
    fn the_stronger_card_wins_and_then_vulkan() {
        let cards = [
            (DeviceType::IntegratedGpu, Backend::Vulkan),
            (DeviceType::DiscreteGpu, Backend::Dx12),
            (DeviceType::DiscreteGpu, Backend::Vulkan),
        ];
        assert_eq!(choose(&cards, Purpose::Computing), Some(2));
        assert_eq!(choose(&cards[..2], Purpose::Computing), Some(1));
    }

    // ----------------------------------------------------------------------
    /// Opens the software adapter the computer has, if it has one, as a
    /// computer without a card would.
    // ----------------------------------------------------------------------
    #[test]
    fn a_software_adapter_opens_for_drawing() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapters =
            pollster::block_on(instance.enumerate_adapters(Backends::VULKAN | Backends::DX12));
        let Some(adapter) = adapters
            .into_iter()
            .find(|adapter| adapter.get_info().device_type == DeviceType::Cpu)
        else {
            // Windows always has one; elsewhere it has to be installed.
            if cfg!(windows) {
                skip::missing(&"no software adapter");
            }
            return;
        };

        let gpu =
            Gpu::new(instance, adapter, Wanted::default()).expect("the software adapter opens");
        assert!(gpu.info().software);
        let held = gpu
            .upload("held", &[1, 2, 3, 4, 5], wgpu::BufferUsages::COPY_SRC)
            .expect("upload");
        assert_eq!(gpu.read(&held).expect("read"), [1, 2, 3, 4, 5, 0, 0, 0]);
        eprintln!(
            "software adapter opened: {} ({})",
            gpu.info().name,
            gpu.info().api
        );
    }
}
