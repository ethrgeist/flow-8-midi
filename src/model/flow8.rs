use std::fmt;
use std::ops::RangeInclusive;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use iced::Theme;
use midir::{MidiInputConnection, MidiOutputConnection};

use super::channels::{
    AudioConnection, Bus, BusType, Channel, ChannelType, FxSlot, PhantomPower, PhantomPowerType,
};
use super::page::Page;
use crate::service::ble::{BleConnection, BleStatus};
use crate::service::ble_out::BleWriter;
use crate::service::ble_protocol::{MixerSettings, Reassembler, METER_SLOTS};
#[cfg(any(debug_assertions, feature = "dev-tools"))]
use crate::service::sysex_calibration::CalibrationState;

pub const SNAPSHOT_COUNT: usize = 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncInterval {
    Never,
    Secs30,
    Min1,
    Min2,
    Min5,
    Min10,
    Min15,
}

impl SyncInterval {
    pub const ALL: &'static [SyncInterval] = &[
        SyncInterval::Never,
        SyncInterval::Secs30,
        SyncInterval::Min1,
        SyncInterval::Min2,
        SyncInterval::Min5,
        SyncInterval::Min10,
        SyncInterval::Min15,
    ];

    pub fn as_secs(&self) -> Option<u64> {
        match self {
            SyncInterval::Never => None,
            SyncInterval::Secs30 => Some(30),
            SyncInterval::Min1 => Some(60),
            SyncInterval::Min2 => Some(120),
            SyncInterval::Min5 => Some(300),
            SyncInterval::Min10 => Some(600),
            SyncInterval::Min15 => Some(900),
        }
    }
}

impl fmt::Display for SyncInterval {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SyncInterval::Never => write!(f, "Never"),
            SyncInterval::Secs30 => write!(f, "30s"),
            SyncInterval::Min1 => write!(f, "1 min"),
            SyncInterval::Min2 => write!(f, "2 min"),
            SyncInterval::Min5 => write!(f, "5 min"),
            SyncInterval::Min10 => write!(f, "10 min"),
            SyncInterval::Min15 => write!(f, "15 min"),
        }
    }
}

pub struct FLOW8Controller {
    pub current_page: Page,
    pub theme: Theme,
    pub midi_conn: Option<MidiOutputConnection>,
    pub midi_input_conn: Option<MidiInputConnection<()>>,
    pub connected_device_name: Option<String>,
    pub connection_error: Option<String>,
    pub channels: Vec<Channel>,
    pub buses: Vec<Bus>,
    pub fx_slots: Vec<FxSlot>,
    pub sysex_receiver: Option<mpsc::Receiver<Vec<u8>>>,
    pub last_sysex_dump: Option<Vec<u8>>,
    pub ble_status: BleStatus,
    pub ble_status_receiver: Option<mpsc::Receiver<BleStatus>>,
    pub ble_available: bool,
    pub ble_connection: Arc<Mutex<Option<BleConnection>>>,
    pub tick_counter: u32,
    pub ble_last_click: Option<Instant>,
    pub sync_last_click: Option<Instant>,
    pub sync_interval: SyncInterval,
    pub last_sync_time: Option<Instant>,
    pub snapshot_names: Vec<Option<String>>,
    /// Raw BLE notification packets from the connection thread.
    pub ble_packet_receiver: Option<mpsc::Receiver<Vec<u8>>>,
    pub ble_reassembler: Reassembler,
    /// Arrival time of the last BLE notification (None = none since connecting).
    pub ble_last_packet: Option<Instant>,
    pub ble_last_meter_request: Option<Instant>,
    /// Last parameter change made in this app; mixer echoes are ignored briefly after it.
    pub last_local_edit: Option<Instant>,
    pub meters: Meters,
    /// Headphone volume as a fader-law position (read-only; set on the mixer).
    pub headphone_level: Option<u8>,
    pub fx_muted: bool,
    pub snapshot_resync_at: Option<Instant>,
    /// Snapshots page is in manage mode (clicking a slot selects it).
    pub snapshot_manage: bool,
    /// Output whose level the output meter shows (protocol ID).
    pub meter_output: u8,
    /// Firmware build and protocol version reported by the mixer.
    pub mixer_version: Option<(u16, u16)>,
    /// Setup-menu options from the last full mixer state.
    pub mixer_settings: Option<MixerSettings>,
    pub snapshot_selected: Option<u8>,
    pub snapshot_name_draft: String,
    pub snapshot_delete_armed: bool,
    /// Sends parameter changes over Bluetooth while the live link is up.
    pub ble_writer: Option<BleWriter>,
    /// A full mixer state was received over Bluetooth, so values that edits must send
    /// back unchanged (EQ frequencies, FX routing) are known.
    pub ble_state_known: bool,
    /// FX tempo in BPM, from the mixer or tapped in the app.
    pub fx_tempo: Option<u16>,
    pub tap_last: Option<Instant>,
    /// The last tap set a new tempo (as opposed to starting a new measurement).
    pub tap_tempo_fresh: bool,
    #[cfg(any(debug_assertions, feature = "dev-tools"))]
    pub calibration: CalibrationState,
}

