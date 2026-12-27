//! Draws pictures of the window for the user guide.
//!
//! The test opens no port and no window: it draws `App::draw` through
//! `egui::Context::run_ui`, paints the frame with the renderer of eframe into a texture,
//! reads the pixels back and writes them as PNG files into the folder that
//! `RTKLIB2_GUIDE_IMAGES` names. It needs a graphics adapter, so it is ignored. Run it:
//! `RTKLIB2_GUIDE_IMAGES=<folder> cargo test -p rtklib2-gui -- --ignored picture_`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use eframe::egui::containers::panel::PanelState;
use eframe::egui_wgpu::capture::CaptureState;
use eframe::egui_wgpu::{
    RenderState, RendererOptions, ScreenDescriptor, WgpuConfiguration, WgpuSetup, wgpu,
};
use eframe::icon_data::IconDataExt;
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::spp::{SolutionStatus, TimeOffset};
use rtklib2_core::time::Time;
use rtklib2_formats::rtcm3::StationInfo;
use rtklib2_formats::ubx::cfg::{KeyInfo, Layer, RawValue, ValueKind, keys};
use rtklib2_formats::ubx::mon::{AntennaPower, AntennaStatus, JammingState, MonRf, RfBlockId};
use rtklib2_formats::ubx::nav::{
    CarrierSolution, FixType, HpPosition, NavDop, NavHpPosLlh, NavPvt, UtcDate, UtcTime,
};
use rtklib2_formats::ubx::nav_sat::{NavSat, NavSig};
use rtklib2_formats::ubx::{Frame, FrameReader, Message, ReaderStats};
use rtklib2_stream::session::SessionEvent;

use rtklib2_core::consts::OMGE;
use rtklib2_core::coord::{EcefPosition, Geodetic, ecef_to_geodetic, geodetic_to_ecef};
use rtklib2_core::ephemeris::Navigation;

use super::draw_tests::collect_text;
use super::draw_tests::names::open_places;
use super::file_tests::open_and_read;
use super::*;
use crate::config_model::tests::loaded_with;
use crate::corrections::Secret;
use crate::corrections::tests::fed;
use crate::live_rtk::BaseFacts;
use crate::live_spp::tests::{ecef, pvt as test_pvt, solution, update};
use crate::live_spp::{Method, RecordsCopy, SppRun, StoreSummary, WEIGHT_AT_START};
use crate::map::ground::Base;
use crate::map::orbits;
use crate::map::projection::{Camera, Projection, on_ground};
use crate::map::source::{Source, TileId};
use crate::message::Decoded;
use crate::net::Answer;
use crate::ntrip_session::{BaseSatellites, CasterData, CasterEvent};
use crate::panels::map::Chosen;
use crate::panels::map::Lines;
use crate::panels::satellites::receiver_position;
use crate::recording::tests::{LogFile, mixed_dated};
use crate::replay::Replay;
use crate::satellites::past::Past;
use crate::satellites::tests::{day_records, ray_point};
use crate::satellites::{SatelliteKey, entries, mean_radius};
use crate::session::{PortCorrections, PortCounts, StreamStats, TagIssuer};
use crate::track::{SolutionKind, TrackPoint, TrackStore};

/// The variable that names the folder of the pictures.
const OUTPUT_VARIABLE: &str = "RTKLIB2_GUIDE_IMAGES";

/// The window of the big picture in points, and its pixels of one point.
const BIG_SCREEN: egui::Vec2 = egui::vec2(1280.0, 680.0);
const BIG_SCALE: f32 = 2.0;

/// The window of the other pictures in points, at one pixel a point.
const TOUR_SCREEN: egui::Vec2 = egui::vec2(1180.0, 727.0);

/// The part of the central panel that those pictures show, in points and pixels: its left
/// top corner from the left top of the panel, which leaves the edge line out, and its size.
const TOUR_ORIGIN: egui::Vec2 = egui::vec2(1.0, 2.0);
const TOUR_SIZE: egui::Vec2 = egui::vec2(942.0, 700.0);

/// The window of the picture of the view Corrections and its part: higher than the other
/// parts, to the end of the base station.
const CORRECTIONS_SCREEN: egui::Vec2 = egui::vec2(TOUR_SCREEN.x, 1158.0);
const CORRECTIONS_SIZE: egui::Vec2 = egui::vec2(
    TOUR_SIZE.x,
    CORRECTIONS_SCREEN.y - (TOUR_SCREEN.y - TOUR_SIZE.y),
);

/// Frames of one picture: the panel widths and the plot bounds settle after the first.
const FRAMES: u32 = 4;

/// Seconds between two frames, so that animations end.
const FRAME_STEP_S: f64 = 1.0;

/// The place that the pictures show: latitude and longitude in degrees and height in m.
const LAT_DEG: f64 = -10.0;
const LON_DEG: f64 = -20.0;
const HEIGHT_M: f64 = 20.0;

/// Metres of one degree of latitude near that place (rounded).
const M_PER_DEG: f64 = 111_000.0;

/// Epochs of one second that the plots hold: the whole window of the history.
const EPOCHS: u32 = 600;

/// GPS week of the date of the pictures, 2026-01-01.
const WEEK: i32 = 2399;

/// Time of week in ms of the last epoch: Thursday 12:00:00 UTC and 18 leap seconds.
const LAST_ITOW_MS: u32 = 388_818_000;

/// Seconds after midnight UTC of the last epoch.
const LAST_UTC_S: u32 = 12 * 3600;

/// The first epochs of RTK, which are float; the others are fix.
const RTK_FLOAT_EPOCHS: u32 = 60;

/// How much farther from the fix positions the float ones lie.
const RTK_FLOAT_FACTOR: f64 = 4.0;

/// The port and the recording file that the pictures show.
const PORT: &str = "/dev/ttyACM0";
const RECORD_FILE: &str = "ubx_20260101_120000.ubx";

/// One satellite of the pictures: `gnssId`, `svId`, elevation and azimuth in deg, C/N0
/// in dB-Hz and whether the solution uses it.
type Sat = (u8, u8, i8, i16, u8, bool);

const SATELLITES: [Sat; 26] = [
    (0, 2, 71, 40, 47, true),
    (0, 5, 48, 112, 44, true),
    (0, 7, 22, 171, 38, true),
    (0, 13, 55, 232, 45, true),
    (0, 15, 14, 296, 33, true),
    (0, 18, 37, 338, 42, true),
    (0, 23, 8, 61, 27, false),
    (0, 29, 63, 302, 46, true),
    (2, 3, 52, 18, 45, true),
    (2, 8, 29, 79, 40, true),
    (2, 13, 77, 196, 48, true),
    (2, 15, 18, 257, 35, true),
    (2, 26, 41, 321, 42, true),
    (2, 31, 11, 131, 29, false),
    (3, 6, 34, 142, 41, true),
    (3, 11, 59, 68, 45, true),
    (3, 19, 25, 214, 37, true),
    (3, 22, 46, 271, 43, true),
    (3, 27, 68, 122, 46, true),
    (3, 36, 16, 349, 32, true),
    (6, 1, 39, 93, 41, true),
    (6, 8, 66, 247, 45, true),
    (6, 9, 21, 312, 36, true),
    (6, 15, 30, 29, 39, true),
    (6, 17, 13, 191, 30, true),
    (6, 24, 44, 158, 43, true),
];

/// The satellites whose signals the picture of the signals shows: two of each system and
/// one of the last, so that the table fits below the chart.
const SIGNAL_SATELLITES: [usize; 7] = [0, 1, 8, 9, 14, 15, 20];

/// The two signals of each system: `gnssId` and the two `sigId`.
const SIGNAL_IDS: [(u8, [u8; 2]); 4] = [(0, [0, 3]), (2, [1, 6]), (3, [0, 2]), (6, [0, 2])];

/// The message kinds that no panel reads: class, id and how many in each second.
const OTHER_MESSAGES: [(u8, u8, u32); 5] = [
    (0x01, 0x20, 1),
    (0x02, 0x13, 8),
    (0x02, 0x15, 1),
    (0x05, 0x01, 0),
    (0x06, 0x8b, 0),
];

/// A repeatable variation between -1 and 1 that changes smoothly with `k`.
fn wave(k: u32, seed: f64) -> f64 {
    let t = f64::from(k) + seed * 37.0;
    0.6 * (t / 23.0 + seed).sin() + 0.3 * (t / 7.0).sin() + 0.1 * (t * 1.7).sin()
}

/// A position `north` and `east` metres from the place of the pictures, as latitude and
/// longitude.
fn place(north: f64, east: f64) -> (f64, f64) {
    let lon_scale = M_PER_DEG * LAT_DEG.to_radians().cos();
    (LAT_DEG + north / M_PER_DEG, LON_DEG + east / lon_scale)
}

/// The receiver position of epoch `k`.
fn receiver_place(k: u32) -> (f64, f64) {
    place(
        0.45 * wave(k, 1.0) + 0.15 * wave(k * 3, 4.0),
        0.35 * wave(k, 2.0) + 0.15 * wave(k * 5, 6.0),
    )
}

fn pvt(k: u32, itow: u32) -> NavPvt {
    let (lat_deg, lon_deg) = receiver_place(k);
    let mut pvt = test_pvt(itow, true, Some(lat_deg));
    if let Some(position) = &mut pvt.position {
        position.lon_deg = lon_deg;
        position.height_m = HEIGHT_M + 0.4 * wave(k, 3.0);
        position.hmsl_m = position.height_m - 8.2;
    }
    let utc = LAST_UTC_S - (EPOCHS - 1 - k);
    pvt.utc_date = Some(UtcDate {
        year: 2026,
        month: 1,
        day: 1,
    });
    pvt.utc_time = Some(UtcTime {
        hour: (utc / 3600) as u8,
        minute: (utc / 60 % 60) as u8,
        second: (utc % 60) as u8,
        fraction_s: 0.0,
    });
    pvt.fully_resolved = true;
    pvt.fix_type = FixType::Fix3D;
    pvt.carrier_solution = CarrierSolution::None;
    pvt.num_sv = 23 + (wave(k, 5.0) * 1.6).round() as u8;
    pvt.h_acc_m = 0.82 + 0.12 * wave(k, 7.0);
    pvt.v_acc_m = 1.31 + 0.18 * wave(k, 8.0);
    pvt.pdop = 1.12 + 0.07 * wave(k, 9.0);
    pvt.g_speed_mps = 0.01;
    pvt.head_mot_deg = 0.0;
    pvt
}

fn hp(k: u32, itow: u32) -> NavHpPosLlh {
    // 3.15.7: 36 bytes.
    let mut hp = NavHpPosLlh::from_payload(&[0u8; 36]).expect("36 zero bytes decode");
    let position = pvt(k, itow).position.expect("a position");
    hp.itow_ms = itow;
    hp.position = Some(HpPosition {
        lon_deg: position.lon_deg,
        lat_deg: position.lat_deg,
        height_m: position.height_m,
        hmsl_m: position.hmsl_m,
    });
    hp.h_acc_m = 0.82 + 0.12 * wave(k, 7.0);
    hp.v_acc_m = 1.31 + 0.18 * wave(k, 8.0);
    hp
}

fn dop() -> NavDop {
    // 3.15.3: 18 bytes.
    let mut dop = NavDop::from_payload(&[0u8; 18]).expect("18 zero bytes decode");
    (dop.gdop, dop.pdop, dop.hdop, dop.vdop) = (1.31, 1.12, 0.58, 0.96);
    (dop.tdop, dop.ndop, dop.edop) = (0.67, 0.43, 0.39);
    dop
}

fn sat(itow: u32) -> NavSat {
    NavSat::from_payload(&sat_payload(itow)).expect("the payload decodes")
}

fn sat_payload(itow: u32) -> Vec<u8> {
    // 3.15.16: header of 8 bytes, 12 bytes for each satellite.
    let mut payload = itow.to_le_bytes().to_vec();
    payload.extend([1, SATELLITES.len() as u8, 0, 0]);
    for (gnss, sv, elevation, azimuth, cno, used) in SATELLITES {
        payload.extend([gnss, sv, cno, elevation.cast_unsigned()]);
        payload.extend(azimuth.to_le_bytes());
        payload.extend([0, 0]);
        // Quality 7 (code and carrier locked), svUsed, health 1 (healthy).
        let flags: u32 = 7 | (u32::from(used) << 3) | (1 << 4);
        payload.extend(flags.to_le_bytes());
    }
    payload
}

fn sig(k: u32, itow: u32) -> NavSig {
    NavSig::from_payload(&sig_payload(k, itow)).expect("the payload decodes")
}

