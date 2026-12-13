//! Applies decoded FLOW 8 BLE events (live changes, full state, meters) to the model.

use crate::model::channels::Channel;
use crate::model::flow8::FLOW8Controller;
use crate::model::scale::{
    lowcut_hz_to_cc, range_to_cc, unit_to_percent, EQ_DB_MAX,
    EQ_DB_MIN, GAIN_DB_MAX, GAIN_DB_MIN, LIMITER_DB_MAX, LIMITER_DB_MIN, PAN_MAX, PAN_MIN,
};
use crate::service::ble_protocol::{
    bus_index, Event, MixerState, T_METER_REQUEST, ID_FX1, ID_FX2, ID_MAIN, ID_MON1, ID_MON2, ID_PHONES, INPUT_COUNT,
};
use crate::{log, log_debug};

/// What the caller should do after an event was applied.
#[derive(Debug, PartialEq, Eq)]
pub enum FollowUp {
    None,
    /// The mixer state changed wholesale (e.g. snapshot loaded on the device).
    RequestState,
}

fn fx_value_cc(value: u8) -> u8 {
    (value as u16 * 127 / 100).min(127) as u8
}

fn input(c: &mut FLOW8Controller, id: u8) -> Option<&mut Channel> {
    if id < INPUT_COUNT {
        c.channels.get_mut(id as usize)
    } else {
        None
    }
}

fn fx_slot_index(id: u8) -> Option<usize> {
    match id {
        ID_FX1 => Some(0),
        ID_FX2 => Some(1),
        _ => None,
    }
}

fn mon_index(id: u8) -> Option<usize> {
    match id {
        ID_MON1 => Some(0),
        ID_MON2 => Some(1),
        _ => None,
    }
}

/// Returns true when the event changes a mixer parameter (as opposed to meters,
/// snapshot names or full-state replies).
pub fn is_parameter_event(ev: &Event) -> bool {
    !matches!(
        ev,
        Event::Meters { .. }
            | Event::MixerState(_)
            | Event::SnapshotList(_)
            | Event::SnapshotLoaded(_)
            | Event::SnapshotNamed { .. }
            | Event::SnapshotDeleted(_)
            | Event::HandshakeReply
            | Event::HandshakeHost { .. }
            | Event::Connection { .. }
            | Event::Other { .. }
    )
}

