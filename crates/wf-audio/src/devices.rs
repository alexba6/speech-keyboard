use cpal::traits::{DeviceTrait, HostTrait};

use crate::error::{AudioError, AudioResult};

/// Périphérique d'entrée énuméré, tel qu'affiché dans les réglages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputDevice {
    pub name: String,
    pub is_default: bool,
}

/// Énumère les périphériques d'entrée disponibles sur l'hôte audio par défaut.
/// Un périphérique dont le nom est illisible est ignoré plutôt que de faire
/// échouer l'énumération entière.
pub fn list_input_devices() -> AudioResult<Vec<InputDevice>> {
    let host = cpal::default_host();
    let default_name = host
        .default_input_device()
        .and_then(|device| device.description().ok())
        .map(|description| description.name().to_string());

    let devices = host.input_devices().map_err(AudioError::Cpal)?;
    let mut result = Vec::new();
    for device in devices {
        let Ok(description) = device.description() else {
            continue;
        };
        let name = description.name().to_string();
        let is_default = default_name.as_deref() == Some(name.as_str());
        result.push(InputDevice { name, is_default });
    }
    Ok(result)
}

/// Résout le périphérique d'entrée à ouvrir : celui configuré par son nom
/// (section `audio.device` du TOML), ou le périphérique par défaut du
/// système si aucun n'est configuré.
pub(crate) fn resolve_device(name: Option<&str>) -> AudioResult<cpal::Device> {
    let host = cpal::default_host();
    match name {
        None => host.default_input_device().ok_or(AudioError::NoInputDevice),
        Some(wanted) => host
            .input_devices()
            .map_err(AudioError::Cpal)?
            .find(|device| {
                device
                    .description()
                    .map(|description| description.name() == wanted)
                    .unwrap_or(false)
            })
            .ok_or_else(|| AudioError::DeviceNotFound(wanted.to_string())),
    }
}