fn sig_payload(k: u32, itow: u32) -> Vec<u8> {
    // 3.15.18: header of 8 bytes, 16 bytes for each signal.
    let count = SIGNAL_SATELLITES.len() * 2;
    let mut payload = itow.to_le_bytes().to_vec();
    payload.extend([0, count as u8, 0, 0]);
    for (index, &satellite) in SIGNAL_SATELLITES.iter().enumerate() {
        let (gnss, sv, _, _, cno, used) = SATELLITES[satellite];
        let (_, ids) = SIGNAL_IDS
            .iter()
            .find(|(system, _)| *system == gnss)
            .expect("signals of the system");
        for (band, &id) in ids.iter().enumerate() {
            let weaker = 3 * band as u8 + (index % 3) as u8;
            let step = (wave(k, index as f64) * 1.2).round() as i8;
            let strength = (cno - weaker).saturating_add_signed(step);
            let frequency = if gnss == 6 { 7 + (sv % 5) } else { 0 };
            payload.extend([gnss, sv, id, frequency]);
            payload.extend((i16::from(step) * 3 + index as i16 - 5).to_le_bytes());
            // Quality 7, no correction source, Klobuchar model.
            payload.extend([strength, 7, 0, 1]);
            // Healthy, smoothed, and used for range, carrier and Doppler.
            let flags: u16 = if used { 0x3d } else { 0x05 };
            payload.extend(flags.to_le_bytes());
            payload.extend([0; 4]);
        }
    }
    payload
}

fn rf() -> MonRf {
    // 3.14.9: 4 bytes and 24 for each block; version 0 at offset 0, nBlocks at 1.
    let mut payload = vec![0u8; 4 + 2 * 24];
    payload[1] = 2;
    let mut rf = MonRf::from_payload(&payload).expect("the payload decodes");
    for (index, block) in rf.blocks.iter_mut().enumerate() {
        block.block_id = [RfBlockId::L1, RfBlockId::L2OrL5][index];
        block.jamming = JammingState::Ok;
        block.antenna_status = AntennaStatus::Ok;
        block.antenna_power = AntennaPower::On;
        block.noise_per_ms = [84, 67][index];
        block.agc_count = [3850, 2710][index];
        block.cw_suppression = [4, 2][index];
        block.offset_i = [11, 14][index];
        block.magnitude_i = [152, 147][index];
        block.offset_q = [9, 12][index];
        block.magnitude_q = [154, 150][index];
    }
    rf
}

/// A UBX-MON-VER with five extension strings.
fn version() -> Decoded {
    // 3.14.15: 30 bytes swVersion, 10 bytes hwVersion, 30 bytes for each extension.
    let extensions = [
        "FWVER=HPG 1.32",
        "PROTVER=27.31",
        "MOD=ZED-F9P",
        "GPS;GLO;GAL;BDS",
        "SBAS;QZSS",
    ];
    let mut payload = vec![0u8; 40 + 30 * extensions.len()];
    payload[..13].copy_from_slice(b"EXT CORE 1.00");
    payload[30..38].copy_from_slice(b"00190000");
    for (index, text) in extensions.iter().enumerate() {
        payload[40 + 30 * index..][..text.len()].copy_from_slice(text.as_bytes());
    }
    let frame = Frame::new(0x0a, 0x04, payload).expect("a frame");
    Decoded::from_frame(&frame)
}

/// The value of a key in one layer. RAM turns on the message outputs that the program
/// turns on; no correction message is on, and the other keys equal their default.
fn value(info: &KeyInfo, layer: Layer) -> RawValue {
    let bits = if info.id == keys::RATE_MEAS.id {
        1000
    } else if info.id == keys::NAVSPG_FIXMODE.id {
        3
    } else if info.id == keys::NAVSPG_INFIL_MINELEV.id {
        10
    } else if info.id == keys::NAVSPG_INFIL_MINCNO.id {
        6
    } else if info.id == keys::NAVHPG_DGNSSMODE.id {
        3
    } else if info.id == keys::NAVSPG_DYNMODEL.id
        || info.id == keys::TMODE_MODE.id
        || info.id == keys::ITFM_ENABLE.id
        || crate::config_base::CORRECTIONS
            .iter()
            .any(|key| key.id == info.id)
    {
        0
    } else if info.kind != ValueKind::L && info.name.starts_with("CFG-MSGOUT-") {
        u64::from(layer == Layer::Ram)
    } else {
        1
    };
    RawValue::new(info.kind.size(), bits).expect("the value fits the key")
}

/// A configuration that has read all four layers: BBR and Flash hold nothing.
fn configuration() -> ConfigModel {
    loaded_with(|layer| {
        if matches!(layer, Layer::Ram | Layer::Default) {
            keys::ALL
                .iter()
                .map(|info| (info.id, value(info, layer)))
                .collect()
        } else {
            Vec::new()
        }
    })
    .0
}

/// The run of the picture: its weight is that of a program that just started.
fn picture_run() -> SppRun {
    SppRun::test_with(1, WEIGHT_AT_START)
}

/// The rtklib2 solution of epoch `k` of `run`, at `at`: single point lies metres from
/// the receiver, RTK a few centimetres.
fn spp_event(k: u32, itow: u32, at: Instant, run: SppRun) -> Event {
    let (lat_deg, lon_deg) = receiver_place(k);
    let rtk = run.method() == Method::Rtk;
    let fixed = k >= RTK_FLOAT_EPOCHS;
    let factor = if fixed { 1.0 } else { RTK_FLOAT_FACTOR };
    let (north, east, up) = if rtk {
        (
            factor * (0.021 + 0.012 * wave(k, 11.0)),
            factor * (-0.014 + 0.01 * wave(k, 12.0)),
            0.4 * wave(k, 3.0) + factor * (0.03 + 0.018 * wave(k, 13.0)),
        )
    } else {
        (
            0.9 + 0.5 * wave(k, 11.0),
            -0.6 + 0.4 * wave(k, 12.0),
            1.4 + 0.8 * wave(k, 13.0),
        )
    };
    let position = ecef(
        lat_deg + north / M_PER_DEG,
        lon_deg + east / (M_PER_DEG * LAT_DEG.to_radians().cos()),
        HEIGHT_M + up,
    );
    let time = Time::from_gps_week(WEEK, f64::from(itow) / 1000.0).expect("a time");
    let mut made = solution(time, position);
    made.satellites = 22;
    made.time_offsets = [System::Glonass, System::Galileo, System::BeiDou]
        .map(|system| TimeOffset {
            system,
            offset: 1e-8,
        })
        .to_vec();
    if rtk {
        made.status = if fixed {
            SolutionStatus::Fix
        } else {
            SolutionStatus::Float
        };
        let ratio = if fixed { 8.4 } else { 1.6 };
        made.ratio = Some(ratio + 0.4 * wave(k, 15.0));
        made.age = Some(1.0);
        let scale = factor * factor;
        made.covariance = [
            [1.6e-4 * scale, 0.0, 0.0],
            [0.0, 4e-5 * scale, 0.0],
            [0.0, 0.0, 9e-5 * scale],
        ];
    }
    let mut update = update(
        1,
        vec![SessionEvent::Epoch {
            time,
            result: Ok(made),
        }],
        at,
    );
    update.run = run;
    update.base = rtk.then(|| BaseFacts {
        satellites: Some(24),
        position_known: true,
        age_s: Some(1.0),
        baseline_m: Some(BASE_NORTH_M.hypot(BASE_EAST_M)),
        bad_messages: 0,
        without_time: 0,
    });
    update.store = StoreSummary {
        systems: vec![
            (System::Gps, 31),
            (System::Glonass, 22),
            (System::Galileo, 26),
            (System::BeiDou, 29),
        ],
        klobuchar: true,
    };
    Event::Spp(update)
}

/// The window with ten minutes of data, the newest of them of now.
fn window_for(view: View) -> App {
    window_with(view, picture_run())
}

/// [`window_for`] with the run `run` of rtklib2.
fn window_with(view: View, run: SppRun) -> App {
    let mut app = App::offline();
    // `new` lists the ports of this computer and makes a name from the clock.
    app.connection = ConnectionPanel::with_texts(PORT, RECORD_FILE);
    app.view = view;
    assert!(app.entry_mut().spp_switch.set(true, false).is_empty());
    if run.method() == Method::Rtk {
        let switch = &mut app.entry_mut().spp_switch;
        assert!(switch.set_method(true, false).is_empty());
    }
    app.entry_mut()
        .model
        .begin_connect(PORT, TagIssuer::default(), &[]);
    app.entry_mut().model.config = configuration();
    app.entry_mut().model.apply(Event::Opened);
    app.entry_mut().model.spp.start(run);
    let start = test_now()
        .checked_sub(Duration::from_secs(u64::from(EPOCHS - 1)))
        .expect("the clock is older than the history window");
    let mut frames = 0;
    for k in 0..EPOCHS {
        let at = start + Duration::from_secs(u64::from(k));
        let itow = LAST_ITOW_MS - 1000 * (EPOCHS - 1 - k);
        let mut messages = vec![
            Decoded::NavPvt(Box::new(pvt(k, itow))),
            Decoded::NavHpPosLlh(hp(k, itow)),
            Decoded::NavDop(dop()),
            Decoded::NavSat(sat(itow)),
            Decoded::NavSig(sig(k, itow)),
            Decoded::MonRf(rf()),
        ];
        if k == 0 {
            messages.push(version());
        }
        for (class, id, each_second) in OTHER_MESSAGES {
            let count = if each_second == 0 {
                u32::from(k < 3)
            } else {
                each_second
            };
            messages.extend((0..count).map(|_| Decoded::Other { class, id }));
        }
        for message in messages {
            frames += 1;
            app.entry_mut().model.apply(Event::Message(message, at));
        }
        app.entry_mut().model.apply(spp_event(k, itow, at, run));
    }
    let bytes = 412 * frames;
    let mut reader = ReaderStats::default();
    reader.frames = frames;
    app.entry_mut().model.apply(Event::Stats(StreamStats {
        bytes_read: bytes,
        reader,
        dropped_events: 0,
        recorded_bytes: bytes,
    }));
    app.entry_mut()
        .model
        .apply(Event::RecordingStarted(PathBuf::from(RECORD_FILE)));
    app.entry_mut().model.recorded_bytes = bytes;
    app
}

/// The seconds of data from the caster, and how far the base station lies north and
/// east of the place of the pictures in m: 1 km in all.
const CASTER_SECONDS: u32 = 120;
const BASE_NORTH_M: f64 = 600.0;
const BASE_EAST_M: f64 = 800.0;

/// The file of the corrections that the view names.
const CORRECTIONS_FILE: &str = "rtcm_20260101_120000.rtcm3";

/// The satellites of the base station: some that the receiver has too, and one of each
/// system that only the base has.
const BASE_SATELLITES: [(System, &[u8]); 4] = [
    (System::Gps, &[2, 5, 7, 13, 15, 18, 29, 30]),
    (System::Glonass, &[1, 8, 9, 15, 16]),
    (System::Galileo, &[3, 8, 13, 15, 26, 33]),
    (System::BeiDou, &[6, 11, 19, 22, 27, 29]),
];

/// The filled form of a caster and two minutes of its data, with no network. Returns
/// the ends of that connection, which must live as long as the picture.
fn add_caster(app: &mut App) -> impl Sized + use<> {
    let (handle, feed, written) = fed();
    let now = app.now();
    let corrections = &mut app.entry_mut().corrections;
    corrections.form.caster = "caster.example".to_owned();
    corrections.form.user = "user".to_owned();
    corrections.form.password = Secret("password".to_owned());
    corrections.form.mountpoint = "MOUNT1".to_owned();
    corrections.open(handle);
    let start = now
        .checked_sub(Duration::from_secs(u64::from(CASTER_SECONDS)))
        .expect("the clock is older than the data");
    corrections.take(CasterEvent::Connected(start));
    let mut data = CasterData::default();
    for k in 0..CASTER_SECONDS {
        let at = start + Duration::from_millis(u64::from(k) * 1000 + 600);
        let station = k % 5 == 3;
        let bytes = (430.0 + 35.0 * wave(k, 14.0)) as usize + if station { 120 } else { 0 };
        data.reads.push_back((at, bytes));
        data.bytes += bytes as u64;
        data.messages.extend([(at, 1004), (at, 1012)]);
        if station {
            data.messages.extend([(at, 1006), (at, 1033), (at, 1230)]);
        }
    }
    let (lat, lon) = place(BASE_NORTH_M, BASE_EAST_M);
    let mut station = StationInfo::default();
    station.station_id = Some(1);
    station.position = EcefPosition::from_raw(ecef(lat, lon, HEIGHT_M + 2.0));
    station.antenna_descriptor = "ANTENNA EXAMPLE".to_owned();
    station.receiver_type = "RECEIVER B".to_owned();
    data.station = Some(station);
    let satellites = BASE_SATELLITES
        .iter()
        .flat_map(|&(system, numbers)| {
            numbers
                .iter()
                .map(move |&number| Satellite::new(system, number).expect("a satellite"))
        })
        .collect();
    let at = now - Duration::from_millis(400);
    data.satellites = Some(BaseSatellites { satellites, at });
    let file_bytes = data.bytes;
    corrections.take(CasterEvent::Data(Box::new(data)));
    // The receiver is recorded, so the corrections are too.
    corrections.port_event(&PortCorrections::FileStarted(PathBuf::from(
        CORRECTIONS_FILE,
    )));
    corrections.port_event(&PortCorrections::Counts(PortCounts {
        file_bytes,
        ..PortCounts::default()
    }));
    (feed, written)
}