pub fn apply_event(c: &mut FLOW8Controller, ev: Event) -> FollowUp {
    match ev {
        Event::Level { id, dst, pos } => apply_level(c, id, dst, pos),
        Event::Mute { id, on } => {
            if let Some(ch) = input(c, id) {
                ch.is_muted = on;
                ch.mute_synced = true;
            } else if fx_slot_index(id).is_some() {
                c.fx_muted = on;
            } else {
                log_debug!("[LIVE] Mute for id 0x{:02X}: {}", id, on);
            }
        }
        Event::Solo { id, on } => {
            if let Some(ch) = input(c, id) {
                ch.is_soloed = on;
                ch.solo_synced = true;
            }
        }
        Event::Phase { id, on } => {
            if let Some(ch) = input(c, id) {
                ch.phase = on;
            }
        }
        Event::FxTempo { bpm } => c.fx_tempo = Some(bpm),
        Event::Phantom { id, on } => {
            if let Some(ch) = input(c, id) {
                ch.phantom_pwr.is_on = on;
                ch.phantom_synced = true;
            }
        }
        Event::Gain { id, db } => {
            if let Some(ch) = input(c, id) {
                ch.channel_strip.gain = range_to_cc(db, GAIN_DB_MIN, GAIN_DB_MAX);
                ch.channel_strip.gain_synced = true;
            }
        }
        Event::Pan { id, value } => {
            let cc = range_to_cc(value, PAN_MIN, PAN_MAX);
            if let Some(ch) = input(c, id) {
                ch.channel_strip.balance = cc;
                ch.channel_strip.balance_synced = true;
            } else if let Some(bus) = bus_index(id).and_then(|i| c.buses.get_mut(i)) {
                bus.bus_strip.balance = cc;
                bus.bus_strip.balance_synced = true;
            }
        }
        Event::Compressor { id, value } => {
            if let Some(ch) = input(c, id) {
                ch.channel_strip.compressor = unit_to_percent(value);
                ch.channel_strip.compressor_synced = true;
            }
        }
        Event::Limiter { id, db } => {
            if let Some(bus) = bus_index(id).and_then(|i| c.buses.get_mut(i)) {
                bus.bus_strip.limiter = range_to_cc(db, LIMITER_DB_MIN, LIMITER_DB_MAX);
                bus.bus_strip.limiter_synced = true;
            }
        }
        Event::LowCut { id, on, hz } => {
            if let Some(ch) = input(c, id) {
                ch.channel_strip.low_cut = if on { lowcut_hz_to_cc(hz as f32) } else { 0 };
                ch.channel_strip.low_cut_synced = true;
                ch.low_cut_hz = hz;
            }
        }
        Event::Peq {
            id,
            band,
            freq,
            q,
            gain_db,
        } => {
            if let Some(ch) = input(c, id) {
                if (band as usize) < 4 {
                    ch.peq_freq[band as usize] = freq;
                    ch.peq_q[band as usize] = q;
                }
                set_four_band(ch, band as usize, range_to_cc(gain_db, EQ_DB_MIN, EQ_DB_MAX));
            }
        }
        Event::Geq {
            id,
            band,
            freq,
            q,
            gain_db,
        } => {
            if let Some(bus) = bus_index(id).and_then(|i| c.buses.get_mut(i)) {
                if (band as usize) < 9 {
                    bus.geq_freq[band as usize] = freq;
                    bus.geq_q[band as usize] = q;
                }
                set_nine_band(bus, band as usize, range_to_cc(gain_db, EQ_DB_MIN, EQ_DB_MAX));
            }
        }
        Event::Label { id, icon, text } => {
            if let Some(ch) = input(c, id) {
                ch.name = text;
                ch.name_icon = icon;
                ch.name_synced = true;
            }
        }
        Event::FxSetup {
            id,
            values,
            routing,
        } => {
            if let Some(slot) = fx_slot_index(id).and_then(|i| c.fx_slots.get_mut(i)) {
                slot.param1 = fx_value_cc(values[0]);
                slot.param2 = if values[1] != 0 { 127 } else { 0 };
                slot.value3 = values[2];
                slot.routing = routing;
                slot.param1_synced = true;
                slot.param2_synced = true;
            }
        }
        Event::FxPreset { id, preset } => {
            if let Some(slot) = fx_slot_index(id).and_then(|i| c.fx_slots.get_mut(i)) {
                slot.preset = preset.min(15);
                slot.preset_synced = true;
            }
        }
        Event::Meters {
            values,
            gain_reduction,
        } => {
            if gain_reduction != c.meters.gain_reduction {
                log_debug!("[LIVE] Gain reduction {:016b}", gain_reduction);
            }
            c.meters.update(values, gain_reduction)
        }
        Event::MixerState(state) => {
            apply_mixer_state(c, &state);
            log!("[LIVE] Mixer state applied");
        }
        Event::SnapshotList(names) => {
            log!(
                "[LIVE] Snapshot names received ({} named)",
                names.iter().filter(|n| n.is_some()).count()
            );
            c.snapshot_names = names;
        }
        Event::SnapshotLoaded(slot) => {
            log!("[LIVE] Snapshot load reported by the mixer (raw slot {})", slot);
            return FollowUp::RequestState;
        }
        Event::SnapshotNamed { slot, name } => {
            log!("[LIVE] Snapshot {} named \"{}\"", slot as i16 + 1, name);
            if let Some(entry) = c.snapshot_names.get_mut(slot as usize) {
                *entry = Some(name).filter(|n| !n.is_empty());
            }
        }
        Event::SnapshotDeleted(slot) => {
            log!("[LIVE] Snapshot {} deleted", slot as i16 + 1);
            if let Some(entry) = c.snapshot_names.get_mut(slot as usize) {
                *entry = None;
            }
        }
        Event::HandshakeReply => {}
        Event::HandshakeHost {
            protocol_version,
            firmware_build,
            ..
        } => {
            log!(
                "[LIVE] Mixer firmware build {}, protocol {}",
                firmware_build,
                protocol_version
            );
            c.mixer_version = Some((firmware_build, protocol_version));
        }
        // Defined by the protocol, but the FLOW 8 has not been seen sending it.
        Event::Connection { id, sub, connected } => {
            log_debug!("[LIVE] Channel {} jack {} connected: {}", id + 1, sub, connected);
        }
        // The mixer's echo of our meter request.
        Event::Other {
            kind: T_METER_REQUEST,
            ..
        } => {}
        other => log_debug!("[LIVE] Unhandled event: {:?}", other),
    }
    FollowUp::None
}

