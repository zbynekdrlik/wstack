//! A Vulkan device on the card: one queue that copies and one that encodes.

#![allow(unsafe_code)] // Vulkan has no other way in

use card_encode::vulkan::Requirements;
use card_share::vulkan::ash::{self, vk};
use card_share::vulkan::{CardDevice, REQUIRED_EXTENSIONS};

use super::{Error, because};

const CANNOT: &str = "the graphics card cannot be used";

/// The first card of the machine that encodes, one of its own before one inside the processor: a
/// share is only read on the card it is on, and pictures are drawn on such a one.
///
/// [`run`](super::run) has its own. This is for what an application does with the card besides, such
/// as reading another share. Each encoder needs a `Gpu` to itself.
///
/// It is never destroyed: the crates that use it ask that it outlives everything made with it, and
/// the program ends with it.
pub struct Gpu {
    pub instance: ash::Instance,
    pub physical: vk::PhysicalDevice,
    pub device: ash::Device,
    /// The family of the queue that copies; its queue 0 is there, for one thread.
    pub family: u32,
    pub name: String,
    _entry: ash::Entry,
}

impl Gpu {
    /// # Errors
    ///
    /// With every card's reason, when none can be used.
    pub fn open() -> Result<Self, Error> {
        // SAFETY: the system's Vulkan loader, nothing else is loaded under that name.
        let entry = unsafe { ash::Entry::load() }
            .map_err(because(format!("{CANNOT}: no Vulkan (libvulkan.so.1)")))?;
        let app = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_2);
        let info = vk::InstanceCreateInfo::default().application_info(&app);
        // SAFETY: `info` lives through the call.
        let instance = unsafe { entry.create_instance(&info, None) }
            .map_err(because(format!("{CANNOT}: no Vulkan driver")))?;
        // SAFETY: a live instance.
        let mut cards = unsafe { instance.enumerate_physical_devices() }
            .map_err(because(format!("{CANNOT}: the driver lists none")))?;
        // SAFETY: the cards belong to the instance.
        let kind = |card| unsafe { instance.get_physical_device_properties(card) }.device_type;
        cards.sort_by_key(|&card| kind(card) != vk::PhysicalDeviceType::DISCRETE_GPU);
        let mut reasons = Vec::new();
        for physical in cards {
            // SAFETY: the card belongs to the instance.
            let properties = unsafe { instance.get_physical_device_properties(physical) };
            let name = properties
                .device_name_as_c_str()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            // SAFETY: as above; the instance is of the system's loader.
            let needs = unsafe { Requirements::of(&instance, physical) };
            let made = needs
                .map_err(|e| Error(e.to_string()))
                .and_then(|needs| make(&instance, physical, &needs));
            match made {
                Ok((device, family)) => {
                    return Ok(Self {
                        instance,
                        physical,
                        device,
                        family,
                        name,
                        _entry: entry,
                    });
                }
                Err(e) => reasons.push(format!("{name}: {e}")),
            }
        }
        if reasons.is_empty() {
            reasons.push("the machine has none".into());
        }
        Err(Error(format!("{CANNOT}: {}", reasons.join("; "))))
    }

    /// For reading and writing shares.
    ///
    /// # Errors
    ///
    /// When the card cannot do that.
    pub fn card(&self) -> Result<CardDevice, Error> {
        // SAFETY: made in `make` with what it asks for, and never destroyed.
        unsafe { CardDevice::new(&self.instance, self.physical, &self.device) }
            .map_err(because("the graphics card cannot share pictures"))
    }
}

fn make(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    needs: &Requirements,
) -> Result<(ash::Device, u32), Error> {
    if needs.copy_family == needs.encode_family {
        return Err(Error("its encoder has no queue of its own".into()));
    }
    let queue = |family| {
        vk::DeviceQueueCreateInfo::default()
            .queue_family_index(family)
            .queue_priorities(&[1.0])
    };
    let queues = [queue(needs.copy_family), queue(needs.encode_family)];
    let extensions: Vec<_> = needs
        .extensions
        .iter()
        .chain(&REQUIRED_EXTENSIONS)
        .map(|e| e.as_ptr())
        .collect();
    let mut timeline =
        vk::PhysicalDeviceTimelineSemaphoreFeatures::default().timeline_semaphore(true);
    let mut sync = vk::PhysicalDeviceSynchronization2Features::default().synchronization2(true);
    let mut ycbcr =
        vk::PhysicalDeviceSamplerYcbcrConversionFeatures::default().sampler_ycbcr_conversion(true);
    let mut full =
        vk::PhysicalDeviceYcbcr2Plane444FormatsFeaturesEXT::default().ycbcr2plane444_formats(true);
    let info = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queues)
        .enabled_extension_names(&extensions)
        .push_next(&mut timeline)
        .push_next(&mut sync)
        .push_next(&mut ycbcr)
        .push_next(&mut full);
    // SAFETY: the card belongs to the instance, and `info` lives through the call.
    let device = unsafe { instance.create_device(physical, &info, None) }
        .map_err(because("vkCreateDevice"))?;
    Ok((device, needs.copy_family))
}