/// Runs a future to its end; the futures of wgpu need no runtime.
fn block_on<T>(future: impl Future<Output = T>) -> T {
    let mut future = std::pin::pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
            return value;
        }
        std::thread::yield_now();
    }
}

/// The renderer of eframe with no window.
fn renderer() -> RenderState {
    let setup = WgpuSetup::without_display_handle();
    let instance = block_on(setup.new_instance());
    let config = WgpuConfiguration {
        wgpu_setup: setup,
        ..WgpuConfiguration::default()
    };
    block_on(RenderState::create(
        &config,
        &instance,
        None,
        RendererOptions::PREDICTABLE,
    ))
    .expect("a graphics adapter")
}

/// The default fonts of egui, and the monospace one as the last fallback of the other
/// text. The program takes a character that the default fonts lack, such as the dot of
/// the legend of the sky view, from a font of the system; the test uses no system font.
fn fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    let monospace = fonts.families[&egui::FontFamily::Monospace][0].clone();
    fonts
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default()
        .push(monospace);
    fonts
}

/// A frame of the window as pixels, and the rectangle of the central panel in points.
struct Shot {
    image: egui::IconData,
    central: egui::Rect,
    text: String,
}

/// Draws `app` in a window of `screen_size` points for `FRAMES` frames and reads the last
/// one back, at `scale` pixels a point, in `theme`.
fn shoot(
    state: &RenderState,
    app: &mut App,
    theme: egui::Theme,
    screen_size: egui::Vec2,
    scale: f32,
) -> Shot {
    shoot_frames(state, app, theme, screen_size, scale, FRAMES, |_, _| {
        Vec::new()
    })
}

/// [`shoot`] with `frames` frames. Before each frame `before` may change `app` and gives
/// the events of the frame.
fn shoot_frames(
    state: &RenderState,
    app: &mut App,
    theme: egui::Theme,
    screen_size: egui::Vec2,
    scale: f32,
    frames: u32,
    mut before: impl FnMut(&mut App, u32) -> Vec<egui::Event>,
) -> Shot {
    let ctx = app.ctx.clone();
    ctx.set_theme(theme);
    ctx.set_fonts(fonts());
    let size = (screen_size * scale).round();
    let extent = wgpu::Extent3d {
        width: size.x as u32,
        height: size.y as u32,
        depth_or_array_layers: 1,
    };
    let screen = ScreenDescriptor {
        size_in_pixels: [extent.width, extent.height],
        pixels_per_point: scale,
    };
    let mut capture = CaptureState::new(&state.device, extent, state.target_format);
    let mut renderer = state.renderer.write();
    let mut jobs = Vec::new();
    let mut central = egui::Rect::NOTHING;
    let mut text = String::new();
    for frame in 0..frames {
        let mut input = egui::RawInput {
            events: before(app, frame),
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen_size)),
            time: Some(f64::from(frame) * FRAME_STEP_S),
            ..egui::RawInput::default()
        };
        input
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .native_pixels_per_point = Some(scale);
        let output = ctx.run_ui(input, |ui| {
            app.draw(ui);
            let panel = |name: &str| PanelState::load(ui, ui.scope_id().with(name));
            if let (Some(left), Some(bottom)) = (panel("connection"), panel("status_bar")) {
                central = egui::Rect::from_min_max(
                    egui::pos2(left.outer_rect.max.x, 0.0),
                    egui::pos2(screen_size.x, bottom.outer_rect.min.y),
                );
            }
        });
        for (id, deltas) in &output.textures_delta.set {
            for delta in deltas {
                renderer.update_texture(&state.device, &state.queue, *id, delta);
            }
        }
        let mut delta = output.textures_delta;
        delta.clear();
        text.clear();
        for clipped in &output.shapes {
            collect_text(&clipped.shape, &mut text);
        }
        jobs = ctx.tessellate(output.shapes, output.pixels_per_point);
    }
    let mut encoder = state
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    let extra = renderer.update_buffers(&state.device, &state.queue, &mut encoder, &jobs, &screen);
    let view = capture
        .texture
        .create_view(&wgpu::TextureViewDescriptor::default());
    {
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            })
            .forget_lifetime();
        renderer.render(&mut pass, &jobs, &screen);
    }
    let buffer = capture.copy_textures(&state.device, None, &mut encoder);
    state
        .queue
        .submit(extra.into_iter().chain([encoder.finish()]));
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |result| {
        result.expect("map the buffer");
    });
    state
        .device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("wait for the adapter");
    let mapped = slice.get_mapped_range().expect("a mapped buffer");
    let row = extent.width as usize * 4;
    let padded = mapped.len() / extent.height as usize;
    let mut rgba = Vec::with_capacity(row * extent.height as usize);
    for line in mapped.chunks(padded) {
        rgba.extend_from_slice(&line[..row]);
    }
    Shot {
        image: egui::IconData {
            rgba,
            width: extent.width,
            height: extent.height,
        },
        central,
        text,
    }
}

/// The pixels of `image` inside `rect`, given in pixels.
fn crop(image: &egui::IconData, rect: egui::Rect) -> egui::IconData {
    let pixels = |value: f32| value.round() as usize;
    let (left, right) = (pixels(rect.min.x), pixels(rect.max.x));
    let (top, bottom) = (pixels(rect.min.y), pixels(rect.max.y));
    let row = image.width as usize * 4;
    let rgba = image
        .rgba
        .chunks(row)
        .take(bottom)
        .skip(top)
        .flat_map(|line| &line[left * 4..right * 4])
        .copied()
        .collect();
    egui::IconData {
        rgba,
        width: (right - left) as u32,
        height: (bottom - top) as u32,
    }
}

/// Writes `image` as `folder`/`name` and prints its size.
fn write(folder: &Path, name: &str, image: &egui::IconData) {
    let bytes = image.to_png_bytes().expect("a PNG");
    println!(
        "{name}: {} x {} pixels, {} bytes",
        image.width,
        image.height,
        bytes.len()
    );
    std::fs::write(folder.join(name), bytes).expect("write the picture");
}

/// The pictures of one view of the receiver: the head picture, a whole window, and
/// the parts of the central panel. The last value says that rtklib2 computes RTK.
const VIEW_PICTURES: [(&str, View, bool); 9] = [
    ("gui-fix-and-sky.png", View::Receiver, false),
    ("gui-dashboard.png", View::Dashboard, false),
    ("gui-signals.png", View::Signals, false),
    ("gui-messages.png", View::Messages, false),
    ("gui-device.png", View::Device, false),
    ("gui-configuration.png", View::Configuration, false),
    ("gui-rtklib2.png", View::Rtklib2, false),
    ("gui-corrections.png", View::Corrections, false),
    ("gui-rtk.png", View::Rtklib2, true),
];

/// Decimals from which a number is a latitude or a longitude: no other text of a view
/// has so many.
const DEGREE_DECIMALS_MIN: usize = 5;

/// How far a number of a picture may be from [`LAT_DEG`], [`LON_DEG`] and [`HEIGHT_M`]:
/// in degrees, and in m for a height (the sea level lies some metres below the ellipsoid).
const PLACE_DEG: f64 = 0.01;
const PLACE_HEIGHT_M: f64 = 10.0;

/// The number at the start of `text`, as it is written.
fn first_number(text: &str) -> &str {
    let end = text.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'));
    text[..end.unwrap_or(text.len())].trim_end_matches('.')
}

/// The latitudes and longitudes of `text`.
fn coordinates(text: &str) -> impl Iterator<Item = f64> {
    let words = text.split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'));
    words
        .map(|word| word.trim_end_matches('.'))
        .filter(|word| {
            let after = word.split_once('.').map_or("", |(_, after)| after);
            after.len() >= DEGREE_DECIMALS_MIN
        })
        .filter_map(|word| word.parse().ok())
}

/// The heights of `text`: the value below a label of a height, and the number after the
/// word in a row of a solution. The label of a base station starts with "Height above".
fn heights(text: &str) -> impl Iterator<Item = f64> {
    let lines: Vec<&str> = text.lines().collect();
    let label =
        |line: &str| line.starts_with("Height,") || line.starts_with("Height above ellipsoid");
    let labelled = lines.windows(2).filter(|two| label(two[0]));
    let labelled = labelled.map(|two| two[1]).collect::<Vec<_>>();
    let worded = text.split("height ").skip(1);
    labelled
        .into_iter()
        .chain(worded)
        .filter_map(|from| first_number(from).parse().ok())
}

/// Checks that the numbers of a place in `text` are near [`LAT_DEG`], [`LON_DEG`] and
/// [`HEIGHT_M`].
fn check_place(name: &str, text: &str) {
    for degrees in coordinates(text) {
        let ours = [LAT_DEG, LON_DEG].map(|one| (degrees - one).abs() < PLACE_DEG);
        assert!(
            ours.contains(&true),
            "{name}: a coordinate of another place"
        );
    }
    for height in heights(text) {
        let near = (height - HEIGHT_M).abs() < PLACE_HEIGHT_M;
        assert!(near, "{name}: a height of another place");
    }
}

/// Writes a picture of the guide after a look at its texts: no view waits for data, and
/// no text shows a place, a folder or a port of this computer.
fn publish(folder: &Path, name: &str, shot: &Shot, image: &egui::IconData) {
    let temporary = std::env::temp_dir();
    let temporary = temporary.to_string_lossy();
    for part in [
        " yet",
        "/Users/",
        "/dev/cu.",
        temporary.trim_end_matches('/'),
    ] {
        assert!(!shot.text.contains(part), "{name}: {part}: {}", shot.text);
    }
    check_place(name, &shot.text);
    write(folder, name, image);
}

/// Draws the views of one receiver.
fn view_pictures(state: &RenderState, folder: &Path) {
    for (name, view, rtk) in VIEW_PICTURES {
        let whole = view == View::Receiver;
        let (screen, scale, size) = match view {
            View::Receiver => (BIG_SCREEN, BIG_SCALE, TOUR_SIZE),
            View::Corrections => (CORRECTIONS_SCREEN, 1.0, CORRECTIONS_SIZE),
            _ => (TOUR_SCREEN, 1.0, TOUR_SIZE),
        };
        let run = if rtk {
            SppRun::test_rtk(1)
        } else {
            picture_run()
        };
        let mut app = window_with(view, run);
        let _caster = (view == View::Corrections).then(|| add_caster(&mut app));
        let theme = egui::Theme::Dark;
        let shot = shoot(state, &mut app, theme, screen, scale);
        assert!(shot.text.contains(PORT) || !whole, "{name}");
        // Only these views have the numbers of a place.
        let places = matches!(view, View::Receiver | View::Rtklib2 | View::Corrections);
        assert_eq!(coordinates(&shot.text).count() > 0, places, "{name}");
        assert_eq!(heights(&shot.text).count() > 0, places, "{name}");
        assert!(
            !app.entry().has_session(),
            "{name}: drawing opened a session"
        );
        let image = if whole {
            shot.image.clone()
        } else {
            let part = egui::Rect::from_min_size(shot.central.min + TOUR_ORIGIN, size);
            assert!(
                shot.central.contains_rect(part),
                "{name}: {:?}",
                shot.central
            );
            // The right margin equals the left one only at this width.
            let width = TOUR_ORIGIN.x + size.x;
            assert_eq!(shot.central.width().round(), width, "{name}");
            crop(&shot.image, part)
        };
        publish(folder, name, &shot, &image);
    }
}

/// The window of the wide pictures in points, at one pixel a point.
const WIDE_SCREEN: egui::Vec2 = egui::vec2(1280.0, 800.0);

/// Draws a whole window after its threads are done.
fn settled(state: &RenderState, app: &mut App) -> Shot {
    let theme = egui::Theme::Dark;
    let wait = |app: &mut App, _: u32| {
        while app.pictures.serve(Instant::now(), tile_answer).is_some() {}
        // Numbers of a comparison and of a list come from threads.
        std::thread::sleep(Duration::from_millis(2));
        Vec::new()
    };
    let shot = shoot_frames(state, app, theme, WIDE_SCREEN, 1.0, GROUND_FRAMES, wait);
    assert!(!app.entry().has_session(), "drawing opened a session");
    shot
}