/// Levels and sends are stored as fader positions, exactly as the mixer sends them.
fn apply_level(c: &mut FLOW8Controller, id: u8, dst: u8, pos: u8) {
    if let Some(ch) = input(c, id) {
        match dst {
            ID_MAIN => {
                ch.channel_strip.level = pos;
                ch.channel_strip.level_synced = true;
            }
            ID_MON1 => {
                ch.sends.mon1 = pos;
                ch.sends.mon1_synced = true;
            }
            ID_MON2 => {
                ch.sends.mon2 = pos;
                ch.sends.mon2_synced = true;
            }
            ID_FX1 => {
                ch.sends.fx1 = pos;
                ch.sends.fx1_synced = true;
            }
            ID_FX2 => {
                ch.sends.fx2 = pos;
                ch.sends.fx2_synced = true;
            }
            _ => log_debug!("[LIVE] Level ch{} → 0x{:02X}: {}", id, dst, pos),
        }
        return;
    }
    if id == ID_PHONES && dst == ID_PHONES {
        c.headphone_level = Some(pos);
        return;
    }
    if let (Some(slot), Some(mon)) = (fx_slot_index(id), mon_index(dst)) {
        if let Some(fx) = c.fx_slots.get_mut(slot) {
            fx.mon_sends[mon] = pos;
            return;
        }
    }
    if id == dst {
        if let Some(bus) = bus_index(id).and_then(|i| c.buses.get_mut(i)) {
            bus.bus_strip.level = pos;
            bus.bus_strip.level_synced = true;
            return;
        }
    }
    log_debug!("[LIVE] Level 0x{:02X} → 0x{:02X}: {}", id, dst, pos);
}

fn set_four_band(ch: &mut Channel, band: usize, cc: u8) {
    let eq = &mut ch.four_band_eq;
    match band {
        0 => {
            eq.low = cc;
            eq.low_synced = true;
        }
        1 => {
            eq.low_mid = cc;
            eq.low_mid_synced = true;
        }
        2 => {
            eq.hi_mid = cc;
            eq.hi_mid_synced = true;
        }
        3 => {
            eq.hi = cc;
            eq.hi_synced = true;
        }
        _ => {}
    }
}

fn set_nine_band(bus: &mut crate::model::channels::Bus, band: usize, cc: u8) {
    let eq = &mut bus.nine_band_eq;
    let slot = match band {
        0 => &mut eq.freq_62_hz,
        1 => &mut eq.freq_125_hz,
        2 => &mut eq.freq_250_hz,
        3 => &mut eq.freq_500_hz,
        4 => &mut eq.freq_1_khz,
        5 => &mut eq.freq_2_khz,
        6 => &mut eq.freq_4_khz,
        7 => &mut eq.freq_8_khz,
        8 => &mut eq.freq_16_khz,
        _ => return,
    };
    *slot = cc;
    eq.bands_synced[band] = true;
}

