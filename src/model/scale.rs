//! Value scales shared by the MIDI (CC 0..127), SysEx and BLE paths.
//!
//! The app model stores levels and sends as fader positions (0..255, the mixer's own
//! resolution, see [`fader_pos_to_db`]) and every other parameter as a MIDI CC value.
//! Values read back from the mixer (SysEx dump or BLE) and sent out over MIDI are
//! converted with the functions here, so all paths agree on the same mixer state.

/// Level / send range of the MIDI implementation chart (CC 1..127, CC 0 = off).
pub const LEVEL_DB_MIN: f32 = -70.0;
pub const LEVEL_DB_MAX: f32 = 10.0;
pub const GAIN_DB_MIN: f32 = -20.0;
pub const GAIN_DB_MAX: f32 = 60.0;
pub const EQ_DB_MIN: f32 = -15.0;
pub const EQ_DB_MAX: f32 = 15.0;
pub const PAN_MIN: f32 = -1.0;
pub const PAN_MAX: f32 = 1.0;
pub const LIMITER_DB_MIN: f32 = -30.0;
pub const LIMITER_DB_MAX: f32 = 0.0;
pub const LOWCUT_HZ_MIN: f32 = 20.0;
pub const LOWCUT_HZ_MAX: f32 = 600.0;

/// Level in dB → CC (linear dB over CC 1..127, anything below the floor → 0 = off).
pub fn level_db_to_cc(db: f32) -> u8 {
    if db < LEVEL_DB_MIN {
        return 0;
    }
    let clamped = db.clamp(LEVEL_DB_MIN, LEVEL_DB_MAX);
    let cc = 1.0 + ((clamped - LEVEL_DB_MIN) / (LEVEL_DB_MAX - LEVEL_DB_MIN)) * 126.0;
    cc.round().clamp(0.0, 127.0) as u8
}

/// Linear map of `value` in `min..=max` onto CC 0..127.
pub fn range_to_cc(value: f32, min: f32, max: f32) -> u8 {
    let clamped = value.clamp(min, max);
    let normalized = (clamped - min) / (max - min);
    (normalized * 127.0).round() as u8
}

/// Compressor amount 0..1 → app value 0..100 (%).
pub fn unit_to_percent(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 100.0).round() as u8
}

pub fn lowcut_hz_to_cc(hz: f32) -> u8 {
    range_to_cc(hz, LOWCUT_HZ_MIN, LOWCUT_HZ_MAX)
}

/// Inverse of [`range_to_cc`].
pub fn cc_to_range(cc: u8, min: f32, max: f32) -> f32 {
    min + cc.min(127) as f32 / 127.0 * (max - min)
}

/// App compressor value 0..100 (%) → amount 0..1.
pub fn percent_to_unit(percent: u8) -> f32 {
    percent.min(100) as f32 / 100.0
}

pub fn cc_to_lowcut_hz(cc: u8) -> u16 {
    cc_to_range(cc, LOWCUT_HZ_MIN, LOWCUT_HZ_MAX).round() as u16
}

/// Lowest level a fader position above 0 represents; anything below is off.
const FADER_DB_FLOOR: f32 = -90.0;

/// Inverse of [`fader_pos_to_db`]: nearest fader position for a level in dB.
pub fn db_to_fader_pos(db: f32) -> u8 {
    if db <= FADER_DB_FLOOR {
        return 0;
    }
    let db = db.min(LEVEL_DB_MAX);
    let f = if db >= -10.0 {
        (db + 30.0) / 40.0
    } else if db >= -30.0 {
        (db + 50.0) / 80.0
    } else if db >= -60.0 {
        (db + 70.0) / 160.0
    } else {
        (db + 90.0) / 480.0
    };
    (f * 255.0).round().clamp(1.0, 255.0) as u8
}

/// Fader position → CC level/send value (for MIDI).
pub fn fader_pos_to_cc(pos: u8) -> u8 {
    level_db_to_cc(fader_pos_to_db(pos))
}

/// Frequency range (Hz) of each channel EQ band: Low, Low-Mid, Hi-Mid, High.
pub const PEQ_BAND_RANGES: [(f32, f32); 4] =
    [(20.0, 200.0), (200.0, 1500.0), (1500.0, 8000.0), (8000.0, 18000.0)];
/// Highest Q byte offered by the UI (Q 20, the mixer's maximum).
pub const Q_BYTE_MAX: u8 = 111;
/// Lowest Q byte for a peaking band (Q 0.3); 0 is a shelf.
pub const Q_BYTE_MIN: u8 = 1;

/// EQ band frequency → slider position 0..255 (logarithmic within the band range).
pub fn peq_freq_to_slider(band: usize, hz: u16) -> u8 {
    let (min, max) = PEQ_BAND_RANGES[band.min(3)];
    let hz = (hz as f32).clamp(min, max);
    ((hz / min).ln() / (max / min).ln() * 255.0).round() as u8
}