/// The points of a voyage, and the seconds between two of them.
const VOYAGE_POINTS: u32 = 240;
const VOYAGE_STEP_S: u32 = 20;

/// The ways of the two receivers of the map: latitude and longitude in degrees of the
/// places that each way goes through, at sea off New Zealand.
const EAST_WAY: [(f64, f64); 6] = [
    (-46.8, 170.6),
    (-45.3, 172.0),
    (-44.0, 173.8),
    (-42.8, 174.6),
    (-41.9, 176.0),
    (-40.4, 177.6),
];
const WEST_WAY: [(f64, f64); 6] = [
    (-45.4, 165.9),
    (-43.6, 168.0),
    (-42.0, 170.2),
    (-40.4, 171.8),
    (-38.9, 173.2),
    (-37.3, 173.9),
];

/// The view of the map with both ways: its middle in degrees and its width in m.
const VOYAGE_VIEW: (f64, f64, f64) = (-41.3, 172.3, 2_100_000.0);

/// The track along `way`, its places spread evenly in time.
fn voyage(app: &mut App, origin: TrackOrigin, way: &[(f64, f64)]) {
    let legs = (way.len() - 1) as f64;
    for k in 0..VOYAGE_POINTS {
        let along = f64::from(k) / f64::from(VOYAGE_POINTS - 1) * legs;
        let leg = (along as usize).min(way.len() - 2);
        let part = along - leg as f64;
        let [(lat_a, lon_a), (lat_b, lon_b)] = [way[leg], way[leg + 1]];
        let lat = lat_a + (lat_b - lat_a) * part;
        let lon = lon_a + (lon_b - lon_a) * part;
        let position = ecef(lat, lon, HEIGHT_M);
        let before_s = VOYAGE_STEP_S * (VOYAGE_POINTS - 1 - k);
        let tow = f64::from(LAST_ITOW_MS) / 1000.0 - f64::from(before_s);
        let time = Time::from_gps_week(WEEK, tow).expect("a time");
        let point = TrackPoint::new(Some(time), position, SolutionKind::Single);
        let at = test_now()
            .checked_sub(Duration::from_secs(u64::from(VOYAGE_POINTS - 1 - k)))
            .expect("a clock");
        app.entry_mut().model.tracks.push(origin, point, at);
    }
}

/// The view Map with two receivers on their ways, each with both of its positions.
fn map_picture(state: &RenderState) -> Shot {
    let mut app = window_for(View::Map);
    app.ground.base = Base::World;
    let first = app.entry().id();
    let second = app.receivers.add_selected();
    connect(&mut app);
    let solved = spp_event(EPOCHS - 1, LAST_ITOW_MS, test_now(), picture_run());
    app.entry_mut().model.apply(solved);
    for (id, way) in [(second, &EAST_WAY), (first, &WEST_WAY)] {
        app.receivers.select(id);
        app.entry_mut().model.tracks = TrackStore::default();
        voyage(&mut app, TrackOrigin::Raw(id), way);
        voyage(&mut app, TrackOrigin::Processed(id), way);
    }
    let (lat, lon, width_m) = VOYAGE_VIEW;
    app.map.camera = Some(Camera {
        lat: lat.to_radians(),
        lon: lon.to_radians(),
        width_m,
    });
    app.map.stay();
    settled(state, &mut app)
}

/// The systems of the picture of the satellites: those that [`sky_orbits`] gives orbits.
const ORBIT_SYSTEMS: [(u8, u8); 2] = [(0, 16), (2, 14)];

/// The satellites of [`ORBIT_SYSTEMS`] that have an orbit, so that each has its path.
fn sky_with_orbits() -> NavSat {
    let all = sky_of(&ORBIT_SYSTEMS);
    let app = window_for(View::Map);
    let model = &app.entry().model;
    let receiver = receiver_position(&model.tracks, None).expect("a position");
    let time = model.satellites.time(test_now()).expect("a time");
    let records = sky_orbits(&all, receiver, time);
    let has_orbit = |key: SatelliteKey| {
        let one = entries(&all).into_iter().find(|one| one.key == key);
        let satellite = one.and_then(|one| one.satellite);
        records
            .ephemerides()
            .iter()
            .any(|r| Some(r.satellite) == satellite)
    };
    let mut kept = all.clone();
    kept.satellites.retain(|one| {
        has_orbit(SatelliteKey {
            gnss_id: one.gnss_id,
            sv_id: one.sv_id,
        })
    });
    kept
}

/// The view Map over the whole Earth with the satellites around it, one of them chosen.
fn satellites_picture(state: &RenderState) -> Shot {
    let mut app = sky_window_of(sky_with_orbits(), Base::World, 0);
    // The first shot gives the size of the view.
    settled(state, &mut app);
    let size = app.map.rect().expect("a map").size();
    app.map.camera = Some(sky_camera(&app, size));
    let sat = app.entry().model.live.sat.as_ref().expect("a NAV-SAT");
    let chosen = sat.value.satellites.get(1).expect("two satellites");
    app.satellites.chosen.set(SatelliteKey {
        gnss_id: chosen.gnss_id,
        sv_id: chosen.sv_id,
    });
    settled(state, &mut app)
}

/// A window with no receiver connected, for files and recordings.
fn offline_window() -> App {
    let mut app = App::offline();
    app.connection = ConnectionPanel::with_texts(PORT, RECORD_FILE);
    app.ground.base = Base::World;
    app
}

/// The view Map with two tracks, the known point they are compared with, lines and
/// ellipses.
fn compare_picture(state: &RenderState) -> Shot {
    let mut app = offline_window();
    open_compared(&mut app);
    app.view = View::Map;
    app.map.compare.on = true;
    app.map.compare.lines = Lines::Every;
    let (lat, lon) = place(-4.0, 3.0);
    app.map.camera = Some(Camera {
        lat: lat.to_radians(),
        lon: lon.to_radians(),
        width_m: 40.0,
    });
    app.map.stay();
    app.cursor
        .keep(Time::from_gps_week(WEEK, 388_803.3).expect("a time"));
    let (lat, lon) = place(0.0, 0.0);
    let typed = [
        format!("{lat:.9}"),
        format!("{lon:.9}"),
        format!("{HEIGHT_M:.3}"),
    ];
    app.known.open();
    app.known.fill(typed.each_ref().map(String::as_str));
    app.known.use_fields_of_window();
    app.map.compare.reference = Some(Chosen::Point);
    settled(state, &mut app)
}

/// The epochs of the drive of the two files of the plots, one a second, and those of
/// the float part of the first file.
const DRIVE_EPOCHS: u32 = 300;
const FLOAT_EPOCHS: std::ops::Range<u32> = 70..100;

/// The noise in m of a fixed, a float and a single solution, horizontally; the height
/// has this times [`UP_NOISE`].
const FIXED_NOISE_M: f64 = 0.008;
const FLOAT_NOISE_M: f64 = 0.15;
const SINGLE_NOISE_M: f64 = 1.8;
const UP_NOISE: f64 = 2.0;

/// A repeatable noise between -1 and 1 with no tie between two epochs `k`.
fn noise(k: u32, seed: f64) -> f64 {
    let value = (f64::from(k) * 12.9898 + seed * 78.233).sin() * 43_758.545_3;
    2.0 * value.rem_euclid(1.0) - 1.0
}

/// Writes `rtk.pos` and `single.pos` into `folder`: the same drive to the north with a
/// bend, the first fixed with a short float part, the second single.
fn write_drive(folder: &Path) -> [PathBuf; 2] {
    [("rtk.pos", 0.0), ("single.pos", 10.0)].map(|(name, seed)| {
        let mut text = String::from(
            "%  GPST  latitude(deg) longitude(deg)  height(m)   Q  ns  sdn(m)  sde(m)  sdu(m)  \
             sdne(m)  sdeu(m)  sdun(m)\n",
        );
        for k in 0..=DRIVE_EPOCHS {
            let (q, size) = match name {
                "single.pos" => (5, SINGLE_NOISE_M),
                _ if FLOAT_EPOCHS.contains(&k) => (2, FLOAT_NOISE_M),
                _ => (1, FIXED_NOISE_M),
            };
            let second = f64::from(k);
            let way = second / f64::from(DRIVE_EPOCHS) * std::f64::consts::PI;
            let north = 1.5 * second - 225.0 + size * noise(k, seed + 1.0);
            let east = 60.0 * way.sin() + size * noise(k, seed + 2.0);
            let up = HEIGHT_M + size * UP_NOISE * noise(k, seed + 3.0);
            let (lat, lon) = place(north, east);
            text += &format!(
                "{WEEK} {:.3} {lat:.9} {lon:.9} {up:.4} {q} 9 {size} {size} {size} 0 0 0\n",
                388_800.0 + second,
            );
        }
        let path = folder.join(name);
        std::fs::write(&path, text).expect("write the file");
        path
    })
}

/// The view Plots with two solution files of one drive.
fn plots_picture(state: &RenderState) -> Shot {
    let mut app = offline_window();
    let folder = own_folder("plots");
    std::fs::create_dir_all(&folder).expect("make the folder");
    open_and_read(&mut app, write_drive(&folder).to_vec());
    std::fs::remove_dir_all(&folder).expect("remove the folder");
    app.view = View::Plots;
    app.cursor
        .keep(Time::from_gps_week(WEEK, 388_950.0).expect("a time"));
    settled(state, &mut app)
}

/// The mean of the track that the library computes from the recording of `app`.
fn processed_middle(app: &App) -> Geodetic {
    let tracks = app.entry().model.tracks.tracks().iter();
    let processed = tracks.filter(|track| matches!(track.origin(), TrackOrigin::Processed(_)));
    let points: Vec<_> = processed.flat_map(|track| track.points()).collect();
    let mean = |i| points.iter().map(|point| point.ecef()[i]).sum::<f64>() / points.len() as f64;
    ecef_to_geodetic(&EcefPosition::from_raw(std::array::from_fn(mean)))
}

/// The recording of [`sky_recording`] with the receiver that stands at the place that
/// the library computes from the measurements.
fn standing_recording() -> LogFile {
    let moving = sky_recording();
    let log = LogFile::new("guide-moving", &moving);
    let mut app = offline_window();
    open_and_read(&mut app, vec![log.path()]);
    let place = processed_middle(&app);
    let (lat, lon) = (place.latitude_rad(), place.longitude_rad());
    let bytes = standing(&moving, lat.to_degrees(), lon.to_degrees());
    LogFile::new("guide-standing", &bytes)
}

/// The width in m of the view Map of the recording: the clouds fill it.
const CLOUD_VIEW_M: f64 = 7.0;

/// A window on the view Map with the recording of `log` in the middle of it, and the
/// track without the weight too.
fn recording_window(log: &LogFile) -> App {
    let mut app = offline_window();
    open_and_read(&mut app, vec![log.path()]);
    app.view = View::Map;
    let id = app.entry().id();
    app.receivers.compute_again(id);
    let ctx = app.ctx.clone();
    let end = Instant::now() + Duration::from_secs(60);
    while app.entry().plots().count() < 3 {
        assert!(Instant::now() < end, "a computation runs");
        std::thread::sleep(Duration::from_millis(1));
        app.poll(&ctx);
    }
    let place = processed_middle(&app);
    go_to_middle(&mut app);
    app.map.camera = Some(Camera {
        lat: place.latitude_rad(),
        lon: place.longitude_rad(),
        width_m: CLOUD_VIEW_M,
    });
    app.map.stay();
    app
}

/// The view Map of a recording in the middle of it, with its time bar.
fn recording_picture(state: &RenderState, log: &LogFile) -> Shot {
    settled(state, &mut recording_window(log))
}

/// The window Make RINEX files of a recording, before the start.
fn rinex_picture(state: &RenderState, log: &LogFile) -> Shot {
    let mut app = recording_window(log);
    app.rinex.open(&log.path());
    settled(state, &mut app)
}

#[test]
#[ignore = "draws pictures for the guide"]
fn picture_views_of_the_window() {
    let folder = std::env::var_os(OUTPUT_VARIABLE)
        .map(PathBuf::from)
        .expect("RTKLIB2_GUIDE_IMAGES names the output folder");
    assert!(
        folder.is_absolute(),
        "a relative folder is inside the crate"
    );
    std::fs::create_dir_all(&folder).expect("make the folder");
    let state = renderer();
    view_pictures(&state, &folder);
    let log = standing_recording();
    let wide = [
        ("gui-map.png", map_picture(&state)),
        ("gui-satellites.png", satellites_picture(&state)),
        ("gui-compare.png", compare_picture(&state)),
        ("gui-plots.png", plots_picture(&state)),
        ("gui-recording.png", recording_picture(&state, &log)),
        ("gui-rinex.png", rinex_picture(&state, &log)),
    ];
    for (name, shot) in wide {
        publish(&folder, name, &shot, &shot.image);
    }
}

