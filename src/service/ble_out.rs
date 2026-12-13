//! Sends parameter changes to the FLOW 8 over Bluetooth.
//!
//! [`commands_for`] turns a UI message into protocol commands, reading the values
//! from the model *after* the message was applied. [`BleWriter`] sends them from a
//! background thread so slow GATT writes never block the UI; while a write is in
//! flight, newer values for the same control replace queued older ones.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use crate::model::channels::Channel;
use crate::model::flow8::FLOW8Controller;
use crate::model::message::InterfaceMessage;
use crate::model::scale::{
    cc_to_range, percent_to_unit, EQ_DB_MAX, EQ_DB_MIN,
    GAIN_DB_MAX, GAIN_DB_MIN, LIMITER_DB_MAX, LIMITER_DB_MIN, PAN_MAX, PAN_MIN,
};
use crate::service::ble::BleConnection;
use crate::service::ble_protocol::{
    Command, ID_FX1, ID_FX2, ID_MAIN, ID_MON1, ID_MON2,
};
use crate::{log_debug, log_warn};

/// Protocol ID of each entry in `FLOW8Controller::buses`.
const BUS_IDS: [u8; 5] = [ID_MAIN, ID_MON1, ID_MON2, ID_FX1, ID_FX2];
const FX_IDS: [u8; 2] = [ID_FX1, ID_FX2];

pub struct BleWriter {
    tx: Sender<Command>,
}

impl BleWriter {
    pub fn spawn(connection: Arc<Mutex<Option<BleConnection>>>) -> Self {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || run_writer(rx, connection));
        Self { tx }
    }

    pub fn send(&self, cmd: Command) {
        let _ = self.tx.send(cmd);
    }
}

fn run_writer(rx: Receiver<Command>, connection: Arc<Mutex<Option<BleConnection>>>) {
    while let Ok(first) = rx.recv() {
        let mut batch = vec![first];
        while let Ok(next) = rx.try_recv() {
            let key = next.coalesce_key();
            match batch
                .iter_mut()
                .find(|queued| key.is_some() && queued.coalesce_key() == key)
            {
                Some(queued) => *queued = next,
                None => batch.push(next),
            }
        }
        for cmd in batch {
            let result = match connection.lock() {
                Ok(guard) => match guard.as_ref() {
                    Some(conn) => conn.write(&cmd.encode()),
                    None => Err("not connected".to_string()),
                },
                Err(_) => return,
            };
            match result {
                Ok(()) => log_debug!("[BLE] Sent {:?}", cmd),
                Err(e) => log_warn!("[BLE] Sending {:?} failed: {}", cmd, e),
            }
        }
    }
}

/// Levels and sends are stored as fader positions, the mixer's own unit.
fn level_cmd(id: u8, dst: u8, pos: u8) -> Command {
    Command::Level { id, dst, pos }
}

fn eq_db(cc: u8) -> f32 {
    cc_to_range(cc, EQ_DB_MIN, EQ_DB_MAX)
}

/// Full state of one channel EQ band (gain, frequency and Q always go together).
fn peq_cmd(channel: &Channel, band: usize) -> Command {
    let eq = &channel.four_band_eq;
    let cc = [eq.low, eq.low_mid, eq.hi_mid, eq.hi][band];
    let (freq, q) = channel.peq_band(band);
    Command::Peq {
        id: channel.id,
        band: band as u8,
        freq,
        q,
        gain_db: eq_db(cc),
    }
}

