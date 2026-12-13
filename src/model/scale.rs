//! Value scales shared by the MIDI (CC 0..127), SysEx and BLE paths.
//!
//! The app model stores every parameter as a MIDI CC value because control goes out
//! over MIDI. Values read back from the mixer (SysEx dump or BLE) are converted with
//! the functions here, so all sources land on the same CC for the same mixer state.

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

/// Inverse of [`level_db_to_cc`]: CC 0 = off (-inf).
pub fn cc_to_level_db(cc: u8) -> f32 {
    if cc == 0 {
        return f32::NEG_INFINITY;
    }
    LEVEL_DB_MIN + (cc.min(127) - 1) as f32 / 126.0 * (LEVEL_DB_MAX - LEVEL_DB_MIN)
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

/// Inverse of [`fader_pos_to_db`]: nearest fader position for a level in dB.
pub fn db_to_fader_pos(db: f32) -> u8 {
    if db == f32::NEG_INFINITY {
        return 0;
    }
    let db = db.clamp(-90.0, LEVEL_DB_MAX);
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

/// CC level/send value → fader position.
pub fn cc_to_fader_pos(cc: u8) -> u8 {
    db_to_fader_pos(cc_to_level_db(cc))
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
        assert_eq!(cc_to_fader_pos(0), 0);
        assert_eq!(cc_to_fader_pos(127), 255);
        // Above -30 dB the fader law is finer than the CC scale: exact round trip.
        for cc in 1..=127u8 {
            let back = level_db_to_cc(fader_pos_to_db(cc_to_fader_pos(cc)));
            if cc_to_level_db(cc) >= -30.0 {
                assert_eq!(back, cc, "cc {}", cc);
            } else {
                assert!(back.abs_diff(cc) <= 2, "cc {} → {}", cc, back);
            }
        }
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