/// The states of the view Map that [`picture_map_views`] draws: a name, the target in
/// degrees and the width of the view in metres. Lisbon is a city of the built-in map,
/// and the tracks lie at [`LAT_DEG`], [`LON_DEG`]; a width of 0 lets the view
/// go to them by itself.
const MAP_PICTURES: [(&str, f64, f64, f64); 10] = [
    ("whole", 20.0, 10.0, 17_000_000.0),
    ("north-pole", 90.0, 0.0, 17_000_000.0),
    ("south-pole", -90.0, 0.0, 9_000_000.0),
    ("date-line", -20.0, 180.0, 9_000_000.0),
    ("2000km", 38.7, -9.1, 2_000_000.0),
    ("60km", 38.7, -9.1, 60_000.0),
    ("1km", LAT_DEG, LON_DEG, 1_000.0),
    ("20m", LAT_DEG, LON_DEG, 20.0),
    ("tracks", LAT_DEG, LON_DEG, 0.0),
    ("tracks-far", LAT_DEG, LON_DEG, 1_000_000.0),
];

// Pictures of the view Map for a look at it; the guide does not show them.
#[test]
#[ignore = "draws pictures for the guide"]
fn picture_map_views() {
    let folder = std::env::var_os(OUTPUT_VARIABLE)
        .map(PathBuf::from)
        .expect("RTKLIB2_GUIDE_IMAGES names the output folder");
    assert!(
        folder.is_absolute(),
        "a relative folder is inside the crate"
    );
    std::fs::create_dir_all(&folder).expect("make the folder");
    let state = renderer();
    for (theme, theme_name) in [(egui::Theme::Dark, "dark"), (egui::Theme::Light, "light")] {
        for (name, lat, lon, width_m) in MAP_PICTURES {
            let mut app = window_for(View::Map);
            // These pictures show the built-in map.
            app.ground.base = Base::World;
            if width_m > 0.0 {
                app.map.camera = Some(Camera {
                    lat: lat.to_radians(),
                    lon: lon.to_radians(),
                    width_m,
                });
                app.map.stay();
            }
            let shot = shoot(&state, &mut app, theme, TOUR_SCREEN, 1.0);
            assert!(!shot.text.contains(" yet"), "{name}: {}", shot.text);
            assert!(
                !app.entry().has_session(),
                "{name}: drawing opened a session"
            );
            write(
                &folder,
                &format!("map-{name}-{theme_name}.png"),
                &shot.image,
            );
        }
    }
}

/// The side of the picture of a tile in the pictures of the ground map (pixels).
const TILE_SIDE: usize = 64;

/// The frames of a picture of the ground map, enough to take all tiles.
const GROUND_FRAMES: u32 = 100;

/// The picture of a tile: patches for satellite pictures, a light ground with streets
/// for the other maps, and small white strokes for names.
fn tile_picture(source: &Source, tile: TileId) -> Answer {
    let pixel = |x: usize, y: usize| {
        let patch = (x / 16 * 7 + y / 16 * 13 + tile.x as usize * 5 + tile.y as usize * 3) % 5;
        let step = patch as u8 * 14;
        if source.name == "Names and borders" || source.name == "Roads" {
            let stroke = (24..28).contains(&y) && (12..52).contains(&x);
            if stroke {
                egui::Color32::from_white_alpha(230)
            } else {
                egui::Color32::TRANSPARENT
            }
        } else if source.dark {
            egui::Color32::from_rgb(22 + step, 45 + step, 35 + step / 2)
        } else if x % 32 < 3 || y % 32 < 3 {
            egui::Color32::WHITE
        } else {
            egui::Color32::from_rgb(232 - step / 3, 230 - step / 3, 222 - step / 3)
        }
    };
    let pixels = (0..TILE_SIDE * TILE_SIDE)
        .map(|i| pixel(i % TILE_SIDE, i / TILE_SIDE))
        .collect();
    Answer::Picture(egui::ColorImage::new([TILE_SIDE, TILE_SIDE], pixels))
}

/// The coast at Lisbon, degrees.
const COAST: (f64, f64) = (38.72, -9.14);

/// What the service of the test does in a picture of the ground map.
#[derive(Clone, Copy)]
enum Service {
    All,
    /// Answers only so many requests.
    Some(u32),
    Silent,
    /// Answers all for the first half of the frames; then the view goes to a width of
    /// so many metres and nothing more is answered.
    Jump(f64),
    /// As `Jump`, but the requests after the change get no answer.
    FailsAt(f64),
    /// Has no names finer than this level.
    NamesTo(u8),
}

/// Where a screen reader finds the widget `label` in a window of `size` points.
fn widget_place(app: &mut App, size: egui::Vec2, label: &str) -> egui::Pos2 {
    app.ctx.enable_accesskit();
    let ctx = app.ctx.clone();
    let mut place = None;
    for _ in 0..GROUND_FRAMES {
        while app.pictures.serve(Instant::now(), tile_answer).is_some() {}
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..egui::RawInput::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.draw(ui));
        output.textures_delta.clear();
        let update = output.platform_output.accesskit_update.expect("an update");
        let scale = f64::from(output.pixels_per_point);
        place = update
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some(label))
            .and_then(|(_, node)| node.bounds())
            .map(|b| {
                egui::pos2(
                    ((b.x0 + b.x1) / 2.0 / scale) as f32,
                    ((b.y0 + b.y1) / 2.0 / scale) as f32,
                )
            });
    }
    place.unwrap_or_else(|| panic!("no widget {label}"))
}

/// The window of [`window_for`] on the view Map over its tracks.
fn ground_window(base: Base, roads: bool, width_m: f64) -> App {
    let mut app = window_for(View::Map);
    app.ground.base = base;
    app.ground.roads = roads;
    app.map.camera = Some(Camera {
        lat: LAT_DEG.to_radians(),
        lon: LON_DEG.to_radians(),
        width_m,
    });
    app.map.stay();
    app
}

// Pictures of the view Map with the ground map of each kind, for a look at them; the
// guide does not show them.
#[test]
#[ignore = "draws pictures for the guide"]
fn picture_ground_maps() {
    let folder = std::env::var_os(OUTPUT_VARIABLE)
        .map(PathBuf::from)
        .expect("RTKLIB2_GUIDE_IMAGES names the output folder");
    assert!(
        folder.is_absolute(),
        "a relative folder is inside the crate"
    );
    std::fs::create_dir_all(&folder).expect("make the folder");
    let state = renderer();
    let wide = egui::vec2(1280.0, 800.0);
    let low = egui::vec2(800.0, 500.0);
    let cases = [
        ("satellite", Base::Satellite, true, 60.0, Service::All, wide),
        (
            "satellite-low",
            Base::Satellite,
            true,
            60.0,
            Service::All,
            low,
        ),
        ("streets", Base::Streets, false, 60.0, Service::All, wide),
        (
            "half",
            Base::Satellite,
            false,
            60.0,
            Service::Some(12),
            wide,
        ),
        ("silent", Base::Satellite, true, 60.0, Service::Silent, wide),
        (
            "silent-streets",
            Base::Streets,
            false,
            2_000_000.0,
            Service::Silent,
            low,
        ),
        (
            "far",
            Base::Satellite,
            true,
            17_000_000.0,
            Service::All,
            wide,
        ),
        (
            "jump",
            Base::Satellite,
            false,
            17_000_000.0,
            Service::Jump(5.0),
            wide,
        ),
        (
            "fails-200-km",
            Base::Satellite,
            false,
            17_000_000.0,
            Service::FailsAt(200_000.0),
            wide,
        ),
        (
            "names-sharp",
            Base::Satellite,
            false,
            100.0,
            Service::All,
            wide,
        ),
        (
            "names-end",
            Base::Satellite,
            false,
            100.0,
            Service::NamesTo(17),
            wide,
        ),
    ];
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let theme_name = if theme == egui::Theme::Dark {
            "dark"
        } else {
            "light"
        };
        for (name, base, roads, width_m, service, size) in cases {
            let mut app = ground_window(base, roads, width_m);
            let mut served = 0;
            let shot = shoot_frames(
                &state,
                &mut app,
                theme,
                size,
                1.0,
                GROUND_FRAMES,
                |app, frame| {
                    // The line about loading comes after a second.
                    if frame + 2 == GROUND_FRAMES && !matches!(service, Service::All) {
                        std::thread::sleep(Duration::from_millis(1_100));
                    }
                    let later = frame >= GROUND_FRAMES / 2;
                    if let Service::Jump(to) | Service::FailsAt(to) = service
                        && frame == GROUND_FRAMES / 2
                        && let Some(camera) = &mut app.map.camera
                    {
                        camera.width_m = to;
                        // A coast, so that the built-in land is told from its sea.
                        if matches!(service, Service::FailsAt(_)) {
                            camera.lat = COAST.0.to_radians();
                            camera.lon = COAST.1.to_radians();
                        }
                    }
                    loop {
                        if matches!(service, Service::Some(most) if served >= most)
                            || matches!(service, Service::Jump(_) if later)
                        {
                            break;
                        }
                        let answer =
                            app.pictures
                                .serve(Instant::now(), |source, tile| match service {
                                    Service::Silent => Answer::NoAnswer,
                                    Service::FailsAt(_) if later => Answer::NoAnswer,
                                    Service::NamesTo(last)
                                        if source.name == "Names and borders" && tile.z > last =>
                                    {
                                        Answer::Missing
                                    }
                                    _ => tile_picture(source, tile),
                                });
                        if answer.is_none() {
                            break;
                        }
                        served += 1;
                    }
                    Vec::new()
                },
            );
            write(
                &folder,
                &format!("ground-{name}-{theme_name}.png"),
                &shot.image,
            );
        }
        // The menu of the ground map and the window with the texts of the sources.
        for (name, label) in [
            ("menu", "Choose ground map: Satellite pictures"),
            ("sources", "Map sources"),
        ] {
            let mut app = ground_window(Base::Satellite, true, 60.0);
            let mut served = ground_window(Base::Satellite, true, 60.0);
            let at = widget_place(&mut served, low, label);
            let shot = shoot_frames(
                &state,
                &mut app,
                theme,
                low,
                1.0,
                GROUND_FRAMES,
                |app, frame| {
                    while app.pictures.serve(Instant::now(), tile_answer).is_some() {}
                    let button = |pressed| egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    };
                    // A frame stands for a second, too long for a click over two frames.
                    if frame + 5 == GROUND_FRAMES {
                        vec![egui::Event::PointerMoved(at), button(true), button(false)]
                    } else {
                        Vec::new()
                    }
                },
            );
            write(
                &folder,
                &format!("ground-{name}-{theme_name}.png"),
                &shot.image,
            );
        }
    }
}

fn tile_answer(source: &'static Source, tile: TileId) -> Answer {
    tile_picture(source, tile)
}

/// The states that [`picture_receiver_map`] draws: a name, the target in degrees and the
/// width of the view in metres.
const NAME_PICTURES: [(&str, f64, f64, f64); 7] = [
    ("near", LAT_DEG, LON_DEG, 30.0),
    ("apart", LAT_DEG, LON_DEG, 6.0),
    ("no-fix", LAT_DEG, LON_DEG, 30.0),
    ("no-data", LAT_DEG, LON_DEG, 30.0),
    ("not-connected", LAT_DEG, LON_DEG, 30.0),
    ("far", 8.0, -5.0, 19_500_000.0),
    ("crowded", LAT_DEG, LON_DEG, 4_000_000.0),
];

/// The window of one of the [`NAME_PICTURES`].
fn window_of_names(name: &str) -> App {
    let mut app = window_for(View::Map);
    let now = test_now();
    match name {
        "no-fix" => {
            let mut lost = pvt(EPOCHS - 1, LAST_ITOW_MS + 1000);
            lost.gnss_fix_ok = false;
            let message = Decoded::NavPvt(Box::new(lost));
            app.entry_mut().model.apply(Event::Message(message, now));
        }
        "no-data" => {
            let old = now.checked_sub(Duration::from_secs(12)).expect("a clock");
            let tracks = app.entry().model.tracks.tracks().iter();
            let points: Vec<_> = tracks
                .flat_map(|track| track.points().map(|&point| (track.origin(), point)))
                .collect();
            app.entry_mut().model.tracks = TrackStore::default();
            for (origin, point) in points {
                app.entry_mut().model.tracks.push(origin, point, old);
            }
        }
        "not-connected" => {
            app.entry_mut()
                .model
                .apply(Event::Disconnected("Disconnected".to_owned()));
        }
        "far" => {
            let places = [("lisbon.pos", 38.7, -9.1), ("cape.pos", -33.9, 18.4)];
            open_places(&mut app, "picture-far", &places);
        }
        "crowded" => {
            let names = ["a.pos", "b.pos", "c.pos", "d.pos", "e.pos", "f.pos"];
            let places = names.map(|name| (name, LAT_DEG, LON_DEG + 0.1));
            open_places(&mut app, "picture-crowded", &places);
        }
        _ => (),
    }
    app
}

