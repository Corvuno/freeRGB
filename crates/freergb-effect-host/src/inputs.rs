//! Effect API 2: permission-checked snapshots of sound, screen and temperatures.
//!
//! The guest still has no imports. For every permission it exports one function
//! that returns the address of a buffer in its own memory, and the host fills
//! that buffer before each frame. A guest therefore never calls into the host
//! and can read nothing that its package does not declare.
use base64::{engine::general_purpose::STANDARD, Engine as _};
use freergb_core::{audio::BANDS, AudioFeatures, Rgb, ScreenFrame, Temperatures};
use freergb_effects::EffectContext;
use serde::{Deserialize, Serialize};
use std::sync::{Mutex, PoisonError};

/// Newest effect API this host runs.
pub const MAX_API: u32 = 2;
/// Largest screen picture handed to a guest.
pub const SCREEN_W: usize = 64;
pub const SCREEN_H: usize = 36;

const AUDIO_BYTES: usize = 4 * (2 + BANDS);
const SCREEN_HEADER: usize = 4;
const SCREEN_BYTES: usize = SCREEN_HEADER + SCREEN_W * SCREEN_H * 3;
const TEMPERATURE_BYTES: usize = 4 * 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    /// Loudness and eight frequency bands, never the recording itself.
    Audio,
    /// A picture of the screen of at most 64 x 36 pixels.
    Screen,
    /// The hottest value each for processor, graphics card, coolant and drives.
    Sensors,
}

impl Permission {
    pub const ALL: [Self; 3] = [Self::Audio, Self::Screen, Self::Sensors];

    pub fn name(self) -> &'static str {
        match self {
            Self::Audio => "audio",
            Self::Screen => "screen",
            Self::Sensors => "sensors",
        }
    }
    /// Guest function that returns the address of the input buffer.
    pub fn export(self) -> &'static str {
        match self {
            Self::Audio => "audio_input",
            Self::Screen => "screen_input",
            Self::Sensors => "sensor_input",
        }
    }
    /// Size of the input buffer in guest memory.
    pub fn bytes(self) -> usize {
        match self {
            Self::Audio => AUDIO_BYTES,
            Self::Screen => SCREEN_BYTES,
            Self::Sensors => TEMPERATURE_BYTES,
        }
    }
    /// Parses package metadata. Unknown names, duplicates, unknown APIs and
    /// permissions on API 1 are errors.
    pub fn parse(api: u32, names: &[String]) -> Result<Vec<Self>, String> {
        if !(1..=MAX_API).contains(&api) {
            return Err("Unsupported effect API version".into());
        }
        if api == 1 && !names.is_empty() {
            return Err("Effect API 1 has no permissions".into());
        }
        let mut permissions = Vec::new();
        for name in names {
            let permission = Self::ALL
                .into_iter()
                .find(|p| p.name() == name)
                .ok_or("Unknown effect permission")?;
            if permissions.contains(&permission) {
                return Err("Duplicate effect permission".into());
            }
            permissions.push(permission);
        }
        Ok(permissions)
    }
}