/// Bluetooth commands for a UI message, read from the already-updated model.
///
/// `Some(commands)` (possibly empty) means Bluetooth handles the message; `None`
/// leaves it to MIDI (UI-only messages, or controls Bluetooth can't set).
pub fn commands_for(msg: &InterfaceMessage, c: &FLOW8Controller) -> Option<Vec<Command>> {
    use InterfaceMessage as M;
    let ch = |id: u8| c.channels.get(id as usize);
    let cmds = match *msg {
        M::Mute(id, _) => vec![Command::Mute {
            id,
            on: ch(id)?.is_muted,
        }],
        M::Solo(id, _) => vec![Command::Solo {
            id,
            on: ch(id)?.is_soloed,
        }],
        M::PhantomPower(id) => {
            let channel = ch(id)?;
            // A single click only arms the toggle; the second click switches.
            if channel.phantom_last_click.is_some() {
                vec![]
            } else {
                vec![Command::Phantom {
                    id,
                    on: channel.phantom_pwr.is_on,
                }]
            }
        }
        M::Gain(id, _) => vec![Command::Gain {
            id,
            db: cc_to_range(ch(id)?.channel_strip.gain, GAIN_DB_MIN, GAIN_DB_MAX),
        }],
        M::Level(id, _) => vec![level_cmd(id, ID_MAIN, ch(id)?.channel_strip.level)],
        M::Balance(id, _) => vec![Command::Pan {
            id,
            value: cc_to_range(ch(id)?.channel_strip.balance, PAN_MIN, PAN_MAX),
        }],
        M::LowCut(id, _) => {
            let channel = ch(id)?;
            vec![Command::LowCut {
                id,
                on: channel.channel_strip.low_cut > 0,
                hz: channel.low_cut_hz,
            }]
        }
        M::Compressor(id, _) => vec![Command::Compressor {
            id,
            value: percent_to_unit(ch(id)?.channel_strip.compressor),
        }],

        M::EqLow(id, _) | M::EqLowMid(id, _) | M::EqHiMid(id, _) | M::EqHi(id, _) => {
            if !c.ble_state_known {
                return None;
            }
            let band = match *msg {
                M::EqLow(..) => 0,
                M::EqLowMid(..) => 1,
                M::EqHiMid(..) => 2,
                _ => 3,
            };
            vec![peq_cmd(ch(id)?, band)]
        }
        M::EqFreq(id, band, _) | M::EqQ(id, band, _) if (band as usize) < 4 => {
            if !c.ble_state_known {
                return Some(vec![]);
            }
            vec![peq_cmd(ch(id)?, band as usize)]
        }
        M::Phase(id) => vec![Command::Phase {
            id,
            on: ch(id)?.phase,
        }],

        M::SendMon1(id, _) => vec![level_cmd(id, ID_MON1, ch(id)?.sends.mon1)],
        M::SendMon2(id, _) => vec![level_cmd(id, ID_MON2, ch(id)?.sends.mon2)],
        M::SendFx1(id, _) => vec![level_cmd(id, ID_FX1, ch(id)?.sends.fx1)],
        M::SendFx2(id, _) => vec![level_cmd(id, ID_FX2, ch(id)?.sends.fx2)],

        M::BusLevel(idx, _, _) => {
            let id = *BUS_IDS.get(idx as usize)?;
            vec![level_cmd(id, id, c.buses.get(idx as usize)?.bus_strip.level)]
        }
        M::BusBalance(idx, _, _) => vec![Command::Pan {
            id: *BUS_IDS.get(idx as usize)?,
            value: cc_to_range(c.buses.get(idx as usize)?.bus_strip.balance, PAN_MIN, PAN_MAX),
        }],
        M::BusLimiter(idx, _, _) => vec![Command::Limiter {
            id: *BUS_IDS.get(idx as usize)?,
            db: cc_to_range(
                c.buses.get(idx as usize)?.bus_strip.limiter,
                LIMITER_DB_MIN,
                LIMITER_DB_MAX,
            ),
        }],
        M::BusNineBandEq(idx, _, band, _) => {
            if !c.ble_state_known {
                return None;
            }
            let bus = c.buses.get(idx as usize)?;
            let b = band as usize;
            let eq = &bus.nine_band_eq;
            let cc = [
                eq.freq_62_hz,
                eq.freq_125_hz,
                eq.freq_250_hz,
                eq.freq_500_hz,
                eq.freq_1_khz,
                eq.freq_2_khz,
                eq.freq_4_khz,
                eq.freq_8_khz,
                eq.freq_16_khz,
            ]
            .get(b)
            .copied()?;
            let (freq, q) = bus.geq_band(b);
            vec![Command::Geq {
                id: *BUS_IDS.get(idx as usize)?,
                band,
                freq,
                q,
                gain_db: eq_db(cc),
            }]
        }

        M::FxPreset(slot, _) => vec![Command::FxPreset {
            id: *FX_IDS.get(slot as usize)?,
            preset: c.fx_slots.get(slot as usize)?.preset,
        }],
        M::FxParam1(slot, _) | M::FxParam2(slot, _) | M::FxRouting(slot, _) => {
            if !c.ble_state_known {
                return None;
            }
            let fx = c.fx_slots.get(slot as usize)?;
            vec![Command::FxSetup {
                id: *FX_IDS.get(slot as usize)?,
                values: [
                    (fx.param1 as u16 * 100 / 127) as u8,
                    fx.param2_is_on() as u8,
                    fx.value3,
                ],
                routing: fx.routing,
            }]
        }
        M::FxMonSend(slot, mon, _) => {
            let pos = *c.fx_slots.get(slot as usize)?.mon_sends.get(mon as usize)?;
            let dst = *[ID_MON1, ID_MON2].get(mon as usize)?;
            vec![level_cmd(*FX_IDS.get(slot as usize)?, dst, pos)]
        }
        M::FxMute => FX_IDS
            .iter()
            .map(|&id| Command::Mute { id, on: c.fx_muted })
            .collect(),
        M::TapTempo => match c.fx_tempo {
            Some(bpm) if c.tap_tempo_fresh => vec![Command::FxTempo { bpm }],
            _ => vec![],
        },
        M::LoadSnapshot(n) => vec![Command::SnapshotLoad { slot: n as i8 }],
        // Re-read the names afterwards so the page shows what the mixer stored.
        M::SnapshotSave(n, ref name) => vec![
            Command::SnapshotSave {
                slot: n as i8,
                name: name.clone(),
            },
            Command::GetSnapshotList,
        ],
        M::SnapshotRename(n, ref name) => vec![
            Command::SnapshotRename {
                slot: n as i8,
                name: name.clone(),
            },
            Command::GetSnapshotList,
        ],
        M::SnapshotDelete(n) => vec![
            Command::SnapshotDelete { slot: n as i8 },
            Command::GetSnapshotList,
        ],

        // Not available over Bluetooth, or not a mixer parameter.
        _ => return None,
    };
    Some(cmds)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn live_controller() -> FLOW8Controller {
        let mut c = FLOW8Controller::new();
        c.ble_state_known = true;
        c
    }

    #[test]
    fn snapshot_edits_refresh_names() {
        let c = live_controller();
        assert_eq!(
            commands_for(&InterfaceMessage::SnapshotSave(4, "Gig".into()), &c),
            Some(vec![
                Command::SnapshotSave {
                    slot: 4,
                    name: "Gig".into()
                },
                Command::GetSnapshotList,
            ])
        );
        assert_eq!(
            commands_for(&InterfaceMessage::SnapshotDelete(4), &c),
            Some(vec![Command::SnapshotDelete { slot: 4 }, Command::GetSnapshotList])
        );
        assert_eq!(commands_for(&InterfaceMessage::SnapshotSelect(4), &c), None);
    }

    #[test]
    fn channel_level_goes_to_main() {
        let mut c = live_controller();
        c.channels[2].channel_strip.level = 191;
        assert_eq!(
            commands_for(&InterfaceMessage::Level(2, 191), &c),
            Some(vec![Command::Level {
                id: 2,
                dst: ID_MAIN,
                pos: 191
            }])
        );
    }

    #[test]
    fn mute_uses_updated_state() {
        let mut c = live_controller();
        c.channels[1].is_muted = true;
        assert_eq!(
            commands_for(&InterfaceMessage::Mute(1, false), &c),
            Some(vec![Command::Mute { id: 1, on: true }])
        );
    }

    #[test]
    fn eq_keeps_band_frequency() {
        let mut c = live_controller();
        c.channels[0].peq_freq[1] = 640;
        c.channels[0].four_band_eq.low_mid = 127;
        match commands_for(&InterfaceMessage::EqLowMid(0, 127), &c).as_deref() {
            Some([Command::Peq {
                band: 1,
                freq: 640,
                gain_db,
                ..
            }]) => assert_eq!(*gain_db, 15.0),
            other => panic!("unexpected {:?}", other),
        }
    }

    #[test]
    fn eq_falls_back_to_stock_bands() {
        let mut c = live_controller();
        c.channels[0].peq_freq = [0; 4];
        c.channels[0].peq_q = [0; 4];
        match commands_for(&InterfaceMessage::EqHiMid(0, 64), &c).as_deref() {
            Some([Command::Peq {
                band: 2,
                freq: 2000,
                q: 6,
                ..
            }]) => {}
            other => panic!("unexpected {:?}", other),
        }
    }

    #[test]
    fn eq_waits_for_mixer_state() {
        let c = FLOW8Controller::new();
        assert_eq!(commands_for(&InterfaceMessage::EqHi(0, 10), &c), None);
    }

    #[test]
    fn bluetooth_only_controls() {
        let mut c = live_controller();
        c.channels[3].phase = true;
        assert_eq!(
            commands_for(&InterfaceMessage::Phase(3), &c),
            Some(vec![Command::Phase { id: 3, on: true }])
        );
        c.fx_slots[1].mon_sends[0] = 150;
        assert_eq!(
            commands_for(&InterfaceMessage::FxMonSend(1, 0, 150), &c),
            Some(vec![Command::Level {
                id: ID_FX2,
                dst: ID_MON1,
                pos: 150
            }])
        );
        c.fx_slots[0].routing = [true, false, true];
        match commands_for(&InterfaceMessage::FxRouting(0, 2), &c).as_deref() {
            Some([Command::FxSetup {
                id: ID_FX1,
                routing: [true, false, true],
                ..
            }]) => {}
            other => panic!("unexpected {:?}", other),
        }
    }

    #[test]
    fn reset_stays_on_midi() {
        let c = live_controller();
        assert_eq!(commands_for(&InterfaceMessage::ResetMixer, &c), None);
        assert_eq!(commands_for(&InterfaceMessage::Tick, &c), None);
    }
}
