use super::channels::{BusId, BusIdx, ChannelId, FxSlotId};
use super::flow8::SyncInterval;
use super::page::Page;
use iced::Theme;

#[derive(Debug, Clone)]
pub enum InterfaceMessage {
    NavigateTo(Page),
    RetryConnection,
    Disconnect,

    Mute(ChannelId, bool),
    Solo(ChannelId, bool),
    Gain(ChannelId, u8),
    /// Levels, sends and bus levels carry fader positions (0..255); everything
    /// else carries MIDI CC values (0..127).
    Level(ChannelId, u8),
    Balance(ChannelId, u8),
    LowCut(ChannelId, u8),
    Compressor(ChannelId, u8),
    PhantomPower(ChannelId),
    ChannelNameInput(ChannelId, String),
    ChannelNameSubmit(ChannelId),

    EqLow(ChannelId, u8),
    EqLowMid(ChannelId, u8),
    EqHiMid(ChannelId, u8),
    EqHi(ChannelId, u8),
    /// EQ band (0..=3) frequency as a slider position (see `scale::slider_to_peq_freq`).
    EqFreq(ChannelId, u8, u8),
    /// EQ band (0..=3) Q as its raw byte (see `scale::q_from_byte`).
    EqQ(ChannelId, u8, u8),
    Phase(ChannelId),

    SendMon1(ChannelId, u8),
    SendMon2(ChannelId, u8),
    SendFx1(ChannelId, u8),
    SendFx2(ChannelId, u8),

    BusLevel(BusIdx, BusId, u8),
    BusBalance(BusIdx, BusId, u8),
    BusLimiter(BusIdx, BusId, u8),
    BusNineBandEq(BusIdx, BusId, u8, u8),

    FxPreset(FxSlotId, u8),
    FxParam1(FxSlotId, u8),
    FxParam2(FxSlotId, u8),
    /// Toggle an FX output assignment: 0 = Main, 1 = Mon 1, 2 = Mon 2.
    FxRouting(FxSlotId, u8),
    /// FX return level into Mon 1 (0) or Mon 2 (1), as a fader position.
    FxMonSend(FxSlotId, u8, u8),
    FxMute,
    TapTempo,

    /// Output shown on the output meter (protocol ID: Main, Mon 1 or Mon 2).
    MeterSource(u8),
    /// Apply one of `presets::INPUT_PRESETS` to an input channel.
    ApplyInputPreset(ChannelId, usize),

    LoadSnapshot(u8),
    /// Switch the Snapshots page between loading and managing slots.
    SnapshotManage(bool),
    SnapshotSelect(u8),
    SnapshotNameInput(String),
    /// Store the current mix in a slot under a name.
    SnapshotSave(u8, String),
    SnapshotRename(u8, String),
    /// Arm (or disarm) the delete button; deleting needs a second click.
    SnapshotDeleteArm(bool),
    SnapshotDelete(u8),
    ResetMixer,

    ThemeChanged(Theme),
    SyncIntervalChanged(SyncInterval),
    OpenManual,
    OpenRepository,
    OpenDonation,
    CopyDebugLog,
    SaveDebugLog,
    #[cfg(any(debug_assertions, feature = "dev-tools"))]
    CopyHexDump,
    Tick,
    BleConnect,
    BleRequestDump,
    #[cfg(any(debug_assertions, feature = "dev-tools"))]
    CalibrateStart,
    #[cfg(any(debug_assertions, feature = "dev-tools"))]
    DigestRun,
}