// Pictures of the view Map with its receiver and the names on it, for a look; the guide
// does not show them.
#[test]
#[ignore = "draws pictures for the guide"]
fn picture_receiver_map() {
    let folder = std::env::var_os(OUTPUT_VARIABLE)
        .map(PathBuf::from)
        .expect("RTKLIB2_GUIDE_IMAGES names the output folder");
    assert!(
        folder.is_absolute(),
        "a relative folder is inside the crate"
    );
    std::fs::create_dir_all(&folder).expect("make the folder");
    let state = renderer();
    for (theme, theme_name) in [(egui::Theme::Dark, "dark"), (egui::Theme::Light, "light")] {
        for screen in [egui::vec2(1280.0, 800.0), egui::vec2(800.0, 500.0)] {
            for (name, lat, lon, width_m) in NAME_PICTURES {
                let mut app = window_of_names(name);
                app.ground.base = Base::World;
                app.map.camera = Some(Camera {
                    lat: lat.to_radians(),
                    lon: lon.to_radians(),
                    width_m,
                });
                app.map.stay();
                let shot = shoot(&state, &mut app, theme, screen, 1.0);
                assert!(!shot.text.contains(" yet"), "{}", shot.text);
                assert!(!app.entry().has_session(), "drawing opened a session");
                let size = format!("{}x{}", screen.x, screen.y);
                write(
                    &folder,
                    &format!("map-{name}-{size}-{theme_name}.png"),
                    &shot.image,
                );
            }
        }
    }
}

/// The numbers of receivers in the pictures of [`picture_several_receivers`].
const RECEIVER_COUNTS: [usize; 3] = [2, 4, 8];

/// Connects the selected receiver, with a run of its library.
fn connect(app: &mut App) {
    let model = &mut app.entry_mut().model;
    model.begin_connect(PORT, TagIssuer::default(), &[]);
    model.apply(Event::Opened);
    model.spp.start(picture_run());
}

/// A window with `count` receivers, the first one selected. The first is the one of
/// [`window_for`]; of the others some are not connected, some wait and some have a
/// position beside it.
fn window_of_receivers(count: usize) -> App {
    let mut app = window_for(View::Map);
    app.ground.base = Base::World;
    let first = app.entry().id();
    for number in 1..count {
        let id = app.receivers.add_selected();
        if number % 3 == 0 {
            continue;
        }
        connect(&mut app);
        let model = &mut app.entry_mut().model;
        if number % 3 == 1 {
            let step = number as f64 * 2e-4;
            let place = Geodetic::from_raw([
                (LAT_DEG + step).to_radians(),
                (LON_DEG + step).to_radians(),
                0.0,
            ]);
            let place = geodetic_to_ecef(&place).into_array();
            let point = TrackPoint::new(None, place, SolutionKind::Single);
            model.tracks.push(TrackOrigin::Raw(id), point, test_now());
        }
    }
    app.receivers.select(first);
    app
}

// Pictures of the block of the receivers for a look at it; the guide does not show them.
#[test]
#[ignore = "draws pictures for the guide"]
fn picture_several_receivers() {
    let folder = std::env::var_os(OUTPUT_VARIABLE)
        .map(PathBuf::from)
        .expect("RTKLIB2_GUIDE_IMAGES names the output folder");
    assert!(
        folder.is_absolute(),
        "a relative folder is inside the crate"
    );
    std::fs::create_dir_all(&folder).expect("make the folder");
    let state = renderer();
    for (theme, theme_name) in [(egui::Theme::Dark, "dark"), (egui::Theme::Light, "light")] {
        for screen in [egui::vec2(1280.0, 800.0), egui::vec2(800.0, 500.0)] {
            for count in RECEIVER_COUNTS {
                for (view, view_name) in [(View::Map, "map"), (View::Receiver, "fix")] {
                    let mut app = window_of_receivers(count);
                    app.view = view;
                    let shot = shoot(&state, &mut app, theme, screen, 1.0);
                    let size = format!("{}x{}", screen.x, screen.y);
                    let name = format!("receivers-{count}-{view_name}-{size}-{theme_name}.png");
                    write(&folder, &name, &shot.image);
                }
            }
        }
    }
}

/// The changes of the weight in the pictures of the difference plot: the age in s and
/// the new state. The second comes 20 s after the first, so their labels are close.
const MARK_PICTURE_CHANGES: [(u64, bool); 3] = [(300, true), (280, false), (100, true)];

// Pictures of the marks of the difference plot for a look at them; the guide does not
// show them.
#[test]
#[ignore = "draws pictures for the guide"]
fn picture_difference_marks() {
    let folder = std::env::var_os(OUTPUT_VARIABLE)
        .map(PathBuf::from)
        .expect("RTKLIB2_GUIDE_IMAGES names the output folder");
    assert!(
        folder.is_absolute(),
        "a relative folder is inside the crate"
    );
    std::fs::create_dir_all(&folder).expect("make the folder");
    let state = renderer();
    for (theme, theme_name) in [(egui::Theme::Dark, "dark"), (egui::Theme::Light, "light")] {
        for screen in [egui::vec2(1280.0, 800.0), egui::vec2(800.0, 500.0)] {
            let mut app = window_for(View::Rtklib2);
            let now = test_now();
            for (age_s, on) in MARK_PICTURE_CHANGES {
                let click = now
                    .checked_sub(Duration::from_secs(age_s))
                    .expect("the clock is older than the history window");
                let single = |weighted| Method::Single { weighted };
                let history = &mut app.entry_mut().model.history;
                history.mark_run(click, single(!on), single(on));
            }
            let shot = shoot(&state, &mut app, theme, screen, 1.0);
            assert!(!shot.text.contains(" yet"), "{}", shot.text);
            assert!(!app.entry().has_session(), "drawing opened a session");
            write(
                &folder,
                &format!("marks-{}x{}-{theme_name}.png", screen.x, screen.y),
                &shot.image,
            );
        }
    }
}

/// The number of satellites of each system in the pictures of the satellites: `gnssId`
/// and count.
const SKY_SYSTEMS: [(u8, u8); 7] = [(0, 8), (6, 5), (2, 6), (3, 6), (1, 2), (5, 2), (7, 1)];

/// A NAV-SAT of 30 satellites of seven systems, spread over the sky.
fn sky() -> NavSat {
    sky_of(&SKY_SYSTEMS)
}

/// A NAV-SAT of `systems` satellites (`gnssId` and count), spread over the sky.
fn sky_of(systems: &[(u8, u8)]) -> NavSat {
    let satellites = systems
        .iter()
        .copied()
        .flat_map(|(gnss_id, count)| (1..=count).map(move |sv_id| (gnss_id, sv_id)));
    let satellites: Vec<(u8, u8)> = satellites.collect();
    let count = u8::try_from(satellites.len()).expect("few");
    let mut payload = vec![0, 0, 0, 0, 1, count, 0, 0];
    for (i, (gnss_id, sv_id)) in (0u16..).zip(satellites) {
        // SBAS satellites are numbered from 120.
        let sv_id = if gnss_id == 1 { sv_id + 122 } else { sv_id };
        let cno = u8::try_from(15 + i * 11 % 36).expect("small");
        let elevation = u8::try_from(8 + i * 13 % 75).expect("small");
        let azimuth = i16::try_from(i * 47 % 360).expect("small");
        payload.extend([gnss_id, sv_id, cno, elevation]);
        payload.extend(azimuth.to_le_bytes());
        payload.extend([0, 0]);
        payload.extend((u32::from(cno > 25) << 3).to_le_bytes());
    }
    NavSat::from_payload(&payload).expect("a message")
}

/// The inclination of the orbits of the pictures of the satellites (rad).
const INCLINATION_RAD: f64 = 55.0 * std::f64::consts::PI / 180.0;

/// Circular orbits for the GPS and Galileo satellites of `sat`, each at `now` on the ray
/// of its angles from `receiver`. A satellite that such an orbit cannot reach gets none.
fn sky_orbits(sat: &NavSat, receiver: [f64; 3], now: Time) -> Navigation {
    let stored = day_records();
    let toes = now.to_gps_week().1;
    let mut records = Vec::new();
    for one in entries(sat) {
        // A Galileo record holds only after its time: a short way back is drawn.
        let age_s = match one.key.gnss_id {
            0 => 0.0,
            2 => 600.0,
            _ => continue,
        };
        let (Some(satellite), Some((azimuth, elevation))) = (one.satellite, one.angles) else {
            continue;
        };
        let radius = mean_radius(one.key).expect("a radius");
        let [x, y, z] = ray_point(receiver, azimuth.into(), elevation.into(), radius);
        let sine = z / (radius * INCLINATION_RAD.sin());
        if sine.abs() > 1.0 {
            continue;
        }
        let along = sine.asin();
        let node = y.atan2(x) - (along.sin() * INCLINATION_RAD.cos()).atan2(along.cos());
        let template = stored
            .ephemerides()
            .iter()
            .find(|r| r.satellite.system() == satellite.system() && r.svh == 0);
        let mut record = template.expect("a record").clone();
        let toe = now - age_s;
        let motion = (3.986_005e14 / radius.powi(3)).sqrt();
        record.satellite = satellite;
        record.toe = toe;
        record.toc = toe;
        record.toes = toes - age_s;
        record.a = radius;
        record.e = 0.0;
        record.i0 = INCLINATION_RAD;
        record.omg0 = node + OMGE * record.toes;
        record.omg = 0.0;
        record.m0 = along - motion * age_s;
        (record.deln, record.omgd, record.idot) = (0.0, 0.0, 0.0);
        (record.crc, record.crs, record.cuc) = (0.0, 0.0, 0.0);
        (record.cus, record.cic, record.cis) = (0.0, 0.0, 0.0);
        records.push(record);
    }
    Navigation::new(records, None)
}

/// A window on the view Map with these satellites, which arrived `age_s` ago.
fn sky_window(base: Base, age_s: u64) -> App {
    sky_window_of(sky(), base, age_s)
}

/// [`sky_window`] with the satellites of `sky`.
fn sky_window_of(sky: NavSat, base: Base, age_s: u64) -> App {
    let mut app = window_for(View::Map);
    app.ground.base = base;
    let at = test_now()
        .checked_sub(Duration::from_secs(age_s))
        .expect("a clock");
    let model = &app.entry().model;
    let receiver = receiver_position(&model.tracks, None).expect("a position");
    let time = model.satellites.time(test_now()).expect("a time");
    let records = sky_orbits(&sky, receiver, time);
    let message = Decoded::NavSat(sky);
    app.entry_mut().model.apply(Event::Message(message, at));
    let mut computed = update(1, Vec::new(), at);
    computed.records = Some(RecordsCopy(Box::new(records)));
    app.entry_mut().model.apply(Event::Spp(computed));
    app.map.stay();
    app
}

/// The camera of the button **Satellites** for a view of `size` points.
fn sky_camera(app: &App, size: egui::Vec2) -> Camera {
    let model = &app.entry().model;
    let receiver = receiver_position(&model.tracks, None).expect("a position");
    let sat = model.live.sat.as_ref().expect("a NAV-SAT");
    let places: Vec<_> = entries(&sat.value)
        .iter()
        .filter_map(|one| model.satellites.place(one, Some(receiver), None))
        .map(|place| place.ecef)
        .collect();
    let before = Camera {
        lat: 0.0,
        lon: 0.0,
        width_m: 1.0,
    };
    orbits::camera(Some(receiver), &places, before, size).expect("places")
}

/// A shot of `app` with the pictures of the map service served.
fn sky_shot(state: &RenderState, app: &mut App, theme: egui::Theme, size: egui::Vec2) -> Shot {
    shoot_frames(state, app, theme, size, 1.0, GROUND_FRAMES, |app, _| {
        while app.pictures.serve(Instant::now(), tile_answer).is_some() {}
        Vec::new()
    })
}