/// How long BLE notifications may pause before the live link counts as idle.
pub const LIVE_TIMEOUT: Duration = Duration::from_secs(3);
const METER_STALE: Duration = Duration::from_millis(1500);
const PEAK_HOLD: Duration = Duration::from_secs(2);

/// Latest meter values from the mixer (fader-law positions, 0 = silence, ~191 = 0 dBFS).
#[derive(Debug, Clone, Default)]
pub struct Meters {
    pub values: [u8; METER_SLOTS],
    pub gain_reduction: u16,
    pub updated: Option<Instant>,
    peaks: [(u8, Option<Instant>); METER_SLOTS],
}

impl Meters {
    pub fn update(&mut self, values: [u8; METER_SLOTS], gain_reduction: u16) {
        let now = Instant::now();
        for (slot, &v) in values.iter().enumerate() {
            let (peak, at) = &mut self.peaks[slot];
            let expired = at.map(|t| now.duration_since(t) > PEAK_HOLD).unwrap_or(true);
            if v >= *peak || expired {
                *peak = v;
                *at = Some(now);
            }
        }
        self.values = values;
        self.gain_reduction = gain_reduction;
        self.updated = Some(now);
    }

    /// Compressor gain reduction of an input channel: 0 (none) to 3 (heavy).
    /// The mixer packs two bits per input channel, channel 1 in the lowest bits.
    pub fn gain_reduction(&self, channel: u8) -> u8 {
        if !self.fresh() || channel >= 8 {
            return 0;
        }
        ((self.gain_reduction >> (channel * 2)) & 0b11) as u8
    }

    /// True once at least one meter update has been received.
    pub fn available(&self) -> bool {
        self.updated.is_some()
    }

    fn fresh(&self) -> bool {
        self.updated.map(|t| t.elapsed() < METER_STALE).unwrap_or(false)
    }

    pub fn level(&self, slot: usize) -> u8 {
        if self.fresh() {
            self.values.get(slot).copied().unwrap_or(0)
        } else {
            0
        }
    }

    /// Highest value of the last `PEAK_HOLD`.
    pub fn peak(&self, slot: usize) -> u8 {
        match self.peaks.get(slot) {
            Some((v, Some(t))) if self.fresh() && t.elapsed() <= PEAK_HOLD => *v,
            _ => 0,
        }
    }
}

const CHANNEL_RANGE: RangeInclusive<u8> = 0..=6;
const BUS_RANGE: RangeInclusive<u8> = 7..=11;

impl FLOW8Controller {
    pub fn mark_all_synced(&mut self) {
        for ch in &mut self.channels {
            ch.mark_all_synced();
        }
        for bus in &mut self.buses {
            bus.mark_all_synced();
        }
        for fx in &mut self.fx_slots {
            fx.mark_all_synced();
        }
    }