pub fn apply_mixer_state(c: &mut FLOW8Controller, s: &MixerState) {
    for i in &s.inputs {
        let Some(ch) = input(c, i.id) else { continue };
        ch.name = i.label.clone();
        ch.name_icon = i.label_icon;
        ch.name_synced = true;
        ch.is_muted = i.muted;
        ch.mute_synced = true;
        ch.is_soloed = i.solo;
        ch.solo_synced = true;
        if ch.has_phantom() {
            ch.phantom_pwr.is_on = i.phantom;
            ch.phantom_synced = true;
        }
        let has_gain = ch.has_gain();
        let has_comp = ch.has_compressor();
        let has_low_cut = ch.has_low_cut();
        let strip = &mut ch.channel_strip;
        if has_gain {
            strip.gain = range_to_cc(i.gain_db, GAIN_DB_MIN, GAIN_DB_MAX);
            strip.gain_synced = true;
        }
        if has_comp {
            strip.compressor = unit_to_percent(i.compressor);
            strip.compressor_synced = true;
        }
        if has_low_cut {
            strip.low_cut = if i.hpf_on {
                lowcut_hz_to_cc(i.hpf_hz as f32)
            } else {
                0
            };
            strip.low_cut_synced = true;
        }
        strip.balance = range_to_cc(i.balance, PAN_MIN, PAN_MAX);
        strip.balance_synced = true;
        ch.low_cut_hz = i.hpf_hz;
        ch.peq_freq = i.peq_freq;
        ch.peq_q = i.peq_q;
        ch.phase = i.phase;
        for (band, db) in i.peq_gain_db.iter().enumerate() {
            set_four_band(ch, band, range_to_cc(*db, EQ_DB_MIN, EQ_DB_MAX));
        }
    }

    for o in &s.outputs {
        for (idx, &cc) in o.input_levels.iter().enumerate() {
            let Some(ch) = c.channels.get_mut(idx) else { continue };
            match o.id {
                ID_MAIN => {
                    ch.channel_strip.level = cc;
                    ch.channel_strip.level_synced = true;
                }
                ID_MON1 => {
                    ch.sends.mon1 = cc;
                    ch.sends.mon1_synced = true;
                }
                ID_MON2 => {
                    ch.sends.mon2 = cc;
                    ch.sends.mon2_synced = true;
                }
                _ => {}
            }
        }
        let Some(bus) = bus_index(o.id).and_then(|i| c.buses.get_mut(i)) else {
            continue;
        };
        bus.bus_strip.level = o.volume;
        bus.bus_strip.level_synced = true;
        bus.geq_freq = o.geq_freq;
        bus.geq_q = o.geq_q;
        if bus.has_balance() {
            bus.bus_strip.balance = range_to_cc(o.pan, PAN_MIN, PAN_MAX);
            bus.bus_strip.balance_synced = true;
        }
        if bus.has_limiter() {
            bus.bus_strip.limiter = range_to_cc(o.limiter_db, LIMITER_DB_MIN, LIMITER_DB_MAX);
            bus.bus_strip.limiter_synced = true;
        }
        if bus.has_nine_band_eq() {
            for (band, db) in o.geq_gain_db.iter().enumerate() {
                set_nine_band(bus, band, range_to_cc(*db, EQ_DB_MIN, EQ_DB_MAX));
            }
        }
    }

    for fx in &s.fx {
        let Some(slot_idx) = fx_slot_index(fx.id) else { continue };
        for (idx, &cc) in fx.input_levels.iter().enumerate() {
            let Some(ch) = c.channels.get_mut(idx) else { continue };
            if slot_idx == 0 {
                ch.sends.fx1 = cc;
                ch.sends.fx1_synced = true;
            } else {
                ch.sends.fx2 = cc;
                ch.sends.fx2_synced = true;
            }
        }
        if let Some(bus) = bus_index(fx.id).and_then(|i| c.buses.get_mut(i)) {
            bus.bus_strip.level = fx.volume;
            bus.bus_strip.level_synced = true;
            bus.bus_strip.balance = range_to_cc(fx.pan, PAN_MIN, PAN_MAX);
        }
        if let Some(slot) = c.fx_slots.get_mut(slot_idx) {
            slot.preset = fx.preset.min(15);
            slot.param1 = fx_value_cc(fx.value1);
            slot.param2 = if fx.value2 != 0 { 127 } else { 0 };
            slot.value3 = fx.value3;
            slot.routing = [fx.enable_main, fx.enable_mon1, fx.enable_mon2];
            slot.mon_sends = fx.aux_levels;
            slot.mark_all_synced();
        }
    }
    if !s.fx.is_empty() {
        c.fx_muted = s.fx.iter().all(|f| f.muted);
    }
    c.headphone_level = Some(s.headphone_volume);
    c.fx_tempo = Some(s.fx_tempo);
    c.mixer_settings = Some(s.settings.clone());
    c.ble_state_known = true;
}