/// [`sky_shot`] with the pointer on the mark of one satellite, long enough for its text.
fn hover_shot(state: &RenderState, app: &mut App, theme: egui::Theme, size: egui::Vec2) -> Shot {
    shoot_frames(state, app, theme, size, 1.0, GROUND_FRAMES, |app, frame| {
        while app.pictures.serve(Instant::now(), tile_answer).is_some() {}
        let (Some(rect), Some(camera)) = (app.map.rect(), app.map.camera) else {
            return Vec::new();
        };
        if frame != GROUND_FRAMES / 2 {
            return Vec::new();
        }
        let model = &app.entry().model;
        let time = model.satellites.time(test_now());
        let sat = model.live.sat.as_ref().expect("a NAV-SAT");
        let projection = Projection::new(camera, rect);
        let pointed = entries(&sat.value)
            .iter()
            .filter(|one| one.key.gnss_id == 0)
            .filter_map(|one| model.satellites.place(one, None, time))
            .find(|place| !projection.hides(place.ecef))
            .and_then(|place| projection.to_screen(place.ecef));
        pointed.map(egui::Event::PointerMoved).into_iter().collect()
    })
}

/// The states that [`picture_satellites`] draws: a name, the ground map, the age of the
/// NAV-SAT in s, and how the view differs from that of the button.
const SKY_PICTURES: [(&str, Base, u64, &str); 6] = [
    ("view", Base::Satellite, 0, ""),
    ("above", Base::Satellite, 0, "above"),
    ("built-in", Base::World, 0, ""),
    ("turned", Base::Satellite, 0, "turned"),
    ("whole", Base::World, 0, "whole"),
    ("grey", Base::Satellite, 10, ""),
];

// Pictures of the views "Fix and sky" and Signals with a chosen satellite, for a look.
fn picture_choice(state: &RenderState, folder: &Path, theme: egui::Theme, theme_name: &str) {
    for (name, view, sv_id) in [("sky", View::Receiver, 5), ("signals", View::Signals, 5)] {
        let mut app = window_for(view);
        app.satellites
            .chosen
            .set(SatelliteKey { gnss_id: 0, sv_id });
        let shot = shoot(state, &mut app, theme, egui::vec2(1280.0, 800.0), 1.0);
        let file = format!("satellites-{name}-{theme_name}.png");
        write(folder, &file, &shot.image);
    }
}

/// The moments that [`picture_past`] draws, in s before the newest message: one with
/// lists of satellites, one in a gap and one before the first list.
const PAST_PICTURES: [(&str, u32); 3] = [("moment", 270), ("gap", 150), ("before", 500)];

// Pictures of the satellites at a moment in the past, for a look.
fn picture_past(state: &RenderState, folder: &Path, theme: egui::Theme, theme_name: &str) {
    for screen in [egui::vec2(1280.0, 800.0), egui::vec2(800.0, 500.0)] {
        for (name, before_s) in PAST_PICTURES {
            let mut app = sky_window(Base::Satellite, 0);
            let model = &mut app.entry_mut().model;
            model.past = Past::new();
            // A minute of lists, then nothing until the newest message.
            for second in (LAST_ITOW_MS - 300_000..=LAST_ITOW_MS - 240_000).step_by(1000) {
                let mut sat = sky();
                sat.itow_ms = second;
                model.apply(Event::Message(Decoded::NavSat(sat), test_now()));
            }
            let mut newest = sky();
            newest.itow_ms = LAST_ITOW_MS;
            model.apply(Event::Message(Decoded::NavSat(newest), test_now()));
            let now = model.satellites.time(test_now()).expect("a time");
            app.cursor.keep(now - f64::from(before_s));
            sky_shot(state, &mut app, theme, screen);
            let size = app.map.rect().expect("a map").size();
            app.map.camera = Some(sky_camera(&app, size));
            app.satellites.chosen.set(SatelliteKey {
                gnss_id: 0,
                sv_id: 3,
            });
            let shot = sky_shot(state, &mut app, theme, screen);
            let window = format!("{}x{}", screen.x, screen.y);
            let file = format!("satellites-past-{name}-{window}-{theme_name}.png");
            write(folder, &file, &shot.image);
        }
    }
}

// Pictures of the satellites on the view Map, for a look; the guide does not show them.
#[test]
#[ignore = "draws pictures for the guide"]
fn picture_satellites() {
    let folder = std::env::var_os(OUTPUT_VARIABLE)
        .map(PathBuf::from)
        .expect("RTKLIB2_GUIDE_IMAGES names the output folder");
    assert!(
        folder.is_absolute(),
        "a relative folder is inside the crate"
    );
    std::fs::create_dir_all(&folder).expect("make the folder");
    let state = renderer();
    for (theme, theme_name) in [(egui::Theme::Dark, "dark"), (egui::Theme::Light, "light")] {
        picture_choice(&state, &folder, theme, theme_name);
        picture_past(&state, &folder, theme, theme_name);
        for screen in [egui::vec2(1280.0, 800.0), egui::vec2(800.0, 500.0)] {
            for (name, base, age_s, change) in SKY_PICTURES {
                if screen.x < 1000.0 && name != "view" {
                    continue;
                }
                let mut app = sky_window(base, age_s);
                // The first shot gives the size of the view.
                sky_shot(&state, &mut app, theme, screen);
                let size = app.map.rect().expect("a map").size();
                let mut camera = sky_camera(&app, size);
                match change {
                    "turned" => camera.lon += std::f64::consts::PI,
                    "whole" => camera = Camera::whole_earth(camera.lat, camera.lon, size),
                    "above" => {
                        let model = &app.entry().model;
                        let receiver = receiver_position(&model.tracks, None).expect("a position");
                        let ground = on_ground(receiver);
                        camera.lat = ground.latitude_rad();
                        camera.lon = ground.longitude_rad();
                    }
                    _ => (),
                }
                app.map.camera = Some(camera);
                // The second satellite of GPS is chosen, the first one is pointed at.
                app.satellites.chosen.set(SatelliteKey {
                    gnss_id: 0,
                    sv_id: 3,
                });
                let shot = if change == "above" {
                    hover_shot(&state, &mut app, theme, screen)
                } else {
                    sky_shot(&state, &mut app, theme, screen)
                };
                assert!(!app.entry().has_session(), "drawing opened a session");
                let window = format!("{}x{}", screen.x, screen.y);
                write(
                    &folder,
                    &format!("satellites-{name}-{window}-{theme_name}.png"),
                    &shot.image,
                );
            }
        }
    }
}

/// The recording of [`mixed_dated`] with the satellites and signals of each epoch.
fn sky_recording() -> Vec<u8> {
    let mut reader = FrameReader::new();
    reader.push(&mixed_dated());
    let (mut bytes, mut k) = (Vec::new(), 0);
    while let Some(frame) = reader.next_frame() {
        bytes.extend(frame.to_bytes());
        // The position is the last message of each epoch.
        let Some(position) = frame.decode::<NavHpPosLlh>() else {
            continue;
        };
        let itow = position.expect("a position").itow_ms;
        k += 1;
        let made = [
            (NavSat::CLASS, NavSat::ID, sat_payload(itow)),
            (NavSig::CLASS, NavSig::ID, sig_payload(k, itow)),
        ];
        for (class, id, payload) in made {
            bytes.extend(Frame::new(class, id, payload).expect("a frame").to_bytes());
        }
    }
    bytes
}

/// The radius in m of the cloud of the positions of a receiver that stands.
const CLOUD_M: f64 = 0.7;

/// `bytes`, with each NAV-HPPOSLLH in a cloud about `lat_deg`, `lon_deg`.
fn standing(bytes: &[u8], lat_deg: f64, lon_deg: f64) -> Vec<u8> {
    let mut reader = FrameReader::new();
    reader.push(bytes);
    let (mut out, mut k) = (Vec::new(), 0);
    let east_m = M_PER_DEG * lat_deg.to_radians().cos();
    while let Some(frame) = reader.next_frame() {
        if frame.decode::<NavHpPosLlh>().is_none() {
            out.extend(frame.to_bytes());
            continue;
        }
        k += 1;
        let spread = |seed| CLOUD_M * 0.5 * (noise(k, seed) + noise(k, seed + 5.0));
        let lat = lat_deg + spread(1.0) / M_PER_DEG;
        let lon = lon_deg + spread(2.0) / east_m;
        // 3.15.7: `lon` and `lat` are signed 32 bits at offsets 8 and 12, in 1e-7 deg.
        let mut payload = frame.payload().to_vec();
        for (at, degrees) in [(8, lon), (12, lat)] {
            let units = (degrees * 1e7).round() as i32;
            payload[at..at + 4].copy_from_slice(&units.to_le_bytes());
        }
        let made = Frame::new(NavHpPosLlh::CLASS, NavHpPosLlh::ID, payload);
        out.extend(made.expect("a frame").to_bytes());
    }
    out
}

/// Moves the cursor to the middle of the recording and waits for its moment.
fn go_to_middle(app: &mut App) {
    let timeline = app.entry().timeline().expect("epochs");
    let layer = timeline.layer();
    let moment = layer.midnight + layer.times[layer.times.len() / 2];
    app.cursor.keep(moment);
    // The moment comes from a thread.
    app.entry_mut()
        .show_moment(Some(moment), std::sync::Arc::new(|| {}));
    let end = Instant::now() + Duration::from_secs(60);
    while app.entry().replay().is_some_and(Replay::is_running) {
        assert!(Instant::now() < end, "a moment is worked out");
        std::thread::sleep(Duration::from_millis(1));
        let ctx = app.ctx.clone();
        app.poll(&ctx);
    }
}

/// Draws the views of a recording at a moment in the middle of it.
fn picture_moment(state: &RenderState, folder: &Path) {
    let log = LogFile::new("pictures-moment", &sky_recording());
    let views = [
        ("map", View::Map),
        ("sky", View::Receiver),
        ("signals", View::Signals),
        ("rtklib2", View::Rtklib2),
    ];
    for (theme, theme_name) in [(egui::Theme::Dark, "dark"), (egui::Theme::Light, "light")] {
        for (size, size_name) in [
            (egui::vec2(1280.0, 800.0), "1280"),
            (egui::vec2(800.0, 500.0), "800"),
        ] {
            for (name, view) in views {
                let mut app = App::offline();
                app.ground.base = Base::World;
                open_and_read(&mut app, vec![log.path()]);
                app.view = view;
                go_to_middle(&mut app);
                let shot = shoot(state, &mut app, theme, size, 1.0);
                let file = format!("moment-{name}-{size_name}-{theme_name}.png");
                write(folder, &file, &shot.image);
            }
        }
    }
}

// Pictures of an open recording for a look at it; the guide does not show them.
#[test]
#[ignore = "draws pictures for the guide"]
fn picture_recording_views() {
    let folder = std::env::var_os(OUTPUT_VARIABLE)
        .map(PathBuf::from)
        .expect("RTKLIB2_GUIDE_IMAGES names the output folder");
    assert!(
        folder.is_absolute(),
        "a relative folder is inside the crate"
    );
    std::fs::create_dir_all(&folder).expect("make the folder");
    let state = renderer();
    picture_moment(&state, &folder);
    let log = LogFile::new("pictures", &mixed_dated());
    let poll = Frame::poll(0x0a, 0x04).to_bytes();
    let no_time = LogFile::new("picturesfail", &poll);
    let sizes = [
        (egui::vec2(1280.0, 800.0), "1280"),
        (egui::vec2(800.0, 500.0), "800"),
    ];
    let views = [
        ("map", View::Map),
        ("plots", View::Plots),
        ("receiver", View::Receiver),
        ("device", View::Device),
        ("rtklib2", View::Rtklib2),
        ("failed", View::Dashboard),
    ];
    for (theme, theme_name) in [(egui::Theme::Dark, "dark"), (egui::Theme::Light, "light")] {
        for (size, size_name) in sizes {
            for (name, view) in views {
                let mut app = App::offline();
                // The built-in map asks nobody.
                app.ground.base = Base::World;
                let file = if name == "failed" { &no_time } else { &log };
                open_and_read(&mut app, vec![file.path()]);
                app.view = view;
                let shot = shoot(&state, &mut app, theme, size, 1.0);
                assert!(!app.entry().has_session(), "{name}");
                let file = format!("recording-{name}-{size_name}-{theme_name}.png");
                write(&folder, &file, &shot.image);
            }
        }
    }
}

/// A folder that no other call of this run has.
fn own_folder(name: &str) -> PathBuf {
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    let call = CALLS.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("rtklib2-{name}-{}-{call}", std::process::id()))
}