pub fn slider_to_peq_freq(band: usize, pos: u8) -> u16 {
    let (min, max) = PEQ_BAND_RANGES[band.min(3)];
    (min * (max / min).powf(pos as f32 / 255.0)).round() as u16
}

/// Q factor from its one-byte encoding (0 = shelf).
pub fn q_from_byte(b: u8) -> f32 {
    match b {
        0 => 0.0,
        1..=101 => 0.3 + (b - 1) as f32 / 10.0,
        _ => b as f32 - 91.0,
    }
}

/// FLOW 8 fader law used by the BLE protocol for levels, sends and meters.
///
/// A one-byte position `p` (0..255) maps to dB in four linear segments; `p = 0` is
/// -inf, `p ≈ 191` is 0 dB and `p = 255` is +10 dB.
pub fn fader_pos_to_db(pos: u8) -> f32 {
    if pos == 0 {
        return f32::NEG_INFINITY;
    }
    let f = pos as f32 / 255.0;
    if f >= 0.5 {
        f * 40.0 - 30.0
    } else if f >= 0.25 {
        f * 80.0 - 50.0
    } else if f >= 0.0625 {
        f * 160.0 - 70.0
    } else {
        f * 480.0 - 90.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fader_law_reference_points() {
        assert_eq!(fader_pos_to_db(0), f32::NEG_INFINITY);
        assert!((fader_pos_to_db(1) - -88.12).abs() < 0.01);
        assert!((fader_pos_to_db(16) - -59.96).abs() < 0.01);
        assert!((fader_pos_to_db(64) - -29.92).abs() < 0.01);
        assert!((fader_pos_to_db(128) - -9.92).abs() < 0.01);
        assert!(fader_pos_to_db(191).abs() < 0.1);
        assert!((fader_pos_to_db(255) - 10.0).abs() < 0.001);
    }

    #[test]
    fn fader_law_inverse() {
        assert_eq!(db_to_fader_pos(f32::NEG_INFINITY), 0);
        for pos in 1..=255u8 {
            assert_eq!(db_to_fader_pos(fader_pos_to_db(pos)), pos);
        }
        assert_eq!(db_to_fader_pos(-95.0), 0);
        assert_eq!(fader_pos_to_cc(0), 0);
        assert_eq!(fader_pos_to_cc(255), 127);
        // MIDI CC is monotonic in the fader position.
        for pos in 1..=255u8 {
            assert!(fader_pos_to_cc(pos) >= fader_pos_to_cc(pos - 1));
        }
    }

    #[test]
    fn eq_band_scales() {
        assert_eq!(slider_to_peq_freq(0, 0), 20);
        assert_eq!(slider_to_peq_freq(3, 255), 18000);
        for (band, hz) in [(0, 100), (1, 500), (2, 2000), (3, 12000)] {
            let back = slider_to_peq_freq(band, peq_freq_to_slider(band, hz));
            assert!((back as f32 - hz as f32).abs() / (hz as f32) < 0.01, "{} → {}", hz, back);
        }
        assert_eq!(q_from_byte(0), 0.0);
        assert!((q_from_byte(6) - 0.8).abs() < 1e-5);
        assert!((q_from_byte(8) - 1.0).abs() < 1e-5);
        assert_eq!(q_from_byte(Q_BYTE_MAX), 20.0);
    }

    #[test]
    fn range_inverse() {
        for cc in 0..=127u8 {
            assert_eq!(range_to_cc(cc_to_range(cc, GAIN_DB_MIN, GAIN_DB_MAX), GAIN_DB_MIN, GAIN_DB_MAX), cc);
            assert_eq!(lowcut_hz_to_cc(cc_to_lowcut_hz(cc) as f32), cc);
        }
        assert_eq!(unit_to_percent(percent_to_unit(42)), 42);
    }

    #[test]
    fn level_cc_bounds() {
        assert_eq!(level_db_to_cc(f32::NEG_INFINITY), 0);
        assert_eq!(level_db_to_cc(-70.0), 1);
        assert_eq!(level_db_to_cc(10.0), 127);
        assert_eq!(level_db_to_cc(20.0), 127);
    }

    #[test]
    fn range_cc() {
        assert_eq!(range_to_cc(0.0, -1.0, 1.0), 64);
        assert_eq!(range_to_cc(-20.0, GAIN_DB_MIN, GAIN_DB_MAX), 0);
        assert_eq!(range_to_cc(60.0, GAIN_DB_MIN, GAIN_DB_MAX), 127);
        assert_eq!(lowcut_hz_to_cc(20.0), 0);
        assert_eq!(unit_to_percent(0.5), 50);
    }
}
