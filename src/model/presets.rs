//! Input channel presets: starting points for common sources, applied as ordinary
//! low cut, compressor and EQ changes.

use std::fmt;

use super::channels::Channel;
use super::message::InterfaceMessage;
use super::scale::{lowcut_hz_to_cc, range_to_cc, EQ_DB_MAX, EQ_DB_MIN};

pub struct InputPreset {
    pub name: &'static str,
    /// Low cut frequency in Hz; `None` switches the low cut off.
    pub low_cut_hz: Option<f32>,
    /// Compressor amount in percent.
    pub compressor: u8,
    /// EQ gain in dB for the Low, Low Mid, High Mid and High bands.
    pub eq_db: [f32; 4],
}

pub const INPUT_PRESETS: [InputPreset; 7] = [
    InputPreset {
        name: "Flat",
        low_cut_hz: None,
        compressor: 0,
        eq_db: [0.0; 4],
    },
    InputPreset {
        name: "Vocal (dynamic mic)",
        low_cut_hz: Some(100.0),
        compressor: 40,
        eq_db: [-2.0, -2.0, 3.0, 2.0],
    },
    InputPreset {
        name: "Vocal (condenser mic)",
        low_cut_hz: Some(80.0),
        compressor: 30,
        eq_db: [-1.0, -2.0, 1.0, 3.0],
    },
    InputPreset {
        name: "Acoustic guitar",
        low_cut_hz: Some(80.0),
        compressor: 25,
        eq_db: [-3.0, -1.0, 1.0, 2.0],
    },
    InputPreset {
        name: "Electric guitar",
        low_cut_hz: Some(80.0),
        compressor: 20,
        eq_db: [0.0, -2.0, 2.0, 0.0],
    },
    InputPreset {
        name: "Bass",
        low_cut_hz: None,
        compressor: 40,
        eq_db: [3.0, -2.0, 1.0, 0.0],
    },
    InputPreset {
        name: "Kick drum",
        low_cut_hz: Some(40.0),
        compressor: 30,
        eq_db: [4.0, -4.0, 2.0, 0.0],
    },
];

impl InputPreset {
    /// The parameter changes that apply this preset to `channel` (controls the
    /// channel doesn't have are left out).
    pub fn messages(&self, channel: &Channel) -> Vec<InterfaceMessage> {
        let ch = channel.id;
        let mut out = Vec::new();
        if channel.has_low_cut() {
            let cc = self.low_cut_hz.map(|hz| lowcut_hz_to_cc(hz).max(1)).unwrap_or(0);
            out.push(InterfaceMessage::LowCut(ch, cc));
        }
        if channel.has_compressor() {
            out.push(InterfaceMessage::Compressor(ch, self.compressor.min(100)));
        }
        let eq = self.eq_db.map(|db| range_to_cc(db, EQ_DB_MIN, EQ_DB_MAX));
        out.extend([
            InterfaceMessage::EqLow(ch, eq[0]),
            InterfaceMessage::EqLowMid(ch, eq[1]),
            InterfaceMessage::EqHiMid(ch, eq[2]),
            InterfaceMessage::EqHi(ch, eq[3]),
        ]);
        out
    }
}

/// A preset entry for pick lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresetChoice(pub usize);

impl PresetChoice {
    pub fn all() -> Vec<PresetChoice> {
        (0..INPUT_PRESETS.len()).map(PresetChoice).collect()
    }
}

impl fmt::Display for PresetChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(INPUT_PRESETS[self.0].name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::flow8::FLOW8Controller;

    #[test]
    fn preset_messages() {
        let c = FLOW8Controller::new();
        let vocal = &INPUT_PRESETS[1];
        let msgs = vocal.messages(&c.channels[0]);
        assert_eq!(msgs.len(), 6);
        assert!(matches!(msgs[0], InterfaceMessage::LowCut(0, cc) if cc == lowcut_hz_to_cc(100.0)));
        assert!(matches!(msgs[1], InterfaceMessage::Compressor(0, 40)));
        assert!(matches!(msgs[4], InterfaceMessage::EqHiMid(0, cc) if cc > 64));

        // USB/BT has no low cut or compressor: EQ only.
        let usb = c.channels.iter().find(|ch| !ch.has_compressor()).unwrap();
        assert_eq!(vocal.messages(usb).len(), 4);

        // "Flat" switches the low cut off and centres the EQ.
        let flat = INPUT_PRESETS[0].messages(&c.channels[0]);
        assert!(matches!(flat[0], InterfaceMessage::LowCut(0, 0)));
        assert!(matches!(flat[2], InterfaceMessage::EqLow(0, 64)));
    }
}