/// Two solution files: `fast` 1 m north each 0.1 s, `slow` once a second, 6 m
/// east of it, with a large estimate.
fn open_compared(app: &mut App) {
    let folder = own_folder("compare");
    std::fs::create_dir_all(&folder).expect("make the folder");
    let files = [
        ("rtk.pos", 10, 0.0, 1, 0.01),
        ("single.pos", 1, 6.0, 5, 2.5),
    ];
    let paths = files.map(|(name, per_s, east, q, deviation)| {
        let mut text = String::from(
            "%  GPST  latitude(deg) longitude(deg)  height(m)   Q  ns  sdn(m)  sde(m)  sdu(m)  \
             sdne(m)  sdeu(m)  sdun(m)\n",
        );
        for k in 0..=10 * per_s {
            let second = f64::from(k) / f64::from(per_s);
            let (lat, lon) = place(2.0 * second - 10.0, east);
            text += &format!(
                "{WEEK} {:.3} {lat:.9} {lon:.9} {HEIGHT_M:.4} {q} 9 {deviation} {:.4} {deviation} \
                 {:.4} 0 0\n",
                388_800.0 + second,
                deviation * 0.6,
                deviation * 0.5,
            );
        }
        let path = folder.join(name);
        std::fs::write(&path, text).expect("write the file");
        path
    });
    open_and_read(app, paths.to_vec());
    std::fs::remove_dir_all(&folder).expect("remove the folder");
}

// Pictures of the view Map with the card of the comparison, the ellipses, the lines and
// the hollow mark of a slow track on a dark and on a light ground; the guide does not
// show them.
#[test]
#[ignore = "draws pictures for the guide"]
fn picture_compare() {
    let folder = std::env::var_os(OUTPUT_VARIABLE)
        .map(PathBuf::from)
        .expect("RTKLIB2_GUIDE_IMAGES names the output folder");
    assert!(
        folder.is_absolute(),
        "a relative folder is inside the crate"
    );
    std::fs::create_dir_all(&folder).expect("make the folder");
    let state = renderer();
    let grounds = [
        ("dark-ground", Base::Satellite),
        ("bright-ground", Base::Streets),
    ];
    for (theme, theme_name) in [(egui::Theme::Dark, "dark"), (egui::Theme::Light, "light")] {
        for screen in [egui::vec2(1280.0, 800.0), egui::vec2(800.0, 500.0)] {
            for (ground, base) in grounds {
                let mut app = App::offline();
                app.connection = ConnectionPanel::with_texts(PORT, RECORD_FILE);
                open_compared(&mut app);
                app.view = View::Map;
                app.ground.base = base;
                app.ground.roads = false;
                app.map.compare.on = true;
                let (lat, lon) = place(-4.0, 3.0);
                app.map.camera = Some(Camera {
                    lat: lat.to_radians(),
                    lon: lon.to_radians(),
                    width_m: 40.0,
                });
                app.map.stay();
                let time = Time::from_gps_week(WEEK, 388_803.3).expect("a time");
                app.cursor.keep(time);
                let shot = shoot_frames(
                    &state,
                    &mut app,
                    theme,
                    screen,
                    1.0,
                    GROUND_FRAMES,
                    |app, _| {
                        while app.pictures.serve(Instant::now(), tile_answer).is_some() {}
                        Vec::new()
                    },
                );
                write(
                    &folder,
                    &format!(
                        "compare-{ground}-{}x{}-{theme_name}.png",
                        screen.x, screen.y
                    ),
                    &shot.image,
                );
            }
        }
    }
}

/// Opens a drive of 5 minutes to the north with a bend: the reference, a track
/// beside it whose distance grows and falls, and a file of another day.
fn open_drive(app: &mut App) {
    let folder = own_folder("drive");
    std::fs::create_dir_all(&folder).expect("make the folder");
    let files = [
        ("survey_rtk.pos", 0.0, 0.0, 1, 0.01),
        ("second_receiver.pos", 14.0, 0.0, 5, 2.5),
        ("another_day.pos", -20.0, 90_000.0, 5, 2.5),
    ];
    let paths = files.map(|(name, beside, later, q, deviation)| {
        let mut text = String::from(
            "%  GPST  latitude(deg) longitude(deg)  height(m)   Q  ns  sdn(m)  sde(m)  sdu(m)  \
             sdne(m)  sdeu(m)  sdun(m)\n",
        );
        for k in 0..=300 {
            let second = f64::from(k);
            let way = second / 300.0 * std::f64::consts::PI;
            let north = 1.5 * second - 225.0;
            let east = 60.0 * way.sin() + beside * (1.0 + 0.4 * (6.0 * way).sin());
            let (lat, lon) = place(north, east);
            text += &format!(
                "{WEEK} {:.3} {lat:.9} {lon:.9} {HEIGHT_M:.4} {q} 9 {deviation} {deviation} \
                 {deviation} 0 0 0\n",
                388_800.0 + later + second,
            );
        }
        let path = folder.join(name);
        std::fs::write(&path, text).expect("write the file");
        path
    });
    open_and_read(app, paths.to_vec());
    std::fs::remove_dir_all(&folder).expect("remove the folder");
}

// Pictures of the view Map with the numbers of the comparison in the list and the lines
// every N seconds over a drive, with the card open; the guide does not show them.
#[test]
#[ignore = "draws pictures for the guide"]
fn picture_compare_lines() {
    let folder = std::env::var_os(OUTPUT_VARIABLE)
        .map(PathBuf::from)
        .expect("RTKLIB2_GUIDE_IMAGES names the output folder");
    assert!(
        folder.is_absolute(),
        "a relative folder is inside the crate"
    );
    std::fs::create_dir_all(&folder).expect("make the folder");
    let state = renderer();
    for (theme, theme_name) in [(egui::Theme::Dark, "dark"), (egui::Theme::Light, "light")] {
        for screen in [egui::vec2(1280.0, 800.0), egui::vec2(800.0, 500.0)] {
            let mut app = App::offline();
            app.connection = ConnectionPanel::with_texts(PORT, RECORD_FILE);
            open_drive(&mut app);
            app.view = View::Map;
            app.ground.base = Base::Satellite;
            app.map.compare.on = true;
            app.map.compare.lines = Lines::Every;
            app.map.compare.ellipses = false;
            let (lat, lon) = place(-20.0, 90.0);
            app.map.camera = Some(Camera {
                lat: lat.to_radians(),
                lon: lon.to_radians(),
                width_m: 620.0,
            });
            app.map.stay();
            app.cursor
                .keep(Time::from_gps_week(WEEK, 388_950.0).expect("a time"));
            let shot = shoot_frames(
                &state,
                &mut app,
                theme,
                screen,
                1.0,
                GROUND_FRAMES,
                |app, frame| {
                    while app.pictures.serve(Instant::now(), tile_answer).is_some() {}
                    // The numbers come from a thread.
                    std::thread::sleep(Duration::from_millis(2));
                    // A low window shows the list of the files after a turn of the
                    // wheel over the left panel.
                    let at = egui::pos2(120.0, 300.0);
                    match frame {
                        1 if screen.y < 600.0 => vec![
                            egui::Event::PointerMoved(at),
                            egui::Event::MouseWheel {
                                unit: egui::MouseWheelUnit::Point,
                                delta: egui::vec2(0.0, -1_000.0),
                                phase: egui::TouchPhase::Move,
                                source: egui::MouseWheelSource::Wheel,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                        2 => vec![egui::Event::PointerGone],
                        _ => Vec::new(),
                    }
                },
            );
            write(
                &folder,
                &format!("lines-{}x{}-{theme_name}.png", screen.x, screen.y),
                &shot.image,
            );
        }
    }
}

/// The views of a recording with its track without the weight, and the list while that
/// track is computed.
#[test]
#[ignore = "draws pictures for the guide"]
fn picture_compute_again() {
    let folder = std::env::var_os(OUTPUT_VARIABLE)
        .map(PathBuf::from)
        .expect("RTKLIB2_GUIDE_IMAGES names the output folder");
    assert!(
        folder.is_absolute(),
        "a relative folder is inside the crate"
    );
    std::fs::create_dir_all(&folder).expect("make the folder");
    let state = renderer();
    let log = LogFile::new("pictures-again", &mixed_dated());
    for (theme, theme_name) in [(egui::Theme::Dark, "dark"), (egui::Theme::Light, "light")] {
        for (size, size_name) in [
            (egui::vec2(1280.0, 800.0), "1280"),
            (egui::vec2(800.0, 500.0), "800"),
        ] {
            for (name, view) in [
                ("running", View::Map),
                ("map", View::Map),
                ("far", View::Map),
                ("alone", View::Map),
                ("compare", View::Map),
                ("plots", View::Plots),
            ] {
                let mut app = App::offline();
                // The built-in map asks nobody.
                app.ground.base = Base::World;
                open_and_read(&mut app, vec![log.path()]);
                app.view = view;
                let id = app.entry().id();
                app.receivers.compute_again(id);
                let ctx = app.ctx.clone();
                let end = Instant::now() + Duration::from_secs(60);
                // One poll starts it; the pictures of the others wait for its end.
                app.poll(&ctx);
                while name != "running" && app.entry().plots().count() < 3 {
                    assert!(Instant::now() < end, "a computation runs");
                    std::thread::sleep(Duration::from_millis(1));
                    app.poll(&ctx);
                }
                if name == "alone" {
                    app.layers.hide(TrackOrigin::Raw(id));
                    app.layers.hide(TrackOrigin::Processed(id));
                }
                app.map.compare.on = name == "compare";
                if name == "far" {
                    // Far enough for the tracks to be one ring.
                    let tracks = app.entry().model.tracks.tracks();
                    let newest = tracks[0].points().next_back().expect("a point").ecef();
                    let place = ecef_to_geodetic(&EcefPosition::from_raw(newest));
                    app.map.camera = Some(Camera {
                        lat: place.latitude_rad(),
                        lon: place.longitude_rad(),
                        width_m: 2_000_000.0,
                    });
                    app.map.stay();
                }
                // **Show all**, so that the tracks fill the map.
                let shot = shoot_frames(
                    &state,
                    &mut app,
                    theme,
                    size,
                    1.0,
                    FRAMES * 4,
                    |_, frame| {
                        let key = |pressed| egui::Event::Key {
                            key: egui::Key::A,
                            physical_key: None,
                            pressed,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        };
                        match frame {
                            _ if name == "far" => Vec::new(),
                            2 => vec![key(true)],
                            3 => vec![key(false)],
                            _ => Vec::new(),
                        }
                    },
                );
                assert!(!app.entry().has_session(), "{name}");
                let file = format!("again-{name}-{size_name}-{theme_name}.png");
                write(&folder, &file, &shot.image);
            }
        }
    }
}

// Pictures of the known point: its window, a pick that waits, the card and the list with
// it, and the view Plots; the guide does not show them.
#[test]
#[ignore = "draws pictures for the guide"]
fn picture_known_point() {
    let folder = std::env::var_os(OUTPUT_VARIABLE)
        .map(PathBuf::from)
        .expect("RTKLIB2_GUIDE_IMAGES names the output folder");
    assert!(
        folder.is_absolute(),
        "a relative folder is inside the crate"
    );
    std::fs::create_dir_all(&folder).expect("make the folder");
    let state = renderer();
    let (lat, lon) = place(0.0, 0.0);
    let typed = [
        format!("{lat:.9}"),
        format!("{lon:.9}"),
        format!("{HEIGHT_M:.3}"),
    ];
    for (theme, theme_name) in [(egui::Theme::Dark, "dark"), (egui::Theme::Light, "light")] {
        for screen in [egui::vec2(1280.0, 800.0), egui::vec2(800.0, 500.0)] {
            for name in ["window", "pick", "card", "plots"] {
                let mut app = App::offline();
                app.connection = ConnectionPanel::with_texts(PORT, RECORD_FILE);
                open_compared(&mut app);
                app.view = View::Map;
                app.ground.base = Base::Satellite;
                app.ground.roads = false;
                app.map.compare.on = true;
                let (lat, lon) = place(-4.0, 3.0);
                app.map.camera = Some(Camera {
                    lat: lat.to_radians(),
                    lon: lon.to_radians(),
                    width_m: 40.0,
                });
                app.map.stay();
                let time = Time::from_gps_week(WEEK, 388_803.3).expect("a time");
                app.cursor.keep(time);
                app.known.open();
                app.known.fill(typed.each_ref().map(String::as_str));
                app.known.use_fields_of_window();
                app.map.compare.reference = Some(Chosen::Point);
                match name {
                    "window" => app.known.open(),
                    "pick" => app.known.start_pick(),
                    "plots" => {
                        app.view = View::Plots;
                        app.plots.relative_to_known_point();
                    }
                    _ => (),
                }
                let answer = |app: &mut App, _: u32| {
                    while app.pictures.serve(Instant::now(), tile_answer).is_some() {}
                    Vec::new()
                };
                let shot =
                    shoot_frames(&state, &mut app, theme, screen, 1.0, GROUND_FRAMES, answer);
                write(
                    &folder,
                    &format!("known-{name}-{}x{}-{theme_name}.png", screen.x, screen.y),
                    &shot.image,
                );
            }
        }
    }
}