    pub fn mark_all_unsynced(&mut self) {
        for ch in &mut self.channels {
            ch.mark_all_unsynced();
        }
        for bus in &mut self.buses {
            bus.mark_all_unsynced();
        }
        for fx in &mut self.fx_slots {
            fx.mark_all_unsynced();
        }
    }

    /// BLE notifications are arriving (live updates and meters work).
    pub fn ble_live(&self) -> bool {
        self.ble_status == BleStatus::Connected
            && self
                .ble_last_packet
                .map(|t| t.elapsed() < LIVE_TIMEOUT)
                .unwrap_or(false)
    }

    pub fn is_globally_synced(&self) -> bool {
        self.channels.iter().all(|c| c.is_all_synced())
            && self.buses.iter().all(|b| b.is_all_synced())
            && self.fx_slots.iter().all(|f| f.is_all_synced())
    }

    pub fn new() -> FLOW8Controller {
        FLOW8Controller {
            current_page: Page::DeviceSelect,
            theme: Theme::Dark,
            midi_conn: None,
            midi_input_conn: None,
            connected_device_name: None,
            connection_error: None,
            channels: CHANNEL_RANGE
                .map(|c_id| Channel {
                    id: c_id,
                    phantom_pwr: PhantomPower {
                        is_on: false,
                        phantom_power_type: match c_id {
                            0..=1 => PhantomPowerType::Set48v,
                            _ => PhantomPowerType::None,
                        },
                    },
                    channel_type: match c_id {
                        0..=3 => ChannelType::Mono,
                        _ => ChannelType::Stereo,
                    },
                    audio_connection: match c_id {
                        0..=1 => AudioConnection::Xlr,
                        2..=3 => AudioConnection::ComboXlr,
                        4..=5 => AudioConnection::Line,
                        _ => AudioConnection::UsbBt,
                    },
                    ..Default::default()
                })
                .collect(),
            buses: BUS_RANGE
                .map(|b_id| Bus {
                    id: b_id,
                    index: b_id - *BUS_RANGE.start(),
                    bus_type: match b_id {
                        7 => BusType::Main,
                        8..=9 => BusType::Monitor,
                        _ => BusType::Fx,
                    },
                    ..Default::default()
                })
                .collect(),
            fx_slots: vec![FxSlot::new(0), FxSlot::new(1)],
            sysex_receiver: None,
            last_sysex_dump: None,
            ble_status: BleStatus::Unavailable,
            ble_status_receiver: None,
            ble_available: false,
            ble_connection: Arc::new(Mutex::new(None)),
            tick_counter: 0,
            ble_last_click: None,
            sync_last_click: None,
            sync_interval: SyncInterval::Min2,
            last_sync_time: None,
            snapshot_names: vec![None; SNAPSHOT_COUNT],
            ble_packet_receiver: None,
            ble_reassembler: Reassembler::default(),
            ble_last_packet: None,
            ble_last_meter_request: None,
            last_local_edit: None,
            meters: Meters::default(),
            headphone_level: None,
            fx_muted: false,
            snapshot_resync_at: None,
            snapshot_manage: false,
            meter_output: crate::service::ble_protocol::ID_MAIN,
            mixer_version: None,
            mixer_settings: None,
            snapshot_selected: None,
            snapshot_name_draft: String::new(),
            snapshot_delete_armed: false,
            ble_writer: None,
            ble_state_known: false,
            fx_tempo: None,
            tap_last: None,
            tap_tempo_fresh: false,
            #[cfg(any(debug_assertions, feature = "dev-tools"))]
            calibration: CalibrationState::new(),
        }
    }
}

#[cfg(test)]
mod gain_reduction_tests {
    use super::*;

    #[test]
    fn two_bits_per_channel() {
        let mut m = Meters::default();
        // Channel 1 light (1), channel 2 heavy (3), channel 7 medium (2).
        m.update([0; METER_SLOTS], 0b10_0000_0000_1101);
        assert_eq!(m.gain_reduction(0), 1);
        assert_eq!(m.gain_reduction(1), 3);
        assert_eq!(m.gain_reduction(2), 0);
        assert_eq!(m.gain_reduction(6), 2);
    }
}