/// What a package asks of the host.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contract {
    pub api: u32,
    pub permissions: Vec<Permission>,
}
impl Default for Contract {
    fn default() -> Self {
        Self {
            api: 1,
            permissions: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Picture {
    width: usize,
    height: usize,
    /// Base64 of packed RGB rows.
    rgb: String,
}

/// One frame's inputs. A missing part is either not permitted or unavailable.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inputs {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<AudioFeatures>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<Picture>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperatures: Option<Temperatures>,
}

fn latest<T: Clone>(shared: &Mutex<T>) -> T {
    shared
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

impl Picture {
    fn new(frame: &ScreenFrame) -> Option<Self> {
        if frame.width == 0 || frame.height == 0 || frame.pixels.len() != frame.width * frame.height
        {
            return None;
        }
        let (width, height) = (frame.width.min(SCREEN_W), frame.height.min(SCREEN_H));
        let mut rgb = Vec::with_capacity(width * height * 3);
        for y in 0..height {
            for x in 0..width {
                let Rgb { r, g, b } =
                    frame.pixels[y * frame.height / height * frame.width + x * frame.width / width];
                rgb.extend_from_slice(&[r, g, b]);
            }
        }
        Some(Self {
            width,
            height,
            rgb: STANDARD.encode(rgb),
        })
    }
}

impl Inputs {
    /// Copies only what `permissions` allow out of the shared captures.
    pub fn collect(context: &EffectContext, permissions: &[Permission]) -> Self {
        let mut inputs = Self::default();
        for permission in permissions {
            match permission {
                Permission::Audio => {
                    inputs.audio = context.audio.as_deref().map(latest).map(|mut audio| {
                        // NaN has no JSON form and would stop the effect.
                        for value in audio.bands.iter_mut().chain([&mut audio.level]) {
                            if !value.is_finite() {
                                *value = 0.0;
                            }
                        }
                        audio
                    });
                }
                Permission::Screen => {
                    inputs.screen = context.screen.as_deref().and_then(|shared| {
                        Picture::new(&shared.lock().unwrap_or_else(PoisonError::into_inner))
                    });
                }
                Permission::Sensors => {
                    inputs.temperatures = context.temperatures.as_deref().map(latest);
                }
            }
        }
        inputs
    }

    /// The exact bytes the guest finds in its buffer (little endian).
    pub(crate) fn encode(&self, permission: Permission) -> Result<Vec<u8>, String> {
        let mut bytes = Vec::with_capacity(permission.bytes());
        match permission {
            Permission::Audio => {
                let audio = self.audio.unwrap_or_default();
                let available = if self.audio.is_some() { 1.0 } else { 0.0 };
                for value in [available, audio.level].into_iter().chain(audio.bands) {
                    bytes.extend_from_slice(&value.clamp(0.0, 1.0).to_le_bytes());
                }
            }
            Permission::Screen => {
                if let Some(picture) = &self.screen {
                    let rgb = STANDARD.decode(&picture.rgb).map_err(|e| e.to_string())?;
                    if !(1..=SCREEN_W).contains(&picture.width)
                        || !(1..=SCREEN_H).contains(&picture.height)
                        || rgb.len() != picture.width * picture.height * 3
                    {
                        return Err("Invalid screen picture".into());
                    }
                    bytes.extend_from_slice(&[1, picture.width as u8, picture.height as u8, 0]);
                    bytes.extend_from_slice(&rgb);
                }
                // Clears what an earlier, larger picture left behind.
                bytes.resize(SCREEN_BYTES, 0);
            }
            Permission::Sensors => {
                let t = self.temperatures.unwrap_or_default();
                for value in [t.cpu, t.gpu, t.liquid, t.storage] {
                    bytes.extend_from_slice(&value.unwrap_or(f32::NAN).to_le_bytes());
                }
            }
        }
        debug_assert_eq!(bytes.len(), permission.bytes());
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| (*n).to_owned()).collect()
    }

    #[test]
    fn permissions_fail_closed() {
        assert_eq!(Permission::parse(1, &[]), Ok(vec![]));
        assert_eq!(
            Permission::parse(2, &names(&["screen", "audio", "sensors"])),
            Ok(vec![
                Permission::Screen,
                Permission::Audio,
                Permission::Sensors
            ])
        );
        for (api, list) in [
            (1, &["audio"][..]),
            (2, &["microphone"]),
            (2, &["audio", "audio"]),
            (0, &[]),
            (3, &[]),
        ] {
            assert!(
                Permission::parse(api, &names(list)).is_err(),
                "{api} {list:?}"
            );
        }
    }

    #[test]
    fn collect_copies_only_permitted_sources() {
        let context = EffectContext {
            audio: Some(Arc::new(Mutex::new(AudioFeatures {
                level: 0.5,
                bands: [0.25; BANDS],
            }))),
            screen: Some(Arc::new(Mutex::new(ScreenFrame {
                width: 128,
                height: 72,
                pixels: vec![Rgb::RED; 128 * 72],
            }))),
            temperatures: Some(Arc::new(Mutex::new(Temperatures {
                cpu: Some(60.0),
                ..Default::default()
            }))),
        };
        assert_eq!(Inputs::collect(&context, &[]), Inputs::default());
        let audio = Inputs::collect(&context, &[Permission::Audio]);
        assert!(audio.audio.is_some() && audio.screen.is_none() && audio.temperatures.is_none());

        let all = Inputs::collect(&context, &Permission::ALL);
        // The wire form keeps everything the guest gets.
        let all: Inputs = serde_json::from_slice(&serde_json::to_vec(&all).unwrap()).unwrap();
        let screen = all.encode(Permission::Screen).unwrap();
        assert_eq!(screen[..7], [1, 64, 36, 0, 255, 0, 0]);
        let floats = |bytes: Vec<u8>| -> Vec<f32> {
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect()
        };
        assert_eq!(
            floats(all.encode(Permission::Audio).unwrap())[..3],
            [1.0, 0.5, 0.25]
        );
        let sensors = floats(all.encode(Permission::Sensors).unwrap());
        assert_eq!(sensors[0], 60.0);
        assert!(sensors[1..].iter().all(|v| v.is_nan()));
    }

    #[test]
    fn unavailable_and_malformed_inputs_are_harmless() {
        let none = Inputs::default();
        for permission in Permission::ALL {
            assert_eq!(none.encode(permission).unwrap().len(), permission.bytes());
        }
        assert!(none
            .encode(Permission::Audio)
            .unwrap()
            .iter()
            .all(|b| *b == 0));
        let context = EffectContext {
            audio: Some(Arc::new(Mutex::new(AudioFeatures {
                level: f32::NAN,
                bands: [9.0; BANDS],
            }))),
            ..Default::default()
        };
        let loud = Inputs::collect(&context, &[Permission::Audio]);
        let bytes = loud.encode(Permission::Audio).unwrap();
        assert_eq!(bytes[4..8], 0f32.to_le_bytes());
        assert_eq!(bytes[8..12], 1f32.to_le_bytes());
        let bad = Inputs {
            screen: Some(Picture {
                width: 65,
                height: 1,
                rgb: STANDARD.encode([0; 195]),
            }),
            ..Default::default()
        };
        assert!(bad.encode(Permission::Screen).is_err());
    }
}
